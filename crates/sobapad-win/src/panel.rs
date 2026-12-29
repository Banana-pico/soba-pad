//! アウトラインパネル(右側・幅 260)。見出し・関数の一覧と絞り込み。寸法は現行 CSS(#outline / .ol-*)に合わせる。

use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::UI::Input::Ime::*;
use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};

use crate::app::App;
use crate::field::Field;
use crate::find::Focus;
use crate::gfx::{Pal, rgb};
use crate::hover::Hover;
use crate::outline::{self, Item, Kind};
use crate::syntax::Group;

const REFRESH_TIMER: usize = 4;

#[derive(Default)]
pub struct OutlinePanel {
    pub open: bool,
    pub items: Vec<Item>,
    /// 一覧を作った時点の (文書 ID, 本文の版, 言語)
    built: Option<(u32, u64, String)>,
    timer_pending: bool,
    pub query: Field,
    /// 絞り込み後に表示する項目(items の添字)
    pub shown: Vec<usize>,
    /// 一覧の先頭に出す行(shown の添字)
    pub scroll: usize,
    /// 最後に「現在の項目」へ寄せたカーソル行(カーソルが動いたときだけ寄せる)
    last_line: usize,
}

struct R {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

impl R {
    fn has(&self, x: f32, y: f32) -> bool {
        x >= self.x0 && x < self.x1 && y >= self.y0 && y < self.y1
    }
    fn d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.x0,
            top: self.y0,
            right: self.x1,
            bottom: self.y1,
        }
    }
}

impl App {
    pub fn panel_w(&self) -> f32 {
        if self.outline.open {
            260.0 * self.g.scale
        } else {
            0.0
        }
    }

    /// エディタ領域の右端(アウトライン・右ドック差分・左右分割を開いていればその左)
    pub fn ed_right(&self) -> f32 {
        self.client_width() - self.panel_w() - self.compare_w() - self.split_right_w()
    }

    fn panel_rect(&self) -> R {
        R {
            x0: self.client_width() - self.panel_w(),
            y0: self.g.top_px,
            x1: self.client_width(),
            y1: self.client_height() - self.g.bot_px - self.bottom_panel_h(),
        }
    }

    fn field_rect(&self) -> R {
        let (p, sc) = (self.panel_rect(), self.g.scale);
        R {
            x0: p.x0 + 8.0 * sc,
            y0: p.y0 + 30.0 * sc,
            x1: p.x1 - 8.0 * sc,
            y1: p.y0 + 56.0 * sc,
        }
    }

    fn close_rect(&self) -> R {
        let (p, sc) = (self.panel_rect(), self.g.scale);
        R {
            x0: p.x1 - 26.0 * sc,
            y0: p.y0 + 4.0 * sc,
            x1: p.x1 - 8.0 * sc,
            y1: p.y0 + 26.0 * sc,
        }
    }

    fn row_h(&self) -> f32 {
        22.0 * self.g.scale
    }

    fn list_top(&self) -> f32 {
        self.panel_rect().y0 + 62.0 * self.g.scale
    }

    fn rows_visible(&self) -> usize {
        (((self.panel_rect().y1 - self.list_top()) / self.row_h()) as usize).max(1)
    }

    // ---- 開閉 ----
    pub fn toggle_outline(&mut self) {
        self.outline.open = !self.outline.open;
        if !self.outline.open && self.find.focus == Focus::Outline {
            self.find.focus = Focus::Editor;
        }
        self.outline.built = None;
        self.reveal();
    }

    /// Ctrl+Shift+O: 見出し・関数へ移動(パネルを開いて、絞り込み欄に入る)
    pub fn outline_jump_open(&mut self) {
        if !self.outline.open {
            self.outline.open = true;
            self.outline.built = None;
        }
        self.find.focus = Focus::Outline;
        self.outline.query.select_all();
        self.reveal();
    }

    pub fn outline_jump(&mut self, line: usize) {
        if self.md_active() {
            self.doc().md_goto.set(Some(line.saturating_sub(1)));
            self.find.focus = Focus::Editor;
            self.invalidate();
            return;
        }
        let pos = self.doc().lc_to_pos(line.saturating_sub(1), 0);
        self.doc_mut().move_to(pos, false);
        self.find.focus = Focus::Editor;
        self.reveal();
        // 見やすいよう、移動先を画面の上から 1/3 あたりに置く
        let page = self.page_lines() as isize;
        let (l, i) = self.step_rows(line.saturating_sub(1), 0, -(page / 3));
        let d = self.doc_mut();
        d.top = l;
        d.top_sub = i;
        self.invalidate();
    }

    // ---- 一覧の更新 ----
    fn recompute_outline(&mut self) {
        let d = self.doc();
        let lines = d.rope.lines().map(|l| {
            let mut s = l.to_string();
            while s.ends_with('\n') || s.ends_with('\r') {
                s.pop();
            }
            s
        });
        let items = outline::extract(d.lang_name(), lines, outline::MAX_SCAN_LINES);
        self.outline.built = Some((d.id, d.rev, d.lang_name().to_string()));
        self.outline.items = items;
    }

    /// 描画の前に呼ぶ。本文が変わっていれば(編集が止まるのを待って)作り直し、絞り込み・現在項目・スクロールを整える。
    pub fn update_outline(&mut self) {
        if !self.outline.open {
            return;
        }
        let d = self.doc();
        let key = (d.id, d.rev, d.lang_name().to_string());
        match self.outline.built.as_ref() {
            None => self.recompute_outline(),
            Some((id, _, lang)) if *id != key.0 || *lang != key.2 => self.recompute_outline(), // 別の文書・言語へ切り替えた
            Some(b) if *b != key && !self.outline.timer_pending => {
                // 同じ文書の編集: 入力のたびに全文を走査しないよう、少し待ってから
                self.outline.timer_pending = true;
                unsafe {
                    SetTimer(Some(self.hwnd), REFRESH_TIMER, 300, None);
                }
            }
            _ => {}
        }
        let q = self.outline.query.text.to_lowercase();
        self.outline.shown = (0..self.outline.items.len())
            .filter(|&i| q.is_empty() || self.outline.items[i].title.to_lowercase().contains(&q))
            .collect();
        let rows = self.rows_visible();
        let max_scroll = self.outline.shown.len().saturating_sub(rows);
        self.outline.scroll = self.outline.scroll.min(max_scroll);
        // カーソルが動いたら、現在の項目が見えるところまで一覧を送る
        let line = self.doc().pos_to_lc(self.doc().caret).0 + 1;
        if line != self.outline.last_line {
            self.outline.last_line = line;
            if let Some(cur) = self.current_row(line) {
                if cur < self.outline.scroll {
                    self.outline.scroll = cur;
                } else if cur >= self.outline.scroll + rows {
                    self.outline.scroll = cur + 1 - rows;
                }
            }
        }
    }

    pub fn outline_tick(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), REFRESH_TIMER);
        }
        self.outline.timer_pending = false;
        if self.outline.open {
            self.recompute_outline();
            self.invalidate();
        }
    }

    /// カーソル行が属する項目の、表示中の一覧での位置(絞り込み中は、表示されている項目だけが対象)
    fn current_row(&self, line: usize) -> Option<usize> {
        let lines: Vec<usize> = self
            .outline
            .shown
            .iter()
            .map(|&i| self.outline.items[i].line)
            .collect();
        outline::current_index(&lines, line)
    }

    // ---- ホバー・クリック・ホイール ----
    pub fn outline_hover(&self, x: f32, y: f32) -> Option<Hover> {
        if !self.outline.open || !self.panel_rect().has(x, y) {
            return None;
        }
        if self.close_rect().has(x, y) {
            return Some(Hover::OutlineClose);
        }
        if self.field_rect().has(x, y) {
            return Some(Hover::OutlineField);
        }
        if y >= self.list_top() {
            let row = self.outline.scroll + ((y - self.list_top()) / self.row_h()) as usize;
            if row < self.outline.shown.len() {
                return Some(Hover::Outline(row));
            }
        }
        Some(Hover::None)
    }

    /// 行のツールチップ(「種類 — 行 N」)
    pub fn outline_tip(&self, row: usize) -> Option<String> {
        let it = self.outline.items.get(*self.outline.shown.get(row)?)?;
        Some(format!("{} \u{2014} 行 {}", it.kind.label(), it.line))
    }

    pub fn outline_click(&mut self, x: f32, y: f32) -> bool {
        let Some(h) = self.outline_hover(x, y) else {
            return false;
        };
        match h {
            Hover::OutlineClose => self.toggle_outline(),
            Hover::OutlineField => {
                let f = self.field_rect();
                let pos = self.field_hit(
                    &self.outline.query.text.clone(),
                    x - f.x0 - 6.0 * self.g.scale,
                );
                self.find.focus = Focus::Outline;
                self.outline.query.move_to(pos, false);
                self.invalidate();
            }
            Hover::Outline(row) => {
                if let Some(line) = self
                    .outline
                    .shown
                    .get(row)
                    .map(|&i| self.outline.items[i].line)
                {
                    self.outline_jump(line);
                }
            }
            _ => {}
        }
        true
    }

    /// パネル上のホイール。処理したら true。
    pub fn outline_wheel(&mut self, rows: isize) -> bool {
        if !self.outline.open || !self.panel_rect().has(self.mouse.0, self.mouse.1) {
            return false;
        }
        let max = self.outline.shown.len().saturating_sub(self.rows_visible());
        self.outline.scroll = (self.outline.scroll as isize + rows).clamp(0, max as isize) as usize;
        self.invalidate();
        true
    }

    /// IME の候補窓を絞り込み欄のカーソル直下へ
    pub fn place_ime_outline(&self) {
        let (f, sc) = (self.field_rect(), self.g.scale);
        let q = &self.outline.query;
        let x = f.x0 + 6.0 * sc + self.field_x(&q.text, q.caret);
        unsafe {
            let ctx = ImmGetContext(self.hwnd);
            if !ctx.is_invalid() {
                let cf = CANDIDATEFORM {
                    dwIndex: 0,
                    dwStyle: CFS_CANDIDATEPOS,
                    ptCurrentPos: POINT {
                        x: x as i32,
                        y: f.y1 as i32,
                    },
                    rcArea: RECT::default(),
                };
                let _ = ImmSetCandidateWindow(ctx, &cf);
                let _ = ImmReleaseContext(self.hwnd, ctx);
            }
        }
    }

    // ---- 描画 ----
    pub fn draw_outline(&self, rt: &ID2D1HwndRenderTarget, p: &Pal) {
        if !self.outline.open {
            return;
        }
        let sc = self.g.scale;
        let panel = self.panel_rect();
        unsafe {
            let br = |c: u32| rt.CreateSolidColorBrush(&rgb(c, 1.0), None).unwrap();
            let (b_bg, b_border, b_text, b_muted, b_surface, b_accent) = (
                br(p.bg),
                br(p.border),
                br(p.text),
                br(p.muted),
                br(p.surface),
                br(p.accent),
            );
            rt.FillRectangle(&panel.d2d(), &b_bg);
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: panel.x0,
                    top: panel.y0,
                    right: panel.x0 + 1.0,
                    bottom: panel.y1,
                },
                &b_border,
            );
            rt.PushAxisAlignedClip(&panel.d2d(), D2D1_ANTIALIAS_MODE_ALIASED);

            // 見出し行: 「アウトライン」・件数・閉じる
            let hy = panel.y0 + 15.0 * sc;
            let w = self.ui_text(rt, "アウトライン", panel.x0 + 8.0 * sc, hy, &b_text);
            let (shown, total) = (self.outline.shown.len(), self.outline.items.len());
            if total > 0 {
                let count = if shown == total {
                    shown.to_string()
                } else {
                    format!("{shown} / {total}")
                };
                self.ui_text(rt, &count, panel.x0 + 16.0 * sc + w, hy, &b_muted);
            }
            let cl = self.close_rect();
            if self.hover == Hover::OutlineClose {
                rt.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: cl.d2d(),
                        radiusX: 4.0 * sc,
                        radiusY: 4.0 * sc,
                    },
                    &b_border,
                );
            }
            self.ui_text(
                rt,
                "\u{00d7}",
                cl.x0 + 4.0 * sc,
                (cl.y0 + cl.y1) / 2.0,
                &b_muted,
            );

            // 絞り込み欄
            let f = self.field_rect();
            let focused = self.find.focus == Focus::Outline;
            let rr = D2D1_ROUNDED_RECT {
                rect: f.d2d(),
                radiusX: 4.0 * sc,
                radiusY: 4.0 * sc,
            };
            rt.FillRoundedRectangle(&rr, &b_surface);
            rt.DrawRoundedRectangle(&rr, if focused { &b_accent } else { &b_border }, 1.0, None);
            let q = &self.outline.query;
            let mut text = q.text.clone();
            if focused && !self.comp.is_empty() {
                let at = text
                    .char_indices()
                    .nth(q.caret)
                    .map(|(i, _)| i)
                    .unwrap_or(text.len());
                text.insert_str(at, &self.comp);
            }
            let yc = (f.y0 + f.y1) / 2.0;
            if text.is_empty() {
                self.ui_text(rt, "見出し・関数を絞り込み", f.x0 + 6.0 * sc, yc, &b_muted);
            } else {
                rt.PushAxisAlignedClip(
                    &D2D_RECT_F {
                        left: f.x0 + 2.0,
                        top: f.y0 + 2.0,
                        right: f.x1 - 2.0,
                        bottom: f.y1 - 2.0,
                    },
                    D2D1_ANTIALIAS_MODE_ALIASED,
                );
                let cur = if focused {
                    self.comp.chars().take(self.comp_cur).count()
                } else {
                    0
                };
                let caret_x = self.field_x(&text, q.caret + cur);
                let shift = (caret_x - (f.x1 - f.x0 - 16.0 * sc)).max(0.0);
                let tx = f.x0 + 6.0 * sc - shift;
                if q.sel().0 != q.sel().1 {
                    let (a, b) = (
                        self.field_x(&text, q.sel().0),
                        self.field_x(&text, q.sel().1),
                    );
                    let b_sel = rt.CreateSolidColorBrush(&rgb(p.sel, 0.5), None).unwrap();
                    rt.FillRectangle(
                        &D2D_RECT_F {
                            left: tx + a,
                            top: f.y0 + 3.0 * sc,
                            right: tx + b,
                            bottom: f.y1 - 3.0 * sc,
                        },
                        &b_sel,
                    );
                }
                self.ui_text(rt, &text, tx, yc, &b_text);
                if focused && !self.comp.is_empty() {
                    let (xa, xb) = (
                        self.field_x(&text, q.caret),
                        self.field_x(&text, q.caret + self.comp.chars().count()),
                    );
                    rt.FillRectangle(
                        &D2D_RECT_F {
                            left: tx + xa,
                            top: f.y1 - 5.0 * sc,
                            right: tx + xb,
                            bottom: f.y1 - 4.0 * sc,
                        },
                        &b_text,
                    );
                }
                rt.PopAxisAlignedClip();
            }
            if focused {
                let cur = self.comp.chars().take(self.comp_cur).count();
                let mut t2 = q.text.clone();
                if !self.comp.is_empty() {
                    let at = t2
                        .char_indices()
                        .nth(q.caret)
                        .map(|(i, _)| i)
                        .unwrap_or(t2.len());
                    t2.insert_str(at, &self.comp);
                }
                let caret_x = self.field_x(&t2, q.caret + cur);
                let shift = (caret_x - (f.x1 - f.x0 - 16.0 * sc)).max(0.0);
                let x = f.x0 + 6.0 * sc - shift + caret_x;
                rt.FillRectangle(
                    &D2D_RECT_F {
                        left: x,
                        top: f.y0 + 4.0 * sc,
                        right: x + 1.5 * sc,
                        bottom: f.y1 - 4.0 * sc,
                    },
                    &b_text,
                );
            }

            // 一覧
            let (top, rh) = (self.list_top(), self.row_h());
            if self.outline.shown.is_empty() {
                let note = if total > 0 {
                    "一致する項目がありません"
                } else {
                    "見出し・関数が見つかりません"
                };
                self.ui_text(rt, note, panel.x0 + 8.0 * sc, top + rh / 2.0, &b_muted);
            }
            let line = self.doc().pos_to_lc(self.doc().caret).0 + 1;
            let cur_row = self.current_row(line);
            let b_cur = rt
                .CreateSolidColorBrush(&rgb(p.accent, 0.18), None)
                .unwrap();
            for i in 0..self.rows_visible() {
                let row = self.outline.scroll + i;
                let Some(&idx) = self.outline.shown.get(row) else {
                    break;
                };
                let it = &self.outline.items[idx];
                let y = top + i as f32 * rh;
                let band = D2D_RECT_F {
                    left: panel.x0 + 1.0,
                    top: y,
                    right: panel.x1,
                    bottom: y + rh,
                };
                if cur_row == Some(row) {
                    rt.FillRectangle(&band, &b_cur);
                    rt.FillRectangle(
                        &D2D_RECT_F {
                            left: panel.x0 + 1.0,
                            top: y,
                            right: panel.x0 + 1.0 + 3.0 * sc,
                            bottom: y + rh,
                        },
                        &b_accent,
                    );
                } else if self.hover == Hover::Outline(row) {
                    rt.FillRectangle(&band, &b_border);
                }
                let yc = y + rh / 2.0;
                let mark_color = match it.kind {
                    Kind::Function => p.syn[Group::Function.index()],
                    Kind::Class => p.syn[Group::Type.index()],
                    Kind::Type => p.syn[Group::Keyword.index()],
                    Kind::Heading => p.muted,
                };
                let mx = panel.x0 + 8.0 * sc + it.level as f32 * 12.0 * sc;
                let mw = self.ui_width(it.kind.mark());
                self.ui_text(
                    rt,
                    it.kind.mark(),
                    mx + (16.0 * sc - mw) / 2.0,
                    yc,
                    &br(mark_color),
                );
                let num = it.line.to_string();
                let nw = self.ui_width(&num);
                let nx = panel.x1 - 8.0 * sc - nw;
                self.ui_text(rt, &num, nx, yc, &b_muted);
                rt.PushAxisAlignedClip(
                    &D2D_RECT_F {
                        left: mx + 22.0 * sc,
                        top: y,
                        right: nx - 6.0 * sc,
                        bottom: y + rh,
                    },
                    D2D1_ANTIALIAS_MODE_ALIASED,
                );
                self.ui_text(rt, &it.title, mx + 22.0 * sc, yc, &b_text);
                rt.PopAxisAlignedClip();
            }
            rt.PopAxisAlignedClip();
        }
    }
}

impl App {
    /// アウトラインの一覧のスクロールバー用の情報
    pub(crate) fn outline_bar(&self) -> Option<crate::vscroll::Bar> {
        if !self.outline.open {
            return None;
        }
        let (r, rows) = (self.panel_rect(), self.rows_visible());
        let total = self.outline.shown.len();
        (total > rows).then_some(crate::vscroll::Bar {
            right: r.x1,
            top: self.list_top(),
            bottom: r.y1,
            total: total as f32,
            view: rows as f32,
            off: self.outline.scroll as f32,
        })
    }

    pub(crate) fn outline_bar_set(&mut self, off: f32) {
        let max = self.outline.shown.len().saturating_sub(self.rows_visible());
        self.outline.scroll = (off.round().max(0.0) as usize).min(max);
        self.invalidate();
    }
}
