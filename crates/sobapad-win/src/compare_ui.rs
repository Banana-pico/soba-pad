//! 2 ファイル / 2 タブの差分比較(Myers 法 Diff パネル / 独立ウィンドウ)。
//! 表示位置は「画面の下」「画面の右」「別ウィンドウ(前面固定なし・自由移動/リサイズ可)」から切替可能。

use std::path::Path;
use std::sync::Once;

use sobapad_core::file::decode_detailed;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, InvalidateRect, PAINTSTRUCT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::SetCapture;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use crate::app::App;
use crate::dialogs;
use crate::diff::{self, Kind, Row};
use crate::gfx::{Pal, rgb};
use crate::hover::CursorKind;

const MAX_DIFF_LINES: usize = 20_000;
static COMPARE_CLASS_ONCE: Once = Once::new();

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum CompareLayout {
    #[default]
    Bottom,
    Right,
    Popup,
}

impl CompareLayout {
    pub fn from_setting(s: &str) -> Self {
        match s {
            "right" => Self::Right,
            "popup" => Self::Popup,
            _ => Self::Bottom,
        }
    }
}

pub struct CompareUi {
    pub open: bool,
    pub layout: CompareLayout,
    /// 下表示時の高さ(論理 px、DPI スケール前)
    pub bottom_h_dip: f32,
    /// 右表示時の幅(論理 px、DPI スケール前)
    pub right_w_dip: f32,
    pub resizing: bool,
    pub title_a: String,
    pub title_b: String,
    pub summary: String,
    pub rows: Vec<Row>,
    pub scroll: usize,
    /// 別ウィンドウ表示時の Win32 ハンドルと Direct2D レンダーターゲット
    pub win_hwnd: Option<HWND>,
    pub win_rt: Option<ID2D1HwndRenderTarget>,
}

impl Default for CompareUi {
    fn default() -> Self {
        Self {
            open: false,
            layout: CompareLayout::Bottom,
            bottom_h_dip: 260.0,
            right_w_dip: 440.0,
            resizing: false,
            title_a: String::new(),
            title_b: String::new(),
            summary: String::new(),
            rows: Vec::new(),
            scroll: 0,
            win_hwnd: None,
            win_rt: None,
        }
    }
}

#[derive(Clone, Copy)]
struct R(f32, f32, f32, f32);

impl R {
    fn has(self, x: f32, y: f32) -> bool {
        x >= self.0 && x < self.2 && y >= self.1 && y < self.3
    }
    fn d2d(self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.0,
            top: self.1,
            right: self.2,
            bottom: self.3,
        }
    }
}

struct CompareBtns {
    layout: (f32, f32),
    prev: (f32, f32),
    next: (f32, f32),
    copy: (f32, f32),
    export: (f32, f32),
    close: (f32, f32),
}

/// 2 つのテキストを行単位で比較し、(サマリー, 差分行一覧) を返す
pub fn build_diff(title_a: &str, text_a: &str, title_b: &str, text_b: &str) -> (String, Vec<Row>) {
    let a: Vec<String> = text_a.split('\n').map(str::to_string).collect();
    let b: Vec<String> = text_b.split('\n').map(str::to_string).collect();
    if a.len() > MAX_DIFF_LINES || b.len() > MAX_DIFF_LINES {
        return (
            format!(
                "{title_a} ⇄ {title_b} — 行数が多いため差分を表示できません(上限 {MAX_DIFF_LINES} 行)"
            ),
            Vec::new(),
        );
    }
    match diff::diff_lines(&a, &b, diff::MAX_EDIT_DISTANCE) {
        None => (
            format!("{title_a} ⇄ {title_b} — 差分が大きすぎて表示できません"),
            Vec::new(),
        ),
        Some(ops) => {
            let (add, del) = diff::count_changes(&ops);
            let rows = diff::to_rows(&ops, 3);
            let summary = if add + del == 0 {
                format!("{title_a} ⇄ {title_b} — 内容は完全に一致しています")
            } else {
                format!("{title_a} ⇄ {title_b} — +{add} 行 / \u{2212}{del} 行")
            };
            (summary, rows)
        }
    }
}

/// 差分行一覧を Unified Diff 風のプレーンテキストへ整形する(コピー・新規タブ出力用)
pub fn format_unified_diff(title_a: &str, title_b: &str, rows: &[Row]) -> String {
    let mut out = format!("--- {title_a}\n+++ {title_b}\n");
    for row in rows {
        if row.skipped > 0 {
            out.push_str(&format!("@@ ... {} 行同じ ... @@\n", row.skipped));
        } else {
            let prefix = match row.kind {
                Kind::Add => '+',
                Kind::Del => '-',
                Kind::Eq => ' ',
            };
            out.push(prefix);
            out.push_str(&row.text);
            out.push('\n');
        }
    }
    out
}

/// 変更ブロック(連続する Add/Del の先頭インデックス)を列挙する
fn hunk_starts(rows: &[Row]) -> Vec<usize> {
    let mut out = Vec::new();
    let mut in_change = false;
    for (i, r) in rows.iter().enumerate() {
        let changed = r.skipped == 0 && r.kind != Kind::Eq;
        if changed && !in_change {
            out.push(i);
        }
        in_change = changed;
    }
    out
}

/// クリックされた行インデックスから、元文書(A)側の 0 始まり行番号を推定する
fn target_line_for_row(rows: &[Row], idx: usize) -> Option<usize> {
    let row = rows.get(idx)?;
    if row.skipped > 0 {
        return None;
    }
    if let Some(n) = row.old_no {
        return Some(n.saturating_sub(1));
    }
    for r in rows[..idx].iter().rev() {
        if let Some(n) = r.old_no {
            return Some(n.saturating_sub(1));
        }
    }
    for r in &rows[idx + 1..] {
        if let Some(n) = r.old_no {
            return Some(n.saturating_sub(1));
        }
    }
    None
}

fn compare_client_rect(hwnd: HWND) -> R {
    let mut rc = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut rc);
    }
    R(0.0, 0.0, rc.right.max(1) as f32, rc.bottom.max(1) as f32)
}

extern "system" fn compare_wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            unsafe {
                let _ = BeginPaint(hwnd, &mut ps);
            }
            crate::with_app(|a| a.paint_compare_window(hwnd));
            unsafe {
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            let w = (lp.0 & 0xFFFF) as u32;
            let h = ((lp.0 >> 16) & 0xFFFF) as u32;
            crate::with_app(|a| {
                if let Some(rt) = &a.compare.win_rt {
                    let _ = unsafe {
                        rt.Resize(&D2D_SIZE_U {
                            width: w.max(1),
                            height: h.max(1),
                        })
                    };
                }
                a.invalidate_compare_window();
            });
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lp.0 & 0xFFFF) as i16 as f32;
            let y = ((lp.0 >> 16) & 0xFFFF) as i16 as f32;
            let b = compare_client_rect(hwnd);
            crate::with_app(|a| {
                a.compare_click_in(b, x, y);
            });
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let d = ((wp.0 >> 16) & 0xFFFF) as i16 as i32 / 120;
            let b = compare_client_rect(hwnd);
            crate::with_app(|a| {
                a.compare_wheel_in(b, -(d as isize) * 3);
            });
            LRESULT(0)
        }
        WM_KEYDOWN => {
            use windows::Win32::UI::Input::KeyboardAndMouse::*;
            let vk = VIRTUAL_KEY(wp.0 as u16);
            let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
            let b = compare_client_rect(hwnd);
            crate::with_app(|a| match vk {
                VK_ESCAPE => a.close_compare(),
                VK_F7 => a.compare_jump_hunk(!shift),
                VK_DOWN => a.compare_wheel_in(b, 3),
                VK_UP => a.compare_wheel_in(b, -3),
                VK_NEXT => a.compare_wheel_in(b, 15),
                VK_PRIOR => a.compare_wheel_in(b, -15),
                _ => {}
            });
            LRESULT(0)
        }
        WM_CLOSE => {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            crate::with_app(|a| {
                if a.compare.win_hwnd == Some(hwnd) {
                    a.compare.win_hwnd = None;
                    a.compare.win_rt = None;
                    if a.compare.layout == CompareLayout::Popup {
                        a.compare.open = false;
                    }
                    a.invalidate();
                }
            });
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

impl App {
    /// 画面下部にドッキング表示する差分パネルの高さ(px)
    pub fn compare_h(&self) -> f32 {
        if !self.compare.open || self.compare.layout != CompareLayout::Bottom {
            return 0.0;
        }
        let sc = self.g.scale;
        let avail = (self.client_height() - self.g.top_px - self.g.bot_px).max(160.0 * sc);
        (self.compare.bottom_h_dip * sc).clamp(120.0 * sc, avail * 0.75)
    }

    /// 画面右側にドッキング表示する差分パネルの幅(px)
    pub fn compare_w(&self) -> f32 {
        if !self.compare.open || self.compare.layout != CompareLayout::Right {
            return 0.0;
        }
        let sc = self.g.scale;
        let avail = (self.client_width() - self.ed_left() - self.panel_w()).max(260.0 * sc);
        (self.compare.right_w_dip * sc).clamp(240.0 * sc, avail * 0.75)
    }

    fn invalidate_compare_window(&self) {
        if let Some(h) = self.compare.win_hwnd {
            unsafe {
                let _ = InvalidateRect(Some(h), None, false);
            }
        }
    }

    fn ensure_compare_window(&mut self) {
        let title_w: Vec<u16> = format!("差分比較 - {}", self.compare.summary)
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        if let Some(h) = self.compare.win_hwnd {
            unsafe {
                let _ = SetWindowTextW(h, PCWSTR(title_w.as_ptr()));
                let _ = ShowWindow(h, SW_SHOW);
            }
            self.invalidate_compare_window();
            return;
        }
        unsafe {
            let hinst = GetModuleHandleW(None).unwrap_or_default();
            COMPARE_CLASS_ONCE.call_once(|| {
                let wc = WNDCLASSW {
                    lpfnWndProc: Some(compare_wnd_proc),
                    hInstance: hinst.into(),
                    lpszClassName: w!("SobaPadCompareWin"),
                    hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                    ..Default::default()
                };
                RegisterClassW(&wc);
            });
            let sc = self.g.scale.max(1.0);
            // 親ウィンドウを None にすることで前面固定にならず、背面へ回す・自由移動・リサイズが可能
            if let Ok(hwnd) = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("SobaPadCompareWin"),
                PCWSTR(title_w.as_ptr()),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                (900.0 * sc) as i32,
                (600.0 * sc) as i32,
                None,
                None,
                Some(hinst.into()),
                None,
            ) {
                crate::winlook::set_dark_title_bar(hwnd, self.dark);
                self.compare.win_hwnd = Some(hwnd);
                self.compare.win_rt = None;
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
        }
    }

    pub fn destroy_compare_window(&mut self) {
        self.compare.win_rt = None;
        if let Some(h) = self.compare.win_hwnd.take() {
            unsafe {
                let _ = DestroyWindow(h);
            }
        }
    }

    fn paint_compare_window(&mut self, hwnd: HWND) {
        if !self.compare.open || self.compare.layout != CompareLayout::Popup {
            return;
        }
        self.g.ensure(self.hwnd);
        if self.compare.win_rt.is_none() {
            let mut rc = RECT::default();
            unsafe {
                let _ = GetClientRect(hwnd, &mut rc);
                if let Ok(d2d) =
                    D2D1CreateFactory::<ID2D1Factory>(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)
                {
                    let props = D2D1_RENDER_TARGET_PROPERTIES {
                        dpiX: 96.0,
                        dpiY: 96.0,
                        ..Default::default()
                    };
                    let hp = D2D1_HWND_RENDER_TARGET_PROPERTIES {
                        hwnd,
                        pixelSize: D2D_SIZE_U {
                            width: rc.right.max(1) as u32,
                            height: rc.bottom.max(1) as u32,
                        },
                        presentOptions: D2D1_PRESENT_OPTIONS_NONE,
                    };
                    if let Ok(rt) = d2d.CreateHwndRenderTarget(&props, &hp) {
                        self.compare.win_rt = Some(rt);
                    }
                }
            }
        }
        let Some(rt) = self.compare.win_rt.clone() else {
            return;
        };
        let p = self.pal_now();
        let b = compare_client_rect(hwnd);
        unsafe {
            rt.BeginDraw();
            self.draw_compare_in(&rt, &p, b, false);
            if rt.EndDraw(None, None).is_err() {
                self.compare.win_rt = None;
            }
        }
    }

    /// 現在のタブと、ファイルダイアログで選んだ別ファイルを比較する
    pub fn compare_with_file(&mut self) {
        let Some(p) = dialogs::open_dialog(self.hwnd) else {
            return;
        };
        let bytes = match std::fs::read(&p) {
            Ok(b) => b,
            Err(e) => {
                dialogs::error(self.hwnd, &format!("読み込めませんでした: {e}"));
                return;
            }
        };
        let dec = match decode_detailed(&bytes, None) {
            Ok(d) => d,
            Err(e) => {
                dialogs::error(self.hwnd, &format!("デコードできませんでした: {e}"));
                return;
            }
        };
        let title_a = self.doc().title();
        let text_a = self.doc().rope.to_string();
        let title_b = Path::new(&p)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| p.display().to_string());
        self.open_compare(title_a, &text_a, title_b, &dec.text);
    }

    /// 現在のタブと指定インデックスのタブを比較する
    pub fn compare_with_tab(&mut self, other_idx: usize) {
        if other_idx >= self.docs.len() {
            return;
        }
        let title_a = self.doc().title();
        let text_a = self.doc().rope.to_string();
        let title_b = self.docs[other_idx].title();
        let text_b = self.docs[other_idx].rope.to_string();
        self.open_compare(title_a, &text_a, title_b, &text_b);
    }

    fn open_compare(&mut self, title_a: String, text_a: &str, title_b: String, text_b: &str) {
        let (summary, rows) = build_diff(&title_a, text_a, &title_b, text_b);
        let layout = CompareLayout::from_setting(&self.settings.compare_layout);
        if layout == CompareLayout::Bottom {
            self.fif.open = false;
        }
        self.compare.open = true;
        self.compare.layout = layout;
        self.compare.resizing = false;
        self.compare.title_a = title_a;
        self.compare.title_b = title_b;
        self.compare.summary = summary;
        self.compare.rows = rows;
        self.compare.scroll = 0;
        if layout == CompareLayout::Popup {
            self.ensure_compare_window();
        } else {
            self.destroy_compare_window();
        }
        self.invalidate();
    }

    pub fn close_compare(&mut self) {
        self.compare.open = false;
        self.compare.resizing = false;
        self.destroy_compare_window();
        self.invalidate();
    }

    fn compare_set_layout(&mut self, next: CompareLayout) {
        if self.compare.layout == next {
            return;
        }
        if next == CompareLayout::Bottom {
            self.fif.open = false;
        }
        self.compare.layout = next;
        self.compare.resizing = false;
        if next == CompareLayout::Popup {
            self.ensure_compare_window();
        } else {
            self.destroy_compare_window();
        }
        self.invalidate();
    }

    /// 次または前の変更箇所(ハンク)へスクロール移動する
    pub fn compare_jump_hunk(&mut self, forward: bool) {
        if !self.compare.open {
            return;
        }
        let starts = hunk_starts(&self.compare.rows);
        if starts.is_empty() {
            self.flash("変更箇所はありません");
            return;
        }
        let cur = self.compare.scroll;
        let target = if forward {
            starts
                .iter()
                .copied()
                .find(|&i| i > cur)
                .unwrap_or(starts[0])
        } else {
            starts
                .iter()
                .copied()
                .rfind(|&i| i < cur)
                .unwrap_or(*starts.last().unwrap_or(&0))
        };
        self.compare.scroll = target.saturating_sub(1);
        if let Some(line) = target_line_for_row(&self.compare.rows, target) {
            self.goto_line_col(line, 0);
        }
        self.invalidate();
        self.invalidate_compare_window();
    }

    fn compare_copy_diff(&mut self) {
        let text = format_unified_diff(
            &self.compare.title_a,
            &self.compare.title_b,
            &self.compare.rows,
        );
        self.set_clipboard(&text);
        self.flash("差分結果をクリップボードへコピーしました");
    }

    fn compare_export_to_tab(&mut self) {
        let text = format_unified_diff(
            &self.compare.title_a,
            &self.compare.title_b,
            &self.compare.rows,
        );
        self.new_tab();
        self.doc_mut().insert(&text);
        self.doc_mut().move_to(0, false);
        self.reveal();
        self.flash("差分結果を新しいタブへ出力しました");
    }

    fn compare_box(&self) -> R {
        match self.compare.layout {
            CompareLayout::Bottom => {
                let h = self.compare_h();
                let bottom = self.client_height() - self.g.bot_px;
                R(self.ed_left(), bottom - h, self.client_width(), bottom)
            }
            CompareLayout::Right => {
                let w = self.compare_w();
                let right = self.client_width() - self.panel_w();
                let bottom = self.client_height() - self.g.bot_px - self.fif_h();
                R(right - w, self.g.top_px, right, bottom)
            }
            CompareLayout::Popup => R(0.0, 0.0, 0.0, 0.0),
        }
    }

    fn compare_on_resize_edge(&self, x: f32, y: f32) -> bool {
        if !self.compare.open || self.compare.layout == CompareLayout::Popup {
            return false;
        }
        let b = self.compare_box();
        let tol = 5.0 * self.g.scale;
        match self.compare.layout {
            CompareLayout::Bottom => x >= b.0 && x < b.2 && (y - b.1).abs() <= tol,
            CompareLayout::Right => y >= b.1 && y < b.3 && (x - b.0).abs() <= tol,
            CompareLayout::Popup => false,
        }
    }

    pub fn compare_cursor(&self, x: f32, y: f32) -> Option<CursorKind> {
        if self.compare.resizing || self.compare_on_resize_edge(x, y) {
            return match self.compare.layout {
                CompareLayout::Bottom => Some(CursorKind::SizeNs),
                CompareLayout::Right => Some(CursorKind::SizeWe),
                CompareLayout::Popup => None,
            };
        }
        None
    }

    pub fn compare_drag(&mut self, x: f32, y: f32) -> bool {
        if !self.compare.open || !self.compare.resizing {
            return false;
        }
        let sc = self.g.scale.max(0.5);
        match self.compare.layout {
            CompareLayout::Bottom => {
                let bottom = self.client_height() - self.g.bot_px;
                let h = (bottom - y).max(120.0 * sc);
                self.compare.bottom_h_dip = h / sc;
            }
            CompareLayout::Right => {
                let right = self.client_width() - self.panel_w();
                let w = (right - x).max(240.0 * sc);
                self.compare.right_w_dip = w / sc;
            }
            CompareLayout::Popup => {}
        }
        self.invalidate();
        true
    }

    pub fn compare_up(&mut self) {
        self.compare.resizing = false;
    }

    fn compare_btns(&self, b: R) -> CompareBtns {
        let sc = self.g.scale;
        let pad_x = 5.0 * sc;
        let gap = 4.0 * sc;
        let mut right = b.2 - 6.0 * sc;

        let close = (right - 20.0 * sc, right);
        right = close.0 - gap;

        let exp_w = self.ui_width("出力") + pad_x * 2.0;
        let export = (right - exp_w, right);
        right = export.0 - gap;

        let copy_w = self.ui_width("コピー") + pad_x * 2.0;
        let copy = (right - copy_w, right);
        right = copy.0 - gap;

        let next_w = self.ui_width("\u{25bc}") + pad_x * 2.0;
        let next = (right - next_w, right);
        right = next.0 - gap;

        let prev_w = self.ui_width("\u{25b2}") + pad_x * 2.0;
        let prev = (right - prev_w, right);
        right = prev.0 - gap;

        let lay_w = self.ui_width("下|右|窓") + pad_x * 2.0 + 4.0 * sc;
        let layout = (right - lay_w, right);

        CompareBtns {
            layout,
            prev,
            next,
            copy,
            export,
            close,
        }
    }

    fn compare_click_in(&mut self, b: R, x: f32, y: f32) -> bool {
        if !b.has(x, y) {
            return false;
        }
        let sc = self.g.scale;
        let hdr_h = 30.0 * sc;
        if y < b.1 + hdr_h {
            let btns = self.compare_btns(b);
            let in_x = |r: (f32, f32)| x >= r.0 && x < r.1;
            if in_x(btns.close) {
                self.close_compare();
            } else if in_x(btns.export) {
                self.compare_export_to_tab();
            } else if in_x(btns.copy) {
                self.compare_copy_diff();
            } else if in_x(btns.next) {
                self.compare_jump_hunk(true);
            } else if in_x(btns.prev) {
                self.compare_jump_hunk(false);
            } else if in_x(btns.layout) {
                let w = (btns.layout.1 - btns.layout.0).max(1.0);
                let frac = (x - btns.layout.0) / w;
                let target = if frac < 1.0 / 3.0 {
                    CompareLayout::Bottom
                } else if frac < 2.0 / 3.0 {
                    CompareLayout::Right
                } else {
                    CompareLayout::Popup
                };
                self.compare_set_layout(target);
            }
            return true;
        }
        // 本文行クリック: パネルを閉じずに本体エディタの該当行へジャンプ
        let body_top = b.1 + hdr_h + 2.0 * sc;
        let rh = 20.0 * sc;
        if y >= body_top {
            let idx = self.compare.scroll + ((y - body_top) / rh) as usize;
            if let Some(line) = target_line_for_row(&self.compare.rows, idx) {
                self.goto_line_col(line, 0);
            }
        }
        true
    }

    /// 本体ウィンドウ側のクリック処理(下/右ドック時のみ)。パネル外は false を返す
    pub fn compare_click(&mut self, x: f32, y: f32) -> bool {
        if !self.compare.open || self.compare.layout == CompareLayout::Popup {
            return false;
        }
        if self.compare_on_resize_edge(x, y) {
            self.compare.resizing = true;
            unsafe {
                SetCapture(self.hwnd);
            }
            return true;
        }
        let b = self.compare_box();
        self.compare_click_in(b, x, y)
    }

    fn compare_wheel_in(&mut self, b: R, rows: isize) {
        let sc = self.g.scale;
        let vis = (((b.3 - b.1 - 34.0 * sc) / (20.0 * sc)) as usize).max(1);
        let max = self.compare.rows.len().saturating_sub(vis);
        self.compare.scroll = (self.compare.scroll as isize + rows).clamp(0, max as isize) as usize;
        self.invalidate();
        self.invalidate_compare_window();
    }

    /// 本体ウィンドウ側のホイール処理(下/右ドック時のみ)
    pub fn compare_wheel(&mut self, rows: isize) -> bool {
        if !self.compare.open || self.compare.layout == CompareLayout::Popup {
            return false;
        }
        let b = self.compare_box();
        if !b.has(self.mouse.0, self.mouse.1) {
            return false;
        }
        self.compare_wheel_in(b, rows);
        true
    }

    pub fn draw_compare(&self, rt: &ID2D1HwndRenderTarget, p: &Pal) {
        if !self.compare.open || self.compare.layout == CompareLayout::Popup {
            return;
        }
        let b = self.compare_box();
        self.draw_compare_in(rt, p, b, true);
    }

    fn draw_compare_in(&self, rt: &ID2D1HwndRenderTarget, p: &Pal, b: R, docked: bool) {
        let sc = self.g.scale;
        let hdr_h = 30.0 * sc;
        let br = |c: u32, a: f32| unsafe { rt.CreateSolidColorBrush(&rgb(c, a), None).unwrap() };
        let (b_bg, b_surf, b_border, b_text, b_muted, b_accent) = (
            br(p.bg, 1.0),
            br(p.surface, 1.0),
            br(p.border, 1.0),
            br(p.text, 1.0),
            br(p.muted, 1.0),
            br(p.accent, 1.0),
        );
        let b_add = br(if self.dark { 0x1e4620 } else { 0xdafbe1 }, 0.85);
        let b_del = br(if self.dark { 0x5c1f24 } else { 0xffebe9 }, 0.85);
        let fmt = self.g.fmt.clone().unwrap();
        unsafe {
            rt.PushAxisAlignedClip(&b.d2d(), D2D1_ANTIALIAS_MODE_ALIASED);
            rt.FillRectangle(&b.d2d(), &b_surf);
            if docked {
                let edge_brush = if self.compare.resizing {
                    &b_accent
                } else {
                    &b_border
                };
                match self.compare.layout {
                    CompareLayout::Bottom => {
                        rt.FillRectangle(
                            &D2D_RECT_F {
                                left: b.0,
                                top: b.1,
                                right: b.2,
                                bottom: b.1 + if self.compare.resizing { 2.0 * sc } else { 1.0 },
                            },
                            edge_brush,
                        );
                    }
                    CompareLayout::Right => {
                        rt.FillRectangle(
                            &D2D_RECT_F {
                                left: b.0,
                                top: b.1,
                                right: b.0 + if self.compare.resizing { 2.0 * sc } else { 1.0 },
                                bottom: b.3,
                            },
                            edge_brush,
                        );
                    }
                    CompareLayout::Popup => {}
                }
            }
            // ヘッダ
            let hdr_y1 = b.1 + hdr_h;
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: b.0,
                    top: b.1 + if docked { 1.0 } else { 0.0 },
                    right: b.2,
                    bottom: hdr_y1,
                },
                &b_bg,
            );
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: b.0,
                    top: hdr_y1 - 1.0,
                    right: b.2,
                    bottom: hdr_y1,
                },
                &b_border,
            );
            let btns = self.compare_btns(b);
            let yc = b.1 + hdr_h / 2.0;
            let pad_x = 5.0 * sc;
            let title_right = (btns.layout.0 - 6.0 * sc).max(b.0 + 20.0 * sc);
            if title_right > b.0 + 20.0 * sc {
                rt.PushAxisAlignedClip(
                    &D2D_RECT_F {
                        left: b.0 + 6.0 * sc,
                        top: b.1,
                        right: title_right,
                        bottom: hdr_y1,
                    },
                    D2D1_ANTIALIAS_MODE_ALIASED,
                );
                self.ui_text(rt, &self.compare.summary, b.0 + 8.0 * sc, yc, &b_text);
                rt.PopAxisAlignedClip();
            }

            let pill_top = b.1 + 4.0 * sc;
            let pill_bot = hdr_y1 - 4.0 * sc;
            let draw_btn = |r: (f32, f32), label: &str| {
                let rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: r.0,
                        top: pill_top,
                        right: r.1,
                        bottom: pill_bot,
                    },
                    radiusX: 4.0 * sc,
                    radiusY: 4.0 * sc,
                };
                rt.FillRoundedRectangle(&rr, &b_surf);
                rt.DrawRoundedRectangle(&rr, &b_border, 1.0, None);
                self.ui_text(rt, label, r.0 + pad_x, yc, &b_text);
            };
            let lay_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: btns.layout.0,
                    top: pill_top,
                    right: btns.layout.1,
                    bottom: pill_bot,
                },
                radiusX: 4.0 * sc,
                radiusY: 4.0 * sc,
            };
            rt.FillRoundedRectangle(&lay_rr, &b_surf);
            rt.DrawRoundedRectangle(&lay_rr, &b_border, 1.0, None);
            let mut lx = btns.layout.0 + pad_x;
            let sep_gap = 1.0 * sc;
            for (k, (lbl, mode)) in [
                ("下", CompareLayout::Bottom),
                ("右", CompareLayout::Right),
                ("窓", CompareLayout::Popup),
            ]
            .into_iter()
            .enumerate()
            {
                if k > 0 {
                    self.ui_text(rt, "|", lx, yc, &b_muted);
                    lx += self.ui_width("|") + sep_gap;
                }
                let br_lbl = if self.compare.layout == mode {
                    &b_accent
                } else {
                    &b_muted
                };
                self.ui_text(rt, lbl, lx, yc, br_lbl);
                lx += self.ui_width(lbl) + sep_gap;
            }
            draw_btn(btns.prev, "\u{25b2}");
            draw_btn(btns.next, "\u{25bc}");
            draw_btn(btns.copy, "コピー");
            draw_btn(btns.export, "出力");
            let xw = self.ui_width("\u{00d7}");
            self.ui_text(
                rt,
                "\u{00d7}",
                (btns.close.0 + btns.close.1 - xw) / 2.0,
                yc,
                &b_muted,
            );

            // 差分行
            let body = R(b.0 + 1.0, hdr_y1 + 2.0 * sc, b.2 - 1.0, b.3 - 2.0 * sc);
            rt.PushAxisAlignedClip(&body.d2d(), D2D1_ANTIALIAS_MODE_ALIASED);
            let rh = 20.0 * sc;
            let vis = (((body.3 - body.1) / rh).ceil() as usize).max(1);
            for i in 0..vis {
                let Some(row) = self.compare.rows.get(self.compare.scroll + i) else {
                    break;
                };
                let y = body.1 + i as f32 * rh;
                let yc = y + rh / 2.0;
                if row.skipped > 0 {
                    rt.FillRectangle(
                        &D2D_RECT_F {
                            left: body.0,
                            top: y,
                            right: body.2,
                            bottom: y + rh,
                        },
                        &b_bg,
                    );
                    self.ui_text(
                        rt,
                        &format!("… {} 行は同じ …", row.skipped),
                        body.0 + 16.0 * sc,
                        yc,
                        &b_muted,
                    );
                } else {
                    let mark = match row.kind {
                        Kind::Add => {
                            rt.FillRectangle(
                                &D2D_RECT_F {
                                    left: body.0,
                                    top: y,
                                    right: body.2,
                                    bottom: y + rh,
                                },
                                &b_add,
                            );
                            "+"
                        }
                        Kind::Del => {
                            rt.FillRectangle(
                                &D2D_RECT_F {
                                    left: body.0,
                                    top: y,
                                    right: body.2,
                                    bottom: y + rh,
                                },
                                &b_del,
                            );
                            "\u{2212}"
                        }
                        Kind::Eq => " ",
                    };
                    let no = format!(
                        "{:>5} {:>5} {mark}",
                        row.old_no.map(|n| n.to_string()).unwrap_or_default(),
                        row.new_no.map(|n| n.to_string()).unwrap_or_default()
                    );
                    self.ui_text(rt, &no, body.0 + 8.0 * sc, yc, &b_muted);
                    let shown: String = row.text.chars().take(400).collect();
                    let u: Vec<u16> = shown.encode_utf16().collect();
                    rt.DrawText(
                        &u,
                        &fmt,
                        &D2D_RECT_F {
                            left: body.0 + 104.0 * sc,
                            top: y + (rh - self.g.lh) / 2.0 + self.g.ty,
                            right: body.2 - 8.0 * sc,
                            bottom: y + rh,
                        },
                        &b_text,
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }
            rt.PopAxisAlignedClip();
            rt.PopAxisAlignedClip();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_diff_reports_identical_and_changes() {
        let (s1, r1) = build_diff("a.txt", "x\ny\n", "b.txt", "x\ny\n");
        assert!(s1.contains("一致"));
        assert!(!r1.is_empty());

        let (s2, r2) = build_diff("a.txt", "x\ny\n", "b.txt", "x\nz\n");
        assert!(s2.contains("+1"));
        assert!(s2.contains("\u{2212}1"));
        assert!(r2.iter().any(|r| r.skipped == 0 && r.kind == Kind::Add));
    }

    #[test]
    fn format_unified_diff_and_hunk_navigation_work() {
        let (_, rows) = build_diff("old.txt", "a\nb\nc\n", "new.txt", "a\nB\nc\n");
        let text = format_unified_diff("old.txt", "new.txt", &rows);
        assert!(text.starts_with("--- old.txt\n+++ new.txt\n"));
        assert!(text.contains("-b\n"));
        assert!(text.contains("+B\n"));
        let starts = hunk_starts(&rows);
        assert_eq!(starts.len(), 1);
        assert_eq!(target_line_for_row(&rows, starts[0]), Some(1));
    }

    #[test]
    fn compare_layout_parses_settings() {
        assert_eq!(CompareLayout::from_setting("bottom"), CompareLayout::Bottom);
        assert_eq!(CompareLayout::from_setting("right"), CompareLayout::Right);
        assert_eq!(CompareLayout::from_setting("popup"), CompareLayout::Popup);
        assert_eq!(CompareLayout::from_setting("other"), CompareLayout::Bottom);
    }
}
