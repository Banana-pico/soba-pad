//! 本文(編集ビュー・Markdown 閲覧ビュー)の縦スクロールバー。右端に細く重ね、カーソルを近づけると太くなる。
//! つまみのドラッグと、レールのクリック(その位置へ移動)に対応する。位置は表示範囲の割合で表す。

use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::UI::Input::KeyboardAndMouse::SetCapture;

use crate::app::App;
use crate::gfx::{Pal, rgb};

#[derive(Default)]
pub struct VBar {
    /// ドラッグ中: つまみの上端からつかんだ位置までの距離(px)
    drag: Option<f32>,
    /// 横スクロールバーのドラッグ中: つまみの左端からつかんだ位置までの距離(px)
    hdrag: Option<f32>,
    /// パネルのバーのドラッグ中: (どのパネルか, つかんだ位置)
    panel_drag: Option<(Panel, f32)>,
}

/// パネルのスクロールバーの情報。単位は一覧なら行、設定画面なら px
#[derive(Clone)]
pub struct Bar {
    /// 右端の x
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
    pub total: f32,
    pub view: f32,
    pub off: f32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Panel {
    Outline,
    Sidebar,
    Fif,
    Palette,
    HistList,
    HistDiff,
    Settings,
    ThemeList,
    FontWhole,
    FontList(usize),
}

/// つまみの位置と大きさ(どちらも 0〜1 の割合)
struct Pos {
    frac: f32,
    size: f32,
}

impl App {
    /// レールの範囲 (左, 上, 右, 下)
    fn vbar_track(&self) -> (f32, f32, f32, f32) {
        let r = self.ed_right();
        (
            r - 14.0 * self.g.scale,
            self.ed_top(),
            r,
            self.work_bottom(),
        )
    }

    fn vbar_pos(&self) -> Option<Pos> {
        if self.md_active() {
            let (_, t, _, b) = (0.0, self.ed_top(), 0.0, self.work_bottom());
            let view = b - t;
            let total = self.md.borrow().total_h;
            if total <= view + 1.0 {
                return None;
            }
            let max = self.md_max_scroll().max(1.0);
            return Some(Pos {
                frac: (self.doc().md_scroll.get() / max).clamp(0.0, 1.0),
                size: (view / total).clamp(0.0, 1.0),
            });
        }
        if let Some((total, before)) = self.wrap_rows() {
            let vis = self.page_lines() as f32;
            if total <= vis {
                return None;
            }
            return Some(Pos {
                frac: (before / (total - vis)).clamp(0.0, 1.0),
                size: (vis / total).clamp(0.0, 1.0),
            });
        }
        let d = self.doc();
        let (n, vis) = (d.line_count(), self.page_lines());
        if n <= vis {
            return None;
        }
        let span = (n - vis) as f32;
        Some(Pos {
            frac: (d.top.min(n - vis) as f32 / span).clamp(0.0, 1.0),
            size: (vis as f32 / n as f32).clamp(0.0, 1.0),
        })
    }

    /// つまみの (上端, 高さ)
    fn vbar_thumb(&self, pos: &Pos) -> (f32, f32) {
        let (_, t, _, b) = self.vbar_track();
        let h = ((b - t) * pos.size).max(24.0 * self.g.scale).min(b - t);
        (t + (b - t - h) * pos.frac, h)
    }

    /// Wrapped view: (total display rows, rows before the top). Estimated from char counts
    /// (monospace assumed). Docs with many lines return None (logical lines are used) to stay cheap.
    fn wrap_rows(&self) -> Option<(f32, f32)> {
        const MAX_LINES: usize = 20_000;
        let width = self.wrap_px()?;
        let d = self.doc();
        let n = d.line_count();
        if n > MAX_LINES {
            return None;
        }
        let cols = ((width / self.g.cw.max(1.0)).floor() as usize).max(1);
        let (mut total, mut before) = (0usize, 0usize);
        for l in 0..n {
            if l == d.top {
                before = total + d.top_sub;
            }
            total += d.line_len(l).div_ceil(cols).max(1);
        }
        Some((total as f32, before as f32))
    }

    pub fn vbar_has(&self, x: f32, y: f32) -> bool {
        let (l, t, r, b) = self.vbar_track();
        x >= l && x < r && y >= t && y < b && self.vbar_pos().is_some()
    }

    fn vbar_set(&mut self, frac: f32) {
        let f = frac.clamp(0.0, 1.0);
        let old_top = self.doc().top;
        if self.md_active() {
            let max = self.md_max_scroll();
            self.doc().md_scroll.set(f * max);
            self.md_sync_peer();
        } else if let Some((total, _)) = self.wrap_rows() {
            let vis = self.page_lines() as f32;
            if total <= vis {
                return;
            }
            let w = self.wrap_px().unwrap_or(1.0);
            let cols = ((w / self.g.cw.max(1.0)).floor() as usize).max(1);
            let target = (f * (total - vis)).round() as usize;
            let (mut acc, mut line, n) = (0usize, 0usize, self.doc().line_count());
            while line + 1 < n {
                let r = self.doc().line_len(line).div_ceil(cols).max(1);
                if acc + r > target {
                    break;
                }
                acc += r;
                line += 1;
            }
            if self.doc().is_hidden(line) {
                line = self.doc().next_visible(line).unwrap_or(line);
            }
            let d = self.doc_mut();
            d.top = line;
            d.top_sub = 0;
            let delta = line as isize - old_top as isize;
            if delta != 0 {
                self.split_sync_delta(delta);
            }
        } else {
            let (n, vis) = (self.doc().line_count(), self.page_lines());
            if n <= vis {
                return;
            }
            let mut line = (f * (n - vis) as f32).round() as usize;
            // 折りたたまれて隠れている行なら、次に見える行へ
            if self.doc().is_hidden(line) {
                line = self.doc().next_visible(line).unwrap_or(line);
            }
            let d = self.doc_mut();
            d.top = line;
            d.top_sub = 0;
            let delta = line as isize - old_top as isize;
            if delta != 0 {
                self.split_sync_delta(delta);
            }
        }
        self.invalidate();
    }

    /// クリック: つまみならつかみ、レールならその位置へ移動してそのままドラッグできる。処理したら true
    pub fn vbar_click(&mut self, x: f32, y: f32) -> bool {
        if self.panel_click(x, y) {
            return true;
        }
        if self.hbar_click(x, y) {
            return true;
        }
        if !self.vbar_has(x, y) {
            return false;
        }
        let Some(pos) = self.vbar_pos() else {
            return false;
        };
        let (top, h) = self.vbar_thumb(&pos);
        let grab = if y >= top && y < top + h {
            y - top
        } else {
            h / 2.0
        };
        self.vbar.drag = Some(grab);
        unsafe {
            SetCapture(self.hwnd);
        }
        self.vbar_move(x, y);
        true
    }

    /// ドラッグ中のマウス移動
    pub fn vbar_move(&mut self, x: f32, y: f32) {
        if self.vbar.panel_drag.is_some() {
            self.panel_drag_to(y);
            return;
        }
        if let Some(grab) = self.vbar.hdrag {
            if let Some(pos) = self.hbar_pos() {
                let (_, w) = self.hbar_thumb(&pos);
                let (l, _, r, _) = self.hbar_track();
                let room = (r - l - w).max(1.0);
                self.hbar_set((x - grab - l) / room);
            }
            return;
        }
        let Some(grab) = self.vbar.drag else {
            return;
        };
        let Some(pos) = self.vbar_pos() else {
            return;
        };
        let (_, h) = self.vbar_thumb(&pos);
        let (_, t, _, b) = self.vbar_track();
        let room = (b - t - h).max(1.0);
        self.vbar_set((y - grab - t) / room);
    }

    pub fn vbar_up(&mut self) {
        let a = self.vbar.drag.take().is_some();
        let b = self.vbar.panel_drag.take().is_some();
        let c = self.vbar.hdrag.take().is_some();
        if a || b || c {
            self.invalidate();
        }
    }

    // ---- 横スクロールバー(折り返しオフ時) ----
    fn hbar_track(&self) -> (f32, f32, f32, f32) {
        let (_, tx) = self.gutter();
        let r = self.ed_right() - 14.0 * self.g.scale;
        let b = self.work_bottom();
        (tx, b - 14.0 * self.g.scale, r.max(tx + 1.0), b)
    }

    fn hbar_metrics(&self) -> Option<(usize, usize)> {
        if self.settings.wrap_mode != "off" || self.md_active() {
            return None;
        }
        let (l, _, r, _) = self.hbar_track();
        let view = ((r - l) / self.g.cw.max(1.0)).floor() as usize;
        if view == 0 {
            return None;
        }
        let d = self.doc();
        let start = d.top.min(d.line_count());
        let end = (start + self.page_lines() + 20).min(d.line_count());
        let mut max_cols = d.left + view;
        for line in start..end {
            max_cols = max_cols.max(d.line_len(line) + 4);
        }
        if max_cols <= view {
            return None;
        }
        Some((max_cols, view))
    }

    fn hbar_pos(&self) -> Option<Pos> {
        let (total, view) = self.hbar_metrics()?;
        let span = (total - view).max(1) as f32;
        Some(Pos {
            frac: (self.doc().left as f32 / span).clamp(0.0, 1.0),
            size: (view as f32 / total as f32).clamp(0.0, 1.0),
        })
    }

    fn hbar_thumb(&self, pos: &Pos) -> (f32, f32) {
        let (l, _, r, _) = self.hbar_track();
        let w = ((r - l) * pos.size).max(28.0 * self.g.scale).min(r - l);
        (l + (r - l - w) * pos.frac, w)
    }

    fn hbar_set(&mut self, frac: f32) {
        let Some((total, view)) = self.hbar_metrics() else {
            return;
        };
        let span = total.saturating_sub(view) as f32;
        self.doc_mut().left = (frac.clamp(0.0, 1.0) * span).round() as usize;
        self.invalidate();
    }

    pub fn hbar_has(&self, x: f32, y: f32) -> bool {
        if self.hbar_pos().is_none() {
            return false;
        }
        let (l, t, r, b) = self.hbar_track();
        x >= l && x < r && y >= t && y < b
    }

    fn hbar_click(&mut self, x: f32, y: f32) -> bool {
        if !self.hbar_has(x, y) {
            return false;
        }
        let Some(pos) = self.hbar_pos() else {
            return false;
        };
        let (left, w) = self.hbar_thumb(&pos);
        let grab = if x >= left && x < left + w {
            x - left
        } else {
            w / 2.0
        };
        self.vbar.hdrag = Some(grab);
        unsafe {
            SetCapture(self.hwnd);
        }
        self.vbar_move(x, y);
        true
    }

    fn draw_hbar(&self, rt: &ID2D1HwndRenderTarget, p: &Pal) {
        let Some(pos) = self.hbar_pos() else {
            return;
        };
        let sc = self.g.scale;
        let (l, t, r, b) = self.hbar_track();
        let (mx, my) = self.mouse;
        let near = mx >= l && mx < r && my >= t && my < b;
        let active = self.vbar.hdrag.is_some();
        let hot = near || active;
        let (left, w) = self.hbar_thumb(&pos);
        let h = if hot { 9.0 * sc } else { 5.0 * sc };
        let y1 = b - 2.0 * sc;
        let br = |c: u32, a: f32| unsafe { rt.CreateSolidColorBrush(&rgb(c, a), None).unwrap() };
        unsafe {
            if hot {
                rt.FillRectangle(
                    &D2D_RECT_F {
                        left: l,
                        top: y1 - h - 2.0 * sc,
                        right: r,
                        bottom: b,
                    },
                    &br(p.border, 0.3),
                );
            }
            let a = if active {
                0.9
            } else if hot {
                0.7
            } else {
                0.45
            };
            rt.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left,
                        top: y1 - h,
                        right: left + w,
                        bottom: y1,
                    },
                    radiusX: h / 2.0,
                    radiusY: h / 2.0,
                },
                &br(p.muted, a),
            );
        }
    }

    pub fn draw_vbar(&self, rt: &ID2D1HwndRenderTarget, p: &Pal) {
        self.draw_hbar(rt, p);
        let Some(pos) = self.vbar_pos() else {
            return;
        };
        let sc = self.g.scale;
        let (l, t, r, b) = self.vbar_track();
        let (mx, my) = self.mouse;
        let near = mx >= l && mx < r && my >= t && my < b;
        let active = self.vbar.drag.is_some();
        let hot = near || active;
        let (top, h) = self.vbar_thumb(&pos);
        let w = if hot { 9.0 * sc } else { 5.0 * sc };
        let x1 = r - 2.0 * sc;
        let br = |c: u32, a: f32| unsafe { rt.CreateSolidColorBrush(&rgb(c, a), None).unwrap() };
        unsafe {
            if hot {
                rt.FillRectangle(
                    &D2D_RECT_F {
                        left: x1 - w - 2.0 * sc,
                        top: t,
                        right: r,
                        bottom: b,
                    },
                    &br(p.border, 0.3),
                );
            }
            let a = if active {
                0.9
            } else if hot {
                0.7
            } else {
                0.45
            };
            rt.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: x1 - w,
                        top,
                        right: x1,
                        bottom: top + h,
                    },
                    radiusX: w / 2.0,
                    radiusY: w / 2.0,
                },
                &br(p.muted, a),
            );
        }
    }

    /// いま見えているパネルのバー。モーダルな画面(設定・保存履歴・パレット)が開いていれば、それだけ
    fn panel_bars(&self) -> Vec<(Panel, Bar)> {
        let modal = self.sui.open || self.hist.open || self.palette.open;
        let fb = self.font_bars();
        let all = [
            (Panel::Settings, self.settings_bar()),
            (Panel::HistList, self.hist_bar(false)),
            (Panel::HistDiff, self.hist_bar(true)),
            (Panel::Palette, self.palette_bar()),
            (Panel::Fif, self.fif_bar()),
            (Panel::Sidebar, self.sidebar_bar()),
            (Panel::Outline, self.outline_bar()),
            (Panel::ThemeList, self.theme_bar()),
            (Panel::FontList(0), fb[1].clone()),
            (Panel::FontList(1), fb[2].clone()),
            (Panel::FontWhole, fb[0].clone()),
        ];
        all.into_iter()
            .filter(|(p, _)| {
                !modal
                    || matches!(
                        p,
                        Panel::Settings
                            | Panel::HistList
                            | Panel::HistDiff
                            | Panel::Palette
                            | Panel::ThemeList
                            | Panel::FontWhole
                            | Panel::FontList(_)
                    )
            })
            .filter_map(|(p, b)| b.map(|b| (p, b)))
            .collect()
    }

    fn panel_set(&mut self, p: Panel, off: f32) {
        match p {
            Panel::Outline => self.outline_bar_set(off),
            Panel::Sidebar => self.sidebar_bar_set(off),
            Panel::Fif => self.fif_bar_set(off),
            Panel::Palette => self.palette_bar_set(off),
            Panel::HistList => self.hist_bar_set(false, off),
            Panel::HistDiff => self.hist_bar_set(true, off),
            Panel::Settings => self.settings_bar_set(off),
            Panel::ThemeList => self.theme_bar_set(off),
            Panel::FontWhole => self.font_bar_set(0, off),
            Panel::FontList(i) => self.font_bar_set(i + 1, off),
        }
    }

    /// つまみの (上端, 高さ)
    fn bar_thumb(&self, b: &Bar) -> (f32, f32) {
        let track = b.bottom - b.top;
        let h = (track * b.view / b.total)
            .max(24.0 * self.g.scale)
            .min(track);
        let span = (b.total - b.view).max(1.0);
        (b.top + (track - h) * (b.off / span).clamp(0.0, 1.0), h)
    }

    fn bar_x0(&self, b: &Bar) -> f32 {
        b.right - 12.0 * self.g.scale
    }

    /// 点 (x, y) の下にあるパネルのバー
    pub fn panel_bar_at(&self, x: f32, y: f32) -> Option<Panel> {
        self.panel_bars()
            .into_iter()
            .find(|(_, b)| x >= self.bar_x0(b) && x < b.right && y >= b.top && y < b.bottom)
            .map(|(p, _)| p)
    }

    fn panel_click(&mut self, x: f32, y: f32) -> bool {
        let Some((p, b)) = self
            .panel_bars()
            .into_iter()
            .find(|(_, b)| x >= self.bar_x0(b) && x < b.right && y >= b.top && y < b.bottom)
        else {
            return false;
        };
        let (top, h) = self.bar_thumb(&b);
        let grab = if y >= top && y < top + h {
            y - top
        } else {
            h / 2.0
        };
        self.vbar.panel_drag = Some((p, grab));
        unsafe {
            SetCapture(self.hwnd);
        }
        self.panel_drag_to(y);
        true
    }

    fn panel_drag_to(&mut self, y: f32) {
        let Some((p, grab)) = self.vbar.panel_drag else {
            return;
        };
        let Some((_, b)) = self.panel_bars().into_iter().find(|(q, _)| *q == p) else {
            return;
        };
        let (_, h) = self.bar_thumb(&b);
        let room = (b.bottom - b.top - h).max(1.0);
        let f = ((y - grab - b.top) / room).clamp(0.0, 1.0);
        self.panel_set(p, f * (b.total - b.view).max(0.0));
    }

    pub fn draw_panel_bars(&self, rt: &ID2D1HwndRenderTarget, p: &Pal) {
        let sc = self.g.scale;
        let (mx, my) = self.mouse;
        let br = |c: u32, a: f32| unsafe { rt.CreateSolidColorBrush(&rgb(c, a), None).unwrap() };
        for (id, b) in self.panel_bars() {
            let active = self.vbar.panel_drag.is_some_and(|(q, _)| q == id);
            let near = mx >= self.bar_x0(&b) && mx < b.right && my >= b.top && my < b.bottom;
            let hot = near || active;
            let (top, h) = self.bar_thumb(&b);
            let w = if hot { 8.0 * sc } else { 4.0 * sc };
            let x1 = b.right - 2.0 * sc;
            let a = if active {
                0.9
            } else if hot {
                0.7
            } else {
                0.4
            };
            unsafe {
                rt.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: x1 - w,
                            top,
                            right: x1,
                            bottom: top + h,
                        },
                        radiusX: w / 2.0,
                        radiusY: w / 2.0,
                    },
                    &br(p.muted, a),
                );
            }
        }
    }
}
