//! 画面分割(左右・上下の副ペイン)と、2 ファイル / 2 タブの差分比較(Myers 法)。
//! 主ペイン(エディタ本体)の領域を `ed_right()` / `work_bottom()` で縮めて副ペインを配置するため、
//! 主ペインの編集・IME・選択・検索の挙動を一切壊さない。

use std::path::Path;

use sobapad_core::file::decode_detailed;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;

use crate::app::App;
use crate::dialogs;
use crate::diff::{self, Kind, Row};
use crate::gfx::{Pal, rgb};

const MAX_DIFF_LINES: usize = 20_000;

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
    /// 副ペインに表示する文書 ID。None のときは現在アクティブな文書を表示する(同一ファイル分割)
    pub doc_id: Option<u32>,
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
}

impl SplitState {
    pub fn sel(&self) -> (usize, usize) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }
}

#[derive(Default)]
pub struct CompareUi {
    pub open: bool,
    pub summary: String,
    pub rows: Vec<Row>,
    pub scroll: usize,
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

impl App {
    // ---- 画面分割 ----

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
                (self.client_height() - self.g.bot_px - self.fif_h() - self.ed_top()).max(120.0);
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
                    self.client_height() - self.g.bot_px - self.fif_h(),
                ))
            }
            SplitMode::Bottom => {
                let y0 = self.work_bottom();
                let y1 = self.client_height() - self.g.bot_px - self.fif_h();
                Some(R(
                    self.ed_left(),
                    y0,
                    self.client_width() - self.panel_w(),
                    y1,
                ))
            }
        }
    }

    /// 副ペインに表示するタブのインデックス
    fn split_doc_index(&self) -> usize {
        if let Some(id) = self.split.doc_id
            && let Some(i) = self.docs.iter().position(|d| d.id == id)
        {
            return i;
        }
        self.active
    }

    /// 副ペインが表示中で、かつフォーカスを持っているか
    pub fn split_active_focus(&self) -> bool {
        self.split.mode != SplitMode::Off && self.split.focus
    }

    /// 副ペインのフォーカスを主ペインと切り替える(F6)
    pub fn split_toggle_focus(&mut self) {
        if self.split.mode == SplitMode::Off {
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
        let idx = self.split_doc_index();
        let max = self.docs[idx].line_count().saturating_sub(1);
        self.split.top = (self.split.top as isize + delta).clamp(0, max as isize) as usize;
    }

    pub fn set_split(&mut self, mode: SplitMode) {
        if self.split.mode == mode && mode != SplitMode::Off {
            self.split.mode = SplitMode::Off;
            self.split.doc_id = None;
            self.split.focus = false;
            self.split.dragging = false;
        } else {
            self.split.mode = mode;
            if mode == SplitMode::Off {
                self.split.doc_id = None;
                self.split.focus = false;
                self.split.dragging = false;
            } else {
                // 他にタブがあれば次のタブを、1 つだけなら同一タブを表示
                if self.docs.len() > 1 {
                    let other = (self.active + 1) % self.docs.len();
                    self.split.doc_id = Some(self.docs[other].id);
                } else {
                    self.split.doc_id = None;
                }
                let idx = self.split_doc_index();
                self.split.top = self.docs[idx].top;
                self.split.caret = self.docs[idx].caret;
                self.split.anchor = self.docs[idx].anchor;
                self.split.focus = false;
            }
        }
        self.reveal();
    }

    pub fn split_cycle_doc(&mut self) {
        if self.docs.len() <= 1 {
            self.split.doc_id = None;
            return;
        }
        let cur = self.split_doc_index();
        let next = (cur + 1) % self.docs.len();
        self.split.doc_id = Some(self.docs[next].id);
        self.split.top = self.docs[next].top;
        self.split.caret = self.docs[next].caret;
        self.split.anchor = self.docs[next].anchor;
        self.invalidate();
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
        if line < self.split.top {
            self.split.top = line;
        } else if line >= self.split.top + vis {
            self.split.top = line + 1 - vis;
        }
        self.invalidate();
    }

    fn split_hit(&self, x: f32, y: f32) -> usize {
        let Some(r) = self.split_rect() else {
            return 0;
        };
        let sc = self.g.scale;
        let hdr_h = 26.0 * sc;
        let idx = self.split_doc_index();
        let d = &self.docs[idx];
        let line = (self.split.top + ((y - (r.1 + hdr_h)).max(0.0) / self.g.lh.max(1.0)) as usize)
            .min(d.line_count().saturating_sub(1));
        let digits = d.line_count().to_string().len().max(2) as f32;
        let gut_w = digits * self.g.cw + 16.0 * sc;
        let tx = r.0 + gut_w + 6.0 * sc;
        let text: String = d
            .rope
            .line(line)
            .chars()
            .take(d.line_len(line).min(400))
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
        d.lc_to_pos(line, col)
    }

    pub fn split_wheel(&mut self, rows: isize) -> bool {
        let Some(r) = self.split_rect() else {
            return false;
        };
        if !r.has(self.mouse.0, self.mouse.1) {
            return false;
        }
        let idx = self.split_doc_index();
        let max = self.docs[idx].line_count().saturating_sub(1);
        self.split.top = (self.split.top as isize + rows).clamp(0, max as isize) as usize;
        if self.split.sync_scroll {
            let main_max = self.doc().line_count().saturating_sub(1);
            let next = (self.doc().top as isize + rows).clamp(0, main_max as isize) as usize;
            self.doc_mut().top = next;
            self.doc_mut().top_sub = 0;
        }
        self.invalidate();
        true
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
            // 右端 × で分割解除
            if x >= r.2 - 28.0 * sc {
                self.set_split(SplitMode::Off);
                return true;
            }
            // 「切替」で次のタブへ
            if x >= r.2 - 76.0 * sc {
                self.split_cycle_doc();
                return true;
            }
            // 「比較」で主ペインと副ペインを比較
            if x >= r.2 - 124.0 * sc {
                let idx = self.split_doc_index();
                self.compare_with_tab(idx);
                return true;
            }
            // 「同期」で同期スクロール切替
            if x >= r.2 - 178.0 * sc {
                self.split_toggle_sync();
                return true;
            }
            self.split.focus = true;
            self.invalidate();
            return true;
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

    pub fn draw_split(&self, rt: &ID2D1HwndRenderTarget, p: &Pal) {
        let Some(r) = self.split_rect() else {
            return;
        };
        let sc = self.g.scale;
        let hdr_h = 26.0 * sc;
        let idx = self.split_doc_index();
        let d = &self.docs[idx];
        let focused = self.split.focus;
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
            let suffix = if idx == self.active { " (同一)" } else { "" };
            let dirty = if d.dirty { "● " } else { "" };
            let title = format!("{dirty}{}{suffix}", d.title());
            self.ui_text(
                rt,
                &title,
                r.0 + 10.0 * sc,
                yc,
                if focused { &b_text } else { &b_muted },
            );
            self.ui_text(
                rt,
                if self.split.sync_scroll {
                    "同期ON"
                } else {
                    "同期"
                },
                r.2 - 172.0 * sc,
                yc,
                if self.split.sync_scroll {
                    &b_accent
                } else {
                    &b_muted
                },
            );
            self.ui_text(rt, "比較", r.2 - 116.0 * sc, yc, &b_muted);
            self.ui_text(rt, "切替", r.2 - 68.0 * sc, yc, &b_muted);
            self.ui_text(rt, "\u{00d7}", r.2 - 20.0 * sc, yc, &b_muted);

            // 本文
            let body_top = r.1 + hdr_h;
            let digits = d.line_count().to_string().len().max(2) as f32;
            let gut_w = digits * self.g.cw + 16.0 * sc;
            let tx = r.0 + gut_w + 6.0 * sc;
            let vis = (((r.3 - body_top) / self.g.lh.max(1.0)).ceil() as usize).max(1);
            for i in 0..vis {
                let line = self.split.top + i;
                if line >= d.line_count() {
                    break;
                }
                let y = body_top + i as f32 * self.g.lh;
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
                let mut text: String = d
                    .rope
                    .line(line)
                    .chars()
                    .take(d.line_len(line).min(400))
                    .collect();
                // 副ペインにフォーカスがあり IME 変換中ならカーソル位置へ差し込む
                if focused && line == cl && !self.comp.is_empty() {
                    let at = text
                        .char_indices()
                        .nth(cc)
                        .map(|(k, _)| k)
                        .unwrap_or(text.len());
                    text.insert_str(at, &self.comp);
                }
                let layout = self.layout(&text);
                let x_of = |c_idx: usize| -> f32 {
                    let u16_pos: u32 = text.chars().take(c_idx).map(|c| c.len_utf16() as u32).sum();
                    let (mut px, mut py) = (0.0f32, 0.0f32);
                    let mut m = DWRITE_HIT_TEST_METRICS::default();
                    let _ = layout.HitTestTextPosition(u16_pos, false, &mut px, &mut py, &mut m);
                    px
                };
                // 選択範囲ハイライト
                let ls = d.rope.line_to_char(line);
                let le = ls + d.line_len(line);
                if sb > ls && sa <= le && sa != sb {
                    let c0 = sa.saturating_sub(ls);
                    let c1 = sb.min(le).saturating_sub(ls);
                    let x0 = tx + x_of(c0);
                    let mut x1 = tx + x_of(c1);
                    if sb > le {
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
                    windows_numerics::Vector2 { X: tx, Y: y },
                    &layout,
                    &b_text,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
                // キャレット描画
                if focused && line == cl {
                    let cur_chars = self.comp.chars().take(self.comp_cur).count();
                    let cx = tx + x_of(cc + cur_chars);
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

    // ---- 2 ファイル / 2 タブ差分比較(Diff) ----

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
        self.compare = CompareUi {
            open: true,
            summary,
            rows,
            scroll: 0,
        };
        self.invalidate();
    }

    pub fn close_compare(&mut self) {
        self.compare.open = false;
        self.invalidate();
    }

    fn compare_box(&self) -> R {
        let (w, h, sc) = (self.client_width(), self.client_height(), self.g.scale);
        let bw = (w - 64.0 * sc).clamp(320.0 * sc, 1000.0 * sc);
        let bh = (h - 64.0 * sc).clamp(240.0 * sc, 720.0 * sc);
        let x0 = (w - bw) / 2.0;
        let y0 = (h - bh) / 2.0;
        R(x0, y0, x0 + bw, y0 + bh)
    }

    pub fn compare_click(&mut self, x: f32, y: f32) -> bool {
        if !self.compare.open {
            return false;
        }
        let b = self.compare_box();
        let sc = self.g.scale;
        if !b.has(x, y) || (x >= b.2 - 36.0 * sc && y < b.1 + 36.0 * sc) {
            self.close_compare();
        }
        true
    }

    pub fn compare_wheel(&mut self, rows: isize) -> bool {
        if !self.compare.open {
            return false;
        }
        let b = self.compare_box();
        let vis = (((b.3 - b.1 - 68.0 * self.g.scale) / (20.0 * self.g.scale)) as usize).max(1);
        let max = self.compare.rows.len().saturating_sub(vis);
        self.compare.scroll = (self.compare.scroll as isize + rows).clamp(0, max as isize) as usize;
        self.invalidate();
        true
    }

    pub fn compare_key(&mut self, vk: u16) -> bool {
        if !self.compare.open {
            return false;
        }
        use windows::Win32::UI::Input::KeyboardAndMouse::*;
        match VIRTUAL_KEY(vk) {
            VK_ESCAPE => self.close_compare(),
            VK_DOWN => {
                self.compare_wheel(3);
            }
            VK_UP => {
                self.compare_wheel(-3);
            }
            VK_NEXT => {
                self.compare_wheel(15);
            }
            VK_PRIOR => {
                self.compare_wheel(-15);
            }
            _ => {}
        }
        true
    }

    pub fn draw_compare(&self, rt: &ID2D1HwndRenderTarget, p: &Pal) {
        if !self.compare.open {
            return;
        }
        let sc = self.g.scale;
        let b = self.compare_box();
        let br = |c: u32, a: f32| unsafe { rt.CreateSolidColorBrush(&rgb(c, a), None).unwrap() };
        let (b_bg, b_surf, b_border, b_text, b_muted) = (
            br(p.bg, 1.0),
            br(p.surface, 1.0),
            br(p.border, 1.0),
            br(p.text, 1.0),
            br(p.muted, 1.0),
        );
        let b_add = br(if self.dark { 0x1e4620 } else { 0xdafbe1 }, 0.85);
        let b_del = br(if self.dark { 0x5c1f24 } else { 0xffebe9 }, 0.85);
        let fmt = self.g.fmt.clone().unwrap();
        unsafe {
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: self.client_width(),
                    bottom: self.client_height(),
                },
                &br(0x000000, 0.28),
            );
            let rr = D2D1_ROUNDED_RECT {
                rect: b.d2d(),
                radiusX: 8.0 * sc,
                radiusY: 8.0 * sc,
            };
            rt.FillRoundedRectangle(&rr, &b_surf);
            rt.DrawRoundedRectangle(&rr, &b_border, 1.0, None);

            // ヘッダ
            let hdr_y1 = b.1 + 40.0 * sc;
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: b.0 + 1.0,
                    top: hdr_y1 - 1.0,
                    right: b.2 - 1.0,
                    bottom: hdr_y1,
                },
                &b_border,
            );
            self.ui_text(
                rt,
                &format!("ファイル比較: {}", self.compare.summary),
                b.0 + 14.0 * sc,
                b.1 + 20.0 * sc,
                &b_text,
            );
            self.ui_text(rt, "\u{00d7}", b.2 - 24.0 * sc, b.1 + 20.0 * sc, &b_muted);

            // 差分行
            let body = R(b.0 + 1.0, hdr_y1 + 4.0 * sc, b.2 - 1.0, b.3 - 8.0 * sc);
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
}
