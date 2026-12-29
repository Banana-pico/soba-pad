//! 画面分割(左右・上下の副ペイン)。独立カーソル・直接編集・IME 入力・双方向同期スクロールに対応する。
//! 主ペイン(エディタ本体)の領域を `ed_right()` / `work_bottom()` で縮めて副ペインを配置するため、
//! 主ペインの編集・IME・選択・検索の挙動を一切壊さない。

use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;

use crate::app::App;
use crate::gfx::{Pal, rgb};
use crate::layout::RowRef;
use crate::syntax::Group;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum SplitMode {
    #[default]
    Off,
    Right,
    Bottom,
}

#[derive(Default)]
pub struct SplitState {
    pub mode: SplitMode,
    /// 副ペインの先頭表示行
    pub top: usize,
    /// 副ペインにフォーカスがあるか
    pub focus: bool,
    /// 副ペインの独立カーソル位置・選択起点(文字位置)
    pub caret: usize,
    pub anchor: usize,
    /// 副ペイン内でドラッグ選択中か
    pub dragging: bool,
    /// 主ペインと副ペインのスクロールを同期するか
    pub sync_scroll: bool,
    /// 副ペインを Markdown プレビュー表示にするか(左右・上下どちらでも有効)
    pub md_preview: bool,
}

impl SplitState {
    pub fn sel(&self) -> (usize, usize) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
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

struct SplitHdrBtns {
    md_toggle: Option<(f32, f32)>,
    sync: (f32, f32),
    close: (f32, f32),
}

impl App {
    // ---- 画面分割 ----

    /// Markdown 文書のとき主ペイン上部に表示するヘッダバーの高さ(未分割・分割共通)
    pub fn main_split_hdr_h(&self) -> f32 {
        if self.doc().lang_name() == "Markdown" {
            26.0 * self.g.scale
        } else {
            0.0
        }
    }

    fn main_split_hdr_rect(&self) -> Option<R> {
        let h = self.main_split_hdr_h();
        if h <= 0.0 {
            return None;
        }
        let top = self.ed_top() - h;
        Some(R(self.ed_left(), top, self.ed_right(), self.ed_top()))
    }

    fn main_split_md_btn(&self, r: R) -> Option<(f32, f32)> {
        if self.doc().lang_name() != "Markdown" {
            return None;
        }
        let sc = self.g.scale;
        let pad_x = 8.0 * sc;
        let w = self.ui_width("編集 | 閲覧") + pad_x * 2.0;
        let left = r.0 + 8.0 * sc;
        Some((left, left + w))
    }

    /// 主ペイン分割ヘッダのクリック処理
    pub fn main_split_hdr_click(&mut self, x: f32, y: f32) -> bool {
        let Some(r) = self.main_split_hdr_rect() else {
            return false;
        };
        if !r.has(x, y) {
            return false;
        }
        if let Some((x0, x1)) = self.main_split_md_btn(r)
            && x >= x0
            && x < x1
        {
            self.toggle_md_view();
            return true;
        }
        self.split.focus = false;
        self.invalidate();
        true
    }

    /// 分割中の主ペイン上部ヘッダを描画する(副ペインヘッダと対称なデザイン)
    pub fn draw_main_split_header(&self, rt: &ID2D1HwndRenderTarget, p: &Pal) {
        let Some(r) = self.main_split_hdr_rect() else {
            return;
        };
        let sc = self.g.scale;
        let hdr_h = r.3 - r.1;
        let focused = !self.split_active_focus();
        let br = |c: u32, a: f32| unsafe { rt.CreateSolidColorBrush(&rgb(c, a), None).unwrap() };
        let (b_bg, b_surf, b_border, b_muted, b_accent, b_accent_bg) = (
            br(p.bg, 1.0),
            br(p.surface, 1.0),
            br(p.border, 1.0),
            br(p.muted, 1.0),
            br(p.accent, 1.0),
            br(p.accent, 0.16),
        );
        let md_on = self.md_active();
        unsafe {
            rt.PushAxisAlignedClip(&r.d2d(), D2D1_ANTIALIAS_MODE_ALIASED);
            rt.FillRectangle(&r.d2d(), &b_bg);
            if focused && self.split.mode != SplitMode::Off {
                rt.FillRectangle(
                    &D2D_RECT_F {
                        left: r.0,
                        top: r.1,
                        right: r.2,
                        bottom: r.1 + 2.0 * sc,
                    },
                    &b_accent,
                );
            }
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: r.0,
                    top: r.3 - 1.0,
                    right: r.2,
                    bottom: r.3,
                },
                &b_border,
            );
            let yc = r.1 + hdr_h / 2.0;
            let pad_x = 8.0 * sc;
            let md_btn = self.main_split_md_btn(r);
            if let Some(b) = md_btn {
                let rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: b.0,
                        top: r.1 + 3.0 * sc,
                        right: b.1,
                        bottom: r.3 - 3.0 * sc,
                    },
                    radiusX: 4.0 * sc,
                    radiusY: 4.0 * sc,
                };
                rt.FillRoundedRectangle(&rr, if md_on { &b_accent_bg } else { &b_surf });
                rt.DrawRoundedRectangle(&rr, if md_on { &b_accent } else { &b_border }, 1.0, None);
                let mut cx = b.0 + pad_x;
                let (b_ed, b_vw) = if md_on {
                    (&b_muted, &b_accent)
                } else {
                    (&b_accent, &b_muted)
                };
                self.ui_text(rt, "編集", cx, yc, b_ed);
                cx += self.ui_width("編集") + 4.0 * sc;
                self.ui_text(rt, "|", cx, yc, &b_muted);
                cx += self.ui_width("|") + 4.0 * sc;
                self.ui_text(rt, "閲覧", cx, yc, b_vw);
            }
            rt.PopAxisAlignedClip();
        }
    }

    /// 副ペインで Markdown プレビューが表示中か(左右・上下どちらでも動作、主ペインとは独立)
    pub fn md_split_active(&self) -> bool {
        self.split.mode != SplitMode::Off
            && self.split.md_preview
            && self.doc().lang_name() == "Markdown"
            && self.doc().len_chars() <= crate::mdview::MAX_CHARS
    }

    /// 副ペインの Markdown プレビュー本文矩形(ヘッダ直下)
    pub(crate) fn split_md_body_rect(&self) -> Option<(f32, f32, f32, f32)> {
        if !self.md_split_active() {
            return None;
        }
        let r = self.split_rect()?;
        let hdr_h = 26.0 * self.g.scale;
        let left = if self.split.mode == SplitMode::Right {
            r.0 + 1.0
        } else {
            r.0
        };
        Some((left, r.1 + hdr_h, r.2, r.3))
    }

    /// 副ペインの Markdown プレビュー表示をトグルする
    pub fn split_toggle_md_preview(&mut self) {
        if self.split.mode == SplitMode::Off {
            return;
        }
        if self.doc().lang_name() != "Markdown" {
            self.flash("Markdown の文書でプレビュー表示できます");
            return;
        }
        if self.doc().len_chars() > crate::mdview::MAX_CHARS {
            self.flash("文書が大きいため、プレビュー表示にできません");
            return;
        }
        if self.md_split_active() {
            self.split.md_preview = false;
        } else {
            self.split.md_preview = true;
            self.split.focus = false;
            self.split.dragging = false;
            self.doc().md_goto.set(Some(self.doc().top));
        }
        self.invalidate();
    }

    /// 左右分割時の副ペイン幅
    pub fn split_right_w(&self) -> f32 {
        if self.split.mode == SplitMode::Right {
            let avail = (self.client_width() - self.ed_left() - self.panel_w()).max(200.0);
            (avail * 0.48).max(160.0 * self.g.scale)
        } else {
            0.0
        }
    }

    /// 上下分割時の副ペイン高さ
    pub fn split_bottom_h(&self) -> f32 {
        if self.split.mode == SplitMode::Bottom {
            let avail =
                (self.client_height() - self.g.bot_px - self.bottom_panel_h() - self.ed_top())
                    .max(120.0);
            (avail * 0.48).max(100.0 * self.g.scale)
        } else {
            0.0
        }
    }

    fn split_rect(&self) -> Option<R> {
        match self.split.mode {
            SplitMode::Off => None,
            SplitMode::Right => {
                let x0 = self.ed_right();
                let x1 = self.client_width() - self.panel_w();
                Some(R(
                    x0,
                    self.g.top_px,
                    x1,
                    self.client_height() - self.g.bot_px - self.bottom_panel_h(),
                ))
            }
            SplitMode::Bottom => {
                let y0 = self.work_bottom();
                let y1 = self.client_height() - self.g.bot_px - self.bottom_panel_h();
                Some(R(
                    self.ed_left(),
                    y0,
                    self.client_width() - self.panel_w(),
                    y1,
                ))
            }
        }
    }

    /// 副ペインに表示するタブのインデックス(常に現在のアクティブタブと一致)
    fn split_doc_index(&self) -> usize {
        self.active
    }

    /// 副ペインが表示中で、かつフォーカスを持っているか
    pub fn split_active_focus(&self) -> bool {
        self.split.mode != SplitMode::Off && !self.md_split_active() && self.split.focus
    }

    /// 副ペインのフォーカスを主ペインと切り替える(F6)
    pub fn split_toggle_focus(&mut self) {
        if self.split.mode == SplitMode::Off || self.md_split_active() {
            return;
        }
        self.split.focus = !self.split.focus;
        self.comp.clear();
        self.comp_cur = 0;
        self.invalidate();
    }

    /// 同期スクロールを切り替える
    pub fn split_toggle_sync(&mut self) {
        self.split.sync_scroll = !self.split.sync_scroll;
        self.flash(if self.split.sync_scroll {
            "同期スクロールをオンにしました"
        } else {
            "同期スクロールをオフにしました"
        });
        self.invalidate();
    }

    /// 主ペインのスクロール量 `delta` を副ペインへ同期する
    pub fn split_sync_delta(&mut self, delta: isize) {
        if self.split.mode == SplitMode::Off || !self.split.sync_scroll {
            return;
        }
        if self.md_split_active() {
            self.doc().md_goto.set(Some(self.doc().top));
            return;
        }
        let idx = self.split_doc_index();
        let max = self.docs[idx].line_count().saturating_sub(1);
        self.split.top = (self.split.top as isize + delta).clamp(0, max as isize) as usize;
    }

    /// 副ペイン(編集)のスクロール量 `delta` を主ペインへ同期する
    fn split_sync_to_main(&mut self, delta: isize) {
        if self.split.mode == SplitMode::Off || !self.split.sync_scroll {
            return;
        }
        if self.md_active() {
            self.doc().md_goto.set(Some(self.split.top));
            return;
        }
        let main_max = self.doc().line_count().saturating_sub(1);
        let next = (self.doc().top as isize + delta).clamp(0, main_max as isize) as usize;
        self.doc_mut().top = next;
        self.doc_mut().top_sub = 0;
    }

    pub fn set_split(&mut self, mode: SplitMode) {
        if self.split.mode == mode && mode != SplitMode::Off {
            self.split.mode = SplitMode::Off;
            self.split.focus = false;
            self.split.dragging = false;
            self.split.md_preview = false;
        } else {
            self.split.mode = mode;
            if mode == SplitMode::Off {
                self.split.focus = false;
                self.split.dragging = false;
                self.split.md_preview = false;
            } else {
                self.split_sync_to_active_tab();
            }
        }
        self.reveal();
    }

    /// 現在のアクティブタブに合わせて副ペインの表示状態を整える(分割開始時・タブ切替時)
    pub fn split_on_tab_switch(&mut self) {
        if self.split.mode != SplitMode::Off {
            self.split_sync_to_active_tab();
        }
    }

    fn split_sync_to_active_tab(&mut self) {
        let is_md = self.doc().lang_name() == "Markdown"
            && self.doc().len_chars() <= crate::mdview::MAX_CHARS;
        if is_md && !self.md_active() {
            self.split.md_preview = true;
            self.split.focus = false;
            self.doc().md_goto.set(Some(self.doc().top));
        } else {
            self.split.md_preview = false;
            self.split.focus = is_md && self.md_active();
        }
        let (top, caret, anchor) = {
            let d = self.doc();
            (d.top, d.caret, d.anchor)
        };
        self.split.top = top;
        self.split.caret = caret;
        self.split.anchor = anchor;
        self.split.dragging = false;
    }

    fn split_visible_lines(&self) -> usize {
        let Some(r) = self.split_rect() else {
            return 1;
        };
        let hdr_h = 26.0 * self.g.scale;
        (((r.3 - (r.1 + hdr_h)) / self.g.lh.max(1.0)) as usize).max(1)
    }

    /// 副ペインのカーソル行が見える位置へスクロールする
    pub fn split_reveal(&mut self) {
        let idx = self.split_doc_index();
        let len = self.docs[idx].len_chars();
        self.split.caret = self.split.caret.min(len);
        self.split.anchor = self.split.anchor.min(len);
        let line = self.docs[idx].pos_to_lc(self.split.caret).0;
        let vis = self.split_visible_lines();
        let old_top = self.split.top;
        if line < self.split.top {
            self.split.top = line;
        } else if line >= self.split.top + vis {
            self.split.top = line + 1 - vis;
        }
        let delta = self.split.top as isize - old_top as isize;
        if delta != 0 {
            self.split_sync_to_main(delta);
        }
        self.invalidate();
    }

    /// 副ペインに表示される折り返し後の表示行一覧(主ペインの折り返し設定・キャッシュを共有)
    fn split_visible_rows(&self) -> Vec<RowRef> {
        let Some(r) = self.split_rect() else {
            return Vec::new();
        };
        let hdr_h = 26.0 * self.g.scale;
        let body_top = r.1 + hdr_h;
        let lh = self.g.lh.max(1.0);
        let d = self.doc();
        let line_count = d.line_count();
        let mut out = Vec::new();
        let mut y = body_top;
        let mut line = self.split.top.min(line_count.saturating_sub(1));
        while y < r.3 && line < line_count {
            let parts = self.rows(line);
            let n = parts.len();
            for (idx, range) in parts.into_iter().enumerate() {
                if y >= r.3 {
                    break;
                }
                out.push(RowRef {
                    line,
                    idx,
                    range,
                    last: idx + 1 == n,
                    y,
                });
                y += lh;
            }
            line += 1;
        }
        out
    }

    fn split_hit(&self, x: f32, y: f32) -> usize {
        let Some(r) = self.split_rect() else {
            return 0;
        };
        let rows = self.split_visible_rows();
        if rows.is_empty() {
            return 0;
        }
        let sc = self.g.scale;
        let d = self.doc();
        let row = rows
            .iter()
            .find(|rr| y >= rr.y && y < rr.y + self.g.lh)
            .unwrap_or_else(|| {
                if y < rows[0].y {
                    &rows[0]
                } else {
                    &rows[rows.len() - 1]
                }
            });
        let digits = d.line_count().to_string().len().max(2) as f32;
        let gut_w = digits * self.g.cw + 16.0 * sc;
        let tx = r.0 + gut_w + 6.0 * sc;
        let text: String = d
            .rope
            .line(row.line)
            .chars()
            .skip(row.range.0)
            .take(row.range.1.saturating_sub(row.range.0))
            .collect();
        let col = if x <= tx || text.is_empty() {
            0
        } else {
            let layout = self.layout(&text);
            let (mut trailing, mut inside) = (windows::core::BOOL(0), windows::core::BOOL(0));
            let mut m = DWRITE_HIT_TEST_METRICS::default();
            unsafe {
                let _ =
                    layout.HitTestPoint((x - tx).max(0.0), 0.0, &mut trailing, &mut inside, &mut m);
            }
            let mut u = m.textPosition as usize
                + if trailing.as_bool() {
                    m.length as usize
                } else {
                    0
                };
            let mut chars = 0;
            for c in text.chars() {
                if u == 0 {
                    break;
                }
                u = u.saturating_sub(c.len_utf16());
                chars += 1;
            }
            chars
        };
        d.lc_to_pos(row.line, row.range.0 + col)
    }

    pub fn split_wheel(&mut self, rows: isize) -> bool {
        let Some(r) = self.split_rect() else {
            return false;
        };
        if !r.has(self.mouse.0, self.mouse.1) {
            return false;
        }
        if self.md_split_active() {
            self.md_scroll_by(rows as f32 * 24.0 * self.g.scale);
            return true;
        }
        let idx = self.split_doc_index();
        let max = self.docs[idx].line_count().saturating_sub(1);
        let old_top = self.split.top;
        self.split.top = (self.split.top as isize + rows).clamp(0, max as isize) as usize;
        let delta = self.split.top as isize - old_top as isize;
        if delta != 0 {
            self.split_sync_to_main(delta);
        }
        self.invalidate();
        true
    }

    /// 副ペインヘッダ内のボタン配置(描画とクリック判定で共通使用)
    fn split_hdr_layout(&self, r: R) -> SplitHdrBtns {
        let sc = self.g.scale;
        let d = self.doc();
        let gap = 6.0 * sc;
        let pad_x = 8.0 * sc;
        let mut right = r.2 - 6.0 * sc;

        // × ボタン
        let close_w = 22.0 * sc;
        let close = (right - close_w, right);
        right = close.0 - gap;

        // 同期ボタン(右寄せ)
        let sync_w = self.ui_width("同期") + pad_x * 2.0;
        let sync = (right - sync_w, right);

        // Markdown 文書表示中のみ「編集 | 閲覧」トグル(左寄せ)
        let md_toggle = if d.lang_name() == "Markdown" {
            let w = self.ui_width("編集 | 閲覧") + pad_x * 2.0;
            let left = r.0 + 8.0 * sc;
            Some((left, left + w))
        } else {
            None
        };

        SplitHdrBtns {
            md_toggle,
            sync,
            close,
        }
    }

    pub fn split_click(&mut self, x: f32, y: f32, shift: bool) -> bool {
        let Some(r) = self.split_rect() else {
            return false;
        };
        if !r.has(x, y) {
            return false;
        }
        let sc = self.g.scale;
        let hdr_h = 26.0 * sc;
        if y < r.1 + hdr_h {
            let btns = self.split_hdr_layout(r);
            let in_x = |b: (f32, f32)| x >= b.0 && x < b.1;
            if in_x(btns.close) {
                self.set_split(SplitMode::Off);
                return true;
            }
            if in_x(btns.sync) {
                self.split_toggle_sync();
                return true;
            }
            if btns.md_toggle.is_some_and(in_x) {
                self.split_toggle_md_preview();
                return true;
            }
            if !self.md_split_active() {
                self.split.focus = true;
                self.invalidate();
            }
            return true;
        }
        if self.md_split_active() {
            return self.md_click(x, y);
        }
        // 本文クリック: 副ペインにフォーカスを移し、直接編集できる位置へカーソルを置く
        self.find.focus = crate::find::Focus::Editor;
        self.split.focus = true;
        self.split.dragging = true;
        let pos = self.split_hit(x, y);
        self.split.caret = pos;
        if !shift {
            self.split.anchor = pos;
        }
        unsafe {
            windows::Win32::UI::Input::KeyboardAndMouse::SetCapture(self.hwnd);
        }
        self.split_reveal();
        true
    }

    pub fn split_drag(&mut self, x: f32, y: f32) -> bool {
        if !self.split.dragging {
            return false;
        }
        let pos = self.split_hit(x, y);
        self.split.caret = pos;
        self.split_reveal();
        true
    }

    pub fn split_drag_end(&mut self) {
        self.split.dragging = false;
    }

    /// 副ペインへのテキスト挿入(文字入力・IME確定・貼り付け)
    pub fn split_insert_text(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        let idx = self.split_doc_index();
        if self.docs[idx].tail.is_some() {
            self.flash("末尾追従中は編集できません");
            return;
        }
        let (a, b) = self.split.sel();
        let len = self.docs[idx].len_chars();
        let (a, b) = (a.min(len), b.min(len));
        // 主ペインのカーソル位置を壊さないよう退避(同一文書分割時)
        let saved_main = (self.docs[idx].caret, self.docs[idx].anchor);
        self.docs[idx].apply(a, b - a, s, true);
        let new_pos = a + s.chars().count();
        self.split.caret = new_pos;
        self.split.anchor = new_pos;
        if idx == self.active {
            let new_len = self.docs[idx].len_chars();
            self.docs[idx].caret = saved_main.0.min(new_len);
            self.docs[idx].anchor = saved_main.1.min(new_len);
        }
        self.split_reveal();
    }

    /// 副ペインにフォーカスがあるときのキー操作。処理したら true。
    pub fn split_key(&mut self, vk: u16, ctrl: bool, shift: bool) -> bool {
        if !self.split_active_focus() {
            return false;
        }
        use windows::Win32::UI::Input::KeyboardAndMouse::*;
        let idx = self.split_doc_index();
        let len = self.docs[idx].len_chars();
        self.split.caret = self.split.caret.min(len);
        self.split.anchor = self.split.anchor.min(len);
        let (line, col) = self.docs[idx].pos_to_lc(self.split.caret);
        let page = self.split_visible_lines();
        let move_to = |split: &mut SplitState, p: usize| {
            split.caret = p.min(len);
            if !shift {
                split.anchor = split.caret;
            }
        };
        let cur_caret = self.split.caret;
        match VIRTUAL_KEY(vk) {
            VK_LEFT => move_to(&mut self.split, cur_caret.saturating_sub(1)),
            VK_RIGHT => move_to(&mut self.split, (cur_caret + 1).min(len)),
            VK_UP => {
                let target = self.docs[idx].lc_to_pos(line.saturating_sub(1), col);
                move_to(&mut self.split, target);
            }
            VK_DOWN => {
                let target = self.docs[idx].lc_to_pos(
                    (line + 1).min(self.docs[idx].line_count().saturating_sub(1)),
                    col,
                );
                move_to(&mut self.split, target);
            }
            VK_PRIOR => {
                let target = self.docs[idx].lc_to_pos(line.saturating_sub(page), col);
                move_to(&mut self.split, target);
            }
            VK_NEXT => {
                let target = self.docs[idx].lc_to_pos(
                    (line + page).min(self.docs[idx].line_count().saturating_sub(1)),
                    col,
                );
                move_to(&mut self.split, target);
            }
            VK_HOME => {
                let p = if ctrl {
                    0
                } else {
                    self.docs[idx].lc_to_pos(line, 0)
                };
                move_to(&mut self.split, p);
            }
            VK_END => {
                let p = if ctrl {
                    len
                } else {
                    self.docs[idx].lc_to_pos(line, usize::MAX / 2)
                };
                move_to(&mut self.split, p);
            }
            VK_BACK | VK_DELETE => {
                if self.docs[idx].tail.is_some() {
                    self.flash("末尾追従中は編集できません");
                    return true;
                }
                let (a, b) = self.split.sel();
                let (del_a, del_b) = if b > a {
                    (a, b)
                } else if VIRTUAL_KEY(vk) == VK_BACK {
                    if a == 0 {
                        return true;
                    }
                    (a - 1, a)
                } else {
                    if a >= len {
                        return true;
                    }
                    (a, a + 1)
                };
                let saved_main = (self.docs[idx].caret, self.docs[idx].anchor);
                self.docs[idx].apply(del_a, del_b - del_a, "", true);
                self.split.caret = del_a;
                self.split.anchor = del_a;
                if idx == self.active {
                    let nl = self.docs[idx].len_chars();
                    self.docs[idx].caret = saved_main.0.min(nl);
                    self.docs[idx].anchor = saved_main.1.min(nl);
                }
            }
            VK_TAB if !ctrl => {
                let unit = self.docs[idx].indent_unit();
                self.split_insert_text(&unit);
                return true;
            }
            VK_A if ctrl => {
                self.split.anchor = 0;
                self.split.caret = len;
            }
            VK_C if ctrl => {
                let (a, b) = self.split.sel();
                if b > a {
                    let t = self.docs[idx].rope.slice(a..b).to_string();
                    self.set_clipboard(&t);
                }
                return true;
            }
            VK_X if ctrl => {
                let (a, b) = self.split.sel();
                if b > a {
                    let t = self.docs[idx].rope.slice(a..b).to_string();
                    self.set_clipboard(&t);
                    self.split_insert_text("");
                    // 空挿入では消えないため直接 apply
                    if self.docs[idx].tail.is_none() {
                        let saved_main = (self.docs[idx].caret, self.docs[idx].anchor);
                        self.docs[idx].apply(a, b - a, "", true);
                        self.split.caret = a;
                        self.split.anchor = a;
                        if idx == self.active {
                            let nl = self.docs[idx].len_chars();
                            self.docs[idx].caret = saved_main.0.min(nl);
                            self.docs[idx].anchor = saved_main.1.min(nl);
                        }
                    }
                }
            }
            VK_V if ctrl => {
                let clip = self
                    .get_clipboard()
                    .replace("\r\n", "\n")
                    .replace('\r', "\n");
                self.split_insert_text(&clip);
                return true;
            }
            VK_Z if ctrl => {
                if self.docs[idx].tail.is_none() {
                    self.docs[idx].do_undo();
                    self.split.caret = self.docs[idx].caret;
                    self.split.anchor = self.docs[idx].anchor;
                }
            }
            VK_Y if ctrl => {
                if self.docs[idx].tail.is_none() {
                    self.docs[idx].do_redo();
                    self.split.caret = self.docs[idx].caret;
                    self.split.anchor = self.docs[idx].anchor;
                }
            }
            VK_S if ctrl => {
                // 副ペインが別タブなら一時的に切り替えて保存する
                let prev = self.active;
                self.active = idx;
                self.save(shift);
                self.active = prev;
                self.invalidate();
                return true;
            }
            _ => return false,
        }
        self.split_reveal();
        true
    }

    /// 副ペインで見えている行範囲の構文ハイライトを取得する
    pub fn split_visible_highlights(&mut self) -> Vec<(usize, usize, Group)> {
        if self.split.mode == SplitMode::Off || self.md_split_active() {
            return Vec::new();
        }
        let rows = self.split_visible_rows();
        let mut out = Vec::new();
        for row in &rows {
            let ls = self.doc().rope.line_to_char(row.line);
            out.extend(
                self.doc_mut()
                    .syntax_highlights(ls + row.range.0, ls + row.range.1),
            );
        }
        out
    }

    pub fn draw_split(
        &self,
        rt: &ID2D1HwndRenderTarget,
        p: &Pal,
        hl: &[(usize, usize, Group)],
        syn_brushes: &[ID2D1SolidColorBrush],
    ) {
        let Some(r) = self.split_rect() else {
            return;
        };
        let md_preview = self.md_split_active();
        let sc = self.g.scale;
        let hdr_h = 26.0 * sc;
        let idx = self.split_doc_index();
        let d = &self.docs[idx];
        let focused = self.split.focus && !md_preview;
        let br = |c: u32, a: f32| unsafe { rt.CreateSolidColorBrush(&rgb(c, a), None).unwrap() };
        let (b_bg, b_surf, b_border, b_text, b_muted, b_accent) = (
            br(p.bg, 1.0),
            br(p.surface, 1.0),
            br(p.border, 1.0),
            br(p.text, 1.0),
            br(p.muted, 1.0),
            br(p.accent, 1.0),
        );
        let b_sel = br(p.sel, 0.55);
        let b_active_line = br(p.accent, 0.08);
        let fmt = self.g.fmt.clone().unwrap();
        let len = d.len_chars();
        let caret = self.split.caret.min(len);
        let (sa, sb) = (self.split.sel().0.min(len), self.split.sel().1.min(len));
        let (cl, cc) = d.pos_to_lc(caret);
        unsafe {
            rt.PushAxisAlignedClip(&r.d2d(), D2D1_ANTIALIAS_MODE_ALIASED);
            rt.FillRectangle(&r.d2d(), &b_surf);
            // ヘッダ
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: r.0,
                    top: r.1,
                    right: r.2,
                    bottom: r.1 + hdr_h,
                },
                &b_bg,
            );
            if focused {
                // アクティブペインの上端にアクセントライン
                rt.FillRectangle(
                    &D2D_RECT_F {
                        left: r.0,
                        top: r.1,
                        right: r.2,
                        bottom: r.1 + 2.0 * sc,
                    },
                    &b_accent,
                );
            }
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: r.0,
                    top: r.1 + hdr_h - 1.0,
                    right: r.2,
                    bottom: r.1 + hdr_h,
                },
                &b_border,
            );
            let yc = r.1 + hdr_h / 2.0;
            let btns = self.split_hdr_layout(r);
            let pad_x = 8.0 * sc;
            let pill_top = r.1 + 3.0 * sc;
            let pill_bot = r.1 + hdr_h - 3.0 * sc;
            let b_accent_bg = br(p.accent, 0.16);
            let draw_pill = |b: (f32, f32), active: bool| {
                let rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: b.0,
                        top: pill_top,
                        right: b.1,
                        bottom: pill_bot,
                    },
                    radiusX: 4.0 * sc,
                    radiusY: 4.0 * sc,
                };
                rt.FillRoundedRectangle(&rr, if active { &b_accent_bg } else { &b_surf });
                rt.DrawRoundedRectangle(&rr, if active { &b_accent } else { &b_border }, 1.0, None);
            };

            // Markdown 時: 編集 | 閲覧 ピル
            if let Some(b) = btns.md_toggle {
                draw_pill(b, md_preview);
                let mut cx = b.0 + pad_x;
                let (b_ed, b_vw) = if md_preview {
                    (&b_muted, &b_accent)
                } else {
                    (&b_accent, &b_muted)
                };
                self.ui_text(rt, "編集", cx, yc, b_ed);
                cx += self.ui_width("編集") + 4.0 * sc;
                self.ui_text(rt, "|", cx, yc, &b_muted);
                cx += self.ui_width("|") + 4.0 * sc;
                self.ui_text(rt, "閲覧", cx, yc, b_vw);
            }

            // 同期ボタン(ON 時はアクセントピル)
            draw_pill(btns.sync, self.split.sync_scroll);
            self.ui_text(
                rt,
                "同期",
                btns.sync.0 + pad_x,
                yc,
                if self.split.sync_scroll {
                    &b_accent
                } else {
                    &b_muted
                },
            );

            // × ボタン
            let xw = self.ui_width("\u{00d7}");
            self.ui_text(
                rt,
                "\u{00d7}",
                (btns.close.0 + btns.close.1 - xw) / 2.0,
                yc,
                &b_muted,
            );

            if md_preview {
                // 分割境界線を描いてクリップを外してから、既存の draw_md へ描画を委譲
                if self.split.mode == SplitMode::Right {
                    rt.FillRectangle(
                        &D2D_RECT_F {
                            left: r.0,
                            top: r.1,
                            right: r.0 + 1.0,
                            bottom: r.3,
                        },
                        &b_border,
                    );
                } else {
                    rt.FillRectangle(
                        &D2D_RECT_F {
                            left: r.0,
                            top: r.1,
                            right: r.2,
                            bottom: r.1 + 1.0,
                        },
                        &b_border,
                    );
                }
                rt.PopAxisAlignedClip();
                if let Some(body) = self.split_md_body_rect() {
                    self.draw_md_in(rt, p, body);
                }
                return;
            }

            // 本文(主ペインの折り返し・空白/改行/制御文字可視化・インデントガイドを引き継ぐ)
            let digits = d.line_count().to_string().len().max(2) as f32;
            let gut_w = digits * self.g.cw + 16.0 * sc;
            let tx = r.0 + gut_w + 6.0 * sc;
            let b_guide = br(p.border, 0.45);
            let indent_w = d.tab_size.clamp(1, 16) as usize;
            let rows = self.split_visible_rows();
            for row in &rows {
                let line = row.line;
                let y = row.y;
                if focused && line == cl && sa == sb {
                    rt.FillRectangle(
                        &D2D_RECT_F {
                            left: r.0,
                            top: y,
                            right: r.2,
                            bottom: y + self.g.lh,
                        },
                        &b_active_line,
                    );
                }
                if row.idx == 0 {
                    let num = (line + 1).to_string();
                    let u_num: Vec<u16> = num.encode_utf16().collect();
                    rt.DrawText(
                        &u_num,
                        &fmt,
                        &D2D_RECT_F {
                            left: r.0 + 4.0 * sc,
                            top: y + self.g.ty,
                            right: r.0 + gut_w - 6.0 * sc,
                            bottom: y + self.g.lh,
                        },
                        if focused && line == cl {
                            &b_text
                        } else {
                            &b_muted
                        },
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
                // インデントガイド
                if row.idx == 0 && indent_w >= 2 {
                    let mut cols = 0usize;
                    for c in d.rope.line(line).chars() {
                        if c == ' ' {
                            cols += 1;
                        } else if c == '\t' {
                            cols += indent_w - (cols % indent_w);
                        } else {
                            break;
                        }
                    }
                    let mut k = indent_w;
                    while k <= cols {
                        let gx = tx + k as f32 * self.g.cw;
                        if gx < r.2 {
                            rt.FillRectangle(
                                &D2D_RECT_F {
                                    left: gx,
                                    top: y,
                                    right: gx + 1.0,
                                    bottom: y + self.g.lh,
                                },
                                &b_guide,
                            );
                        }
                        k += indent_w;
                    }
                }
                let plain: String = d
                    .rope
                    .line(line)
                    .chars()
                    .skip(row.range.0)
                    .take(row.range.1.saturating_sub(row.range.0))
                    .collect();
                let mut text = plain.clone();
                // 副ペインにフォーカスがあり IME 変換中ならこの表示行内のカーソル位置へ差し込む
                let caret_in_row = focused
                    && line == cl
                    && cc >= row.range.0
                    && (cc < row.range.1 || (row.last && cc == row.range.1));
                let has_comp = caret_in_row && !self.comp.is_empty();
                if has_comp {
                    let local_cc = cc - row.range.0;
                    let at = text
                        .char_indices()
                        .nth(local_cc)
                        .map(|(k, _)| k)
                        .unwrap_or(text.len());
                    text.insert_str(at, &self.comp);
                }
                let layout = self.layout(&text);
                // 構文ハイライト(主ペインと同じ配色・装飾を可視行へ適用)
                let ls = d.rope.line_to_char(line);
                if !has_comp && !plain.is_empty() && !hl.is_empty() {
                    for (s0, len, group) in self.row_spans(hl, ls, row.range, &plain) {
                        let range = DWRITE_TEXT_RANGE {
                            startPosition: s0,
                            length: len,
                        };
                        if let Some(br) = syn_brushes.get(group.index()) {
                            let _ = layout.SetDrawingEffect(br, range);
                        }
                        match group {
                            Group::Comment | Group::Emph => {
                                let _ = layout.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, range);
                            }
                            Group::Heading | Group::Strong => {
                                let _ = layout.SetFontWeight(DWRITE_FONT_WEIGHT_BOLD, range);
                            }
                            Group::Link => {
                                let _ = layout.SetUnderline(true, range);
                            }
                            _ => {}
                        }
                    }
                }
                let x_of = |c_idx: usize| -> f32 {
                    let u16_pos: u32 = text.chars().take(c_idx).map(|c| c.len_utf16() as u32).sum();
                    let (mut px, mut py) = (0.0f32, 0.0f32);
                    let mut m = DWRITE_HIT_TEST_METRICS::default();
                    let _ = layout.HitTestTextPosition(u16_pos, false, &mut px, &mut py, &mut m);
                    px
                };
                // 選択範囲ハイライト
                let (row_a, row_b) = (ls + row.range.0, ls + row.range.1);
                if sb > row_a && sa <= row_b && sa != sb {
                    let c0 = sa.max(row_a) - row_a;
                    let c1 = sb.min(row_b) - row_a;
                    let x0 = tx + x_of(c0);
                    let mut x1 = tx + x_of(c1);
                    if row.last && sb > row_b {
                        x1 += self.g.cw;
                    }
                    rt.FillRectangle(
                        &D2D_RECT_F {
                            left: x0,
                            top: y,
                            right: x1,
                            bottom: y + self.g.lh,
                        },
                        &b_sel,
                    );
                }
                rt.DrawTextLayout(
                    windows_numerics::Vector2 {
                        X: tx,
                        Y: y + self.g.ty,
                    },
                    &layout,
                    &b_text,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
                // 空白・タブ・改行・制御文字の可視化(主ペインと共通の draw_marks を再利用)
                self.draw_marks(rt, row, y, tx, (&plain, &text), p);
                // キャレット描画
                if caret_in_row {
                    let cur_chars = self.comp.chars().take(self.comp_cur).count();
                    let cx = tx + x_of((cc - row.range.0) + cur_chars);
                    rt.FillRectangle(
                        &D2D_RECT_F {
                            left: cx,
                            top: y,
                            right: cx + 1.5 * sc,
                            bottom: y + self.g.lh,
                        },
                        &b_accent,
                    );
                }
            }
            // 分割境界線
            let bd_brush = if focused { &b_accent } else { &b_border };
            if self.split.mode == SplitMode::Right {
                rt.FillRectangle(
                    &D2D_RECT_F {
                        left: r.0,
                        top: r.1,
                        right: r.0 + 1.0,
                        bottom: r.3,
                    },
                    bd_brush,
                );
            } else {
                rt.FillRectangle(
                    &D2D_RECT_F {
                        left: r.0,
                        top: r.1,
                        right: r.2,
                        bottom: r.1 + 1.0,
                    },
                    bd_brush,
                );
            }
            rt.PopAxisAlignedClip();
        }
    }
}
