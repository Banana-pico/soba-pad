//! 描画とレイアウト。位置は DirectWrite の実測(TextLayout のヒットテスト)で求める。

use sobapad_core::file::LineEnding;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;

use crate::app::{App, StatusHit};
use crate::gfx::rgb;
use crate::hover::Hover;
use crate::statusbar::Entry;
use crate::syntax::{GROUPS, Group};
use windows::core::Interface;

pub struct TabBox {
    pub x0: f32,
    pub x1: f32,
    /// × ボタンの左端
    pub close0: f32,
}

impl App {
    // ---- 本文の測定 ----
    /// 行番号欄の幅(桁数に応じて広げる)と本文の左端
    pub fn gutter(&self) -> (f32, f32) {
        let digits = self.doc().line_count().to_string().len().max(1) as f32;
        let gut = self.ed_left() + digits * self.g.cw + 26.0 * self.g.scale;
        (gut, gut + 6.0 * self.g.scale)
    }

    pub(crate) fn layout(&self, s: &str) -> IDWriteTextLayout {
        // 制御文字は DirectWrite が幅ゼロで扱うので、表示用にだけ空白へ置き換える(札の幅は最小幅で確保する)(1 文字のまま)
        let shown: String = s
            .chars()
            .map(|c| {
                if c != '\t' && (c < ' ' || c == '\u{7f}') {
                    ' '
                } else {
                    c
                }
            })
            .collect();
        let u: Vec<u16> = shown.encode_utf16().collect();
        let layout = unsafe {
            let l = self
                .g
                .dw
                .as_ref()
                .unwrap()
                .CreateTextLayout(&u, self.g.fmt.as_ref().unwrap(), 100000.0, self.g.lh)
                .unwrap();
            let tab_px = self.g.cw * self.doc().tab_size.clamp(1, 16) as f32;
            if tab_px > 0.0 {
                let _ = l.SetIncrementalTabStop(tab_px);
            }
            l
        };
        if !self.settings.ligatures {
            self.no_ligatures(&layout, u.len() as u32);
        }
        // 制御文字・全角空白などは、札の幅を最小幅として確保する(文字数は変えないので位置計算はそのまま)
        let mut at = 0u32;
        for c in s.chars() {
            let n = c.len_utf16() as u32;
            if let Some(lab) = crate::marks::label(c)
                && let Ok(l1) = layout.cast::<IDWriteTextLayout1>()
            {
                unsafe {
                    let _ = l1.SetCharacterSpacing(
                        0.0,
                        0.0,
                        self.badge_width(lab),
                        DWRITE_TEXT_RANGE {
                            startPosition: at,
                            length: n,
                        },
                    );
                }
            }
            at += n;
        }
        layout
    }

    pub(crate) fn ui_layout(&self, s: &str) -> IDWriteTextLayout {
        let u: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            self.g
                .dw
                .as_ref()
                .unwrap()
                .CreateTextLayout(&u, self.g.ui_fmt.as_ref().unwrap(), 10000.0, 100.0)
                .unwrap()
        }
    }

    /// 10px の小さい文字(コマンドパレットの種類の札)
    pub(crate) fn small_layout(&self, s: &str) -> IDWriteTextLayout {
        let u: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            self.g
                .dw
                .as_ref()
                .unwrap()
                .CreateTextLayout(&u, self.g.small_fmt.as_ref().unwrap(), 10000.0, 100.0)
                .unwrap()
        }
    }

    pub(crate) fn small_width(&self, s: &str) -> f32 {
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe {
            let _ = self.small_layout(s).GetMetrics(&mut m);
        }
        m.width
    }

    pub(crate) fn small_text(
        &self,
        rt: &ID2D1HwndRenderTarget,
        s: &str,
        x: f32,
        yc: f32,
        b: &ID2D1SolidColorBrush,
    ) {
        let l = self.small_layout(s);
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe {
            let _ = l.GetMetrics(&mut m);
            rt.DrawTextLayout(
                windows_numerics::Vector2 {
                    X: x,
                    Y: yc - m.height / 2.0,
                },
                &l,
                b,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }
    }

    pub(crate) fn ui_width(&self, s: &str) -> f32 {
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe {
            let _ = self.ui_layout(s).GetMetrics(&mut m);
        }
        m.width
    }

    /// UI 文字を縦中央 yc に描き、幅を返す
    pub(crate) fn ui_text(
        &self,
        rt: &ID2D1HwndRenderTarget,
        s: &str,
        x: f32,
        yc: f32,
        b: &ID2D1SolidColorBrush,
    ) -> f32 {
        let l = self.ui_layout(s);
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe {
            let _ = l.GetMetrics(&mut m);
            rt.DrawTextLayout(
                windows_numerics::Vector2 {
                    X: x,
                    Y: yc - m.height / 2.0,
                },
                &l,
                b,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }
        m.width
    }

    // ---- タブ ----
    pub fn tab_title(&self, i: usize) -> String {
        let d = &self.docs[i];
        if d.dirty {
            format!("\u{25cf} {}", d.title())
        } else {
            d.title()
        }
    }

    /// 画面に出ている範囲の構文ハイライト(文字位置・優先度の低い順)。
    /// 表示行ごとに、実際に描く範囲だけを調べる(極端に長い 1 行でも、毎回全体を調べない)
    pub fn visible_highlights(&mut self) -> Vec<(usize, usize, Group)> {
        let rows = self.visible_rows();
        let mut out = Vec::new();
        for r in &rows {
            let ls = self.doc().rope.line_to_char(r.line);
            out.extend(
                self.doc_mut()
                    .syntax_highlights(ls + r.range.0, ls + r.range.1),
            );
        }
        out
    }

    /// 表示行 `range` に掛かるハイライトを、行内の UTF-16 位置 (開始, 長さ, グループ) にする
    fn row_spans(
        &self,
        hl: &[(usize, usize, Group)],
        line_start: usize,
        range: (usize, usize),
        text: &str,
    ) -> Vec<(u32, u32, Group)> {
        if hl.is_empty() {
            return Vec::new();
        }
        let (a, b) = (line_start + range.0, line_start + range.1);
        let mut prefix = Vec::with_capacity(text.chars().count() + 1);
        let mut acc = 0u32;
        prefix.push(0);
        for c in text.chars() {
            acc += c.len_utf16() as u32;
            prefix.push(acc);
        }
        let last = prefix.len() - 1;
        hl.iter()
            .filter(|(s, e, _)| *e > a && *s < b)
            .map(|(s, e, g)| {
                let (s, e) = ((*s).max(a) - a, (*e).min(b) - a);
                let (s, e) = (s.min(last), e.min(last));
                (prefix[s], prefix[e] - prefix[s], *g)
            })
            .filter(|(_, len, _)| *len > 0)
            .collect()
    }

    /// 各タブの幅(タブ同士の間隔 2px は含まない)
    fn tab_widths(&self) -> Vec<f32> {
        let sc = self.g.scale;
        // × ボタンの幅 = 「×」の幅 + 左右の余白 4px
        let close_w = self.ui_width("\u{00d7}") + 8.0 * sc;
        (0..self.docs.len())
            .map(|i| 10.0 * sc + self.ui_width(&self.tab_title(i)) + 6.0 * sc + close_w + 10.0 * sc)
            .collect()
    }

    pub fn tab_layout(&self) -> Vec<TabBox> {
        let sc = self.g.scale;
        let mut x = self.tab_left() - self.tab_scroll;
        let close_w = self.ui_width("\u{00d7}") + 8.0 * sc;
        self.tab_widths()
            .into_iter()
            .map(|w| {
                let b = TabBox {
                    x0: x,
                    x1: x + w,
                    close0: x + w - 10.0 * sc - close_w,
                };
                x += w + 2.0 * sc;
                b
            })
            .collect()
    }

    /// タブが並べられる幅に収まらないか(収まらなければ一覧ボタンを出し、横スクロールにする)
    pub fn tabs_overflow(&self) -> bool {
        let sc = self.g.scale;
        let total: f32 = self.tab_widths().iter().map(|w| w + 2.0 * sc).sum::<f32>() - 2.0 * sc;
        let room = self.client_width() - 8.0 * sc - 28.0 * sc - 4.0 * sc - self.tab_left();
        total > room
    }

    /// 新規タブの「+」ボタンの横範囲。最後のタブのすぐ右に置き、タブがあふれたら右端(一覧ボタンの左)に固定する
    pub fn plus_rect(&self) -> (f32, f32) {
        let sc = self.g.scale;
        let w = 28.0 * sc;
        let after = self.tab_layout().last().map_or(self.tab_left(), |b| b.x1) + 4.0 * sc;
        let x0 = after.min(self.client_width() - 8.0 * sc - w - self.tab_list_w());
        (x0, x0 + w)
    }

    /// タブ一覧ボタン(⌄)の幅。タブがあふれていなければ 0
    fn tab_list_w(&self) -> f32 {
        if self.tabs_overflow() {
            28.0 * self.g.scale
        } else {
            0.0
        }
    }

    /// タブ一覧ボタンの横範囲(右端)。タブがあふれていなければ None
    pub fn tab_list_rect(&self) -> Option<(f32, f32)> {
        let w = self.tab_list_w();
        if w == 0.0 {
            return None;
        }
        let x1 = self.client_width() - 8.0 * self.g.scale;
        Some((x1 - w, x1))
    }

    /// 開いているタブの一覧をメニューで出し、選んだタブへ切り替える(タブがあふれて見えないときの入口)
    pub fn tab_list_menu(&mut self) {
        let Some((x0, _)) = self.tab_list_rect() else {
            return;
        };
        let items = (0..self.docs.len())
            .map(|i| crate::menu::Item::Cmd {
                label: self.tab_title(i).replace('&', "&&"),
                cmd: crate::menu::Cmd::TabGo(i.min(u16::MAX as usize) as u16),
                checked: i == self.active,
                enabled: true,
            })
            .collect();
        if let Some(c) = self.popup(x0, self.g.top_px, items, false) {
            self.exec(c);
        }
    }

    /// ☰ の右に並べる保存アイコン(上書き保存・名前を付けて保存)の領域の幅。アイコンフォントが無ければ 0
    fn save_icons_w(&self) -> f32 {
        if self.g.glyph_fmt.is_some() {
            2.0 * 28.0 * self.g.scale
        } else {
            0.0
        }
    }

    /// タブを並べ始める左端(☰ と保存アイコンの右)
    pub fn tab_left(&self) -> f32 {
        50.0 * self.g.scale + self.save_icons_w()
    }

    /// 保存アイコンの横範囲 [(上書き保存), (名前を付けて保存)]。アイコンフォントが無ければ空
    pub fn save_icon_rects(&self) -> Vec<(f32, f32)> {
        if self.g.glyph_fmt.is_none() {
            return vec![];
        }
        let sc = self.g.scale;
        let w = 28.0 * sc;
        let left = 46.0 * sc;
        vec![(left, left + w), (left + w, left + 2.0 * w)]
    }

    /// タブを並べられる右端(「+」ボタンの手前)
    pub fn tab_area_right(&self) -> f32 {
        let sc = self.g.scale;
        self.client_width() - 8.0 * sc - 28.0 * sc - 4.0 * sc - self.tab_list_w()
    }

    /// 横スクロールの範囲(0 〜 はみ出し分)
    fn tab_scroll_max(&self) -> f32 {
        let end = self
            .tab_layout()
            .last()
            .map(|b| b.x1 + self.tab_scroll)
            .unwrap_or(0.0);
        (end - self.tab_area_right()).max(0.0)
    }

    /// タブ列をホイールでスクロールする(マウスがタブ列の上のとき)。処理したら true。
    pub fn tab_wheel(&mut self, rows: isize) -> bool {
        if self.mouse.1 >= self.g.top_px || self.mouse.0 < self.tab_left() {
            return false;
        }
        self.tab_scroll =
            (self.tab_scroll + rows as f32 * 40.0 * self.g.scale).clamp(0.0, self.tab_scroll_max());
        self.invalidate();
        true
    }

    /// 現在のタブが見えるようにスクロールする
    pub fn tab_into_view(&mut self) {
        if self.g.dw.is_none() {
            return;
        }
        if let Some(b) = self.tab_layout().get(self.active) {
            let (l, r) = (b.x0, b.x1);
            if l < self.tab_left() {
                self.tab_scroll -= self.tab_left() - l;
            } else if r > self.tab_area_right() {
                self.tab_scroll += r - self.tab_area_right();
            }
        }
        self.tab_scroll = self.tab_scroll.clamp(0.0, self.tab_scroll_max());
    }

    /// タブ列のクリック。× なら閉じ、それ以外ならそのタブへ切り替える
    pub fn tab_click(&mut self, x: f32) {
        let (p0, p1) = self.plus_rect();
        if x >= p0 && x < p1 {
            self.new_tab();
            return;
        }
        if let Some((a, b)) = self.tab_list_rect()
            && x >= a
            && x < b
        {
            self.tab_list_menu();
            return;
        }
        for (k, (a, b)) in self.save_icon_rects().into_iter().enumerate() {
            if x >= a && x < b {
                self.exec(if k == 0 {
                    crate::menu::Cmd::Save
                } else {
                    crate::menu::Cmd::SaveAs
                });
                return;
            }
        }
        let hit = self
            .tab_layout()
            .iter()
            .position(|b| {
                x >= b.x0 && x < b.x1 && x >= self.tab_left() && x < self.tab_area_right()
            })
            .map(|i| (i, x >= self.tab_layout()[i].close0));
        match hit {
            Some((i, true)) => {
                self.close_tab(i);
            }
            Some((i, false)) => self.switch(i),
            None => {}
        }
    }

    // ---- 描画 ----
    pub fn draw(&mut self) {
        self.g.ensure(self.hwnd);
        let hl = self.visible_highlights();
        self.update_outline();
        let g = self.g.clone();
        let (rt, fmt) = (g.rt.clone().unwrap(), g.fmt.clone().unwrap());
        self.sync_title_bar();
        let p = self.pal_now();
        let sc = g.scale;
        let (gut, tx) = self.gutter();
        let d = self.doc();
        unsafe {
            rt.BeginDraw();
            let br = |c: D2D1_COLOR_F| rt.CreateSolidColorBrush(&c, None).unwrap();
            let size = rt.GetSize();
            rt.Clear(Some(&rgb(p.bg, 1.0)));
            let (b_text, b_muted, b_border, b_accent, b_surface) = (
                br(rgb(p.text, 1.0)),
                br(rgb(p.muted, 1.0)),
                br(rgb(p.border, 1.0)),
                br(rgb(p.accent, 1.0)),
                br(rgb(p.surface, 1.0)),
            );
            let (b_edbg, b_fg, b_gutfg, b_sel, b_active, b_caret) = (
                br(rgb(p.ed_bg, 1.0)),
                br(rgb(p.ed_fg, 1.0)),
                br(rgb(p.gut_fg, 1.0)),
                br(rgb(p.sel, 1.0)),
                br(rgb(p.active.0, p.active.1)),
                br(rgb(p.caret, 1.0)),
            );

            let b_match = br(rgb(p.match_bg, 1.0));
            let syn_brushes: Vec<ID2D1SolidColorBrush> =
                (0..GROUPS).map(|i| br(rgb(p.syn[i], 1.0))).collect();
            // ---- タブ列(☰ ボタン + タブ)。寸法は現行 CSS: タブ高 29・上余白 6・角丸 6
            let tab_top = 6.0 * sc;
            let tab_h = 29.0 * sc;
            let b_half = br(rgb(p.surface, 0.5));
            // ☰ ボタン(幅 36・高さ 30・左余白 6・下揃え。ホバーで背景)
            let mb = D2D_RECT_F {
                left: 6.0 * sc,
                top: g.top_px - 30.0 * sc,
                right: 42.0 * sc,
                bottom: g.top_px,
            };
            if self.menu_fade > 0.0 {
                // 現行 CSS は background-color の transition 0.12s。ホバーの出入りで徐々に変える
                let b_fade = br(rgb(p.border, self.menu_fade));
                rt.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: mb,
                        radiusX: 6.0 * sc,
                        radiusY: 6.0 * sc,
                    },
                    &b_fade,
                );
            }
            {
                let u: Vec<u16> = "\u{2630}".encode_utf16().collect();
                let l =
                    g.dw.as_ref()
                        .unwrap()
                        .CreateTextLayout(&u, g.icon_fmt.as_ref().unwrap(), 100.0, 100.0)
                        .unwrap();
                let mut m = DWRITE_TEXT_METRICS::default();
                let _ = l.GetMetrics(&mut m);
                rt.DrawTextLayout(
                    windows_numerics::Vector2 {
                        X: (mb.left + mb.right) / 2.0 - m.width / 2.0,
                        Y: (mb.top + mb.bottom) / 2.0 - m.height / 2.0,
                    },
                    &l,
                    &b_text,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }
            let yc = tab_top + tab_h / 2.0;
            // タブは ☰ ボタンの右側にだけ描く(横スクロールではみ出した分を隠す)
            rt.PushAxisAlignedClip(
                &D2D_RECT_F {
                    left: self.tab_left(),
                    top: 0.0,
                    right: self.tab_area_right(),
                    bottom: g.top_px,
                },
                D2D1_ANTIALIAS_MODE_ALIASED,
            );
            for (i, b) in self.tab_layout().iter().enumerate() {
                let active = i == self.active;
                // 下端は編集領域が覆うので、角丸の下側は隠れる
                let shape = |top: f32| D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: b.x0,
                        top,
                        right: b.x1,
                        bottom: g.top_px + 8.0 * sc,
                    },
                    radiusX: 6.0 * sc,
                    radiusY: 6.0 * sc,
                };
                if active {
                    // `box-shadow: inset 0 2px 0 accent` 相当: 角丸に沿って上辺だけが 2px の三日月形になる
                    rt.FillRoundedRectangle(&shape(tab_top), &b_accent);
                    rt.FillRoundedRectangle(&shape(tab_top + 2.0 * sc), &b_surface);
                } else if matches!(self.hover, Hover::Tab(j) | Hover::TabClose(j) if j == i) {
                    rt.FillRoundedRectangle(&shape(tab_top), &b_half);
                }
                // 文字色(× も含む)はタブの色を引き継ぐ
                let fg = if active { &b_text } else { &b_muted };
                self.ui_text(&rt, &self.tab_title(i), b.x0 + 10.0 * sc, yc, fg);
                if self.hover == Hover::TabClose(i) {
                    let cb = D2D_RECT_F {
                        left: b.close0,
                        top: yc - 9.0 * sc,
                        right: b.x1 - 10.0 * sc,
                        bottom: yc + 9.0 * sc,
                    };
                    rt.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: cb,
                            radiusX: 4.0 * sc,
                            radiusY: 4.0 * sc,
                        },
                        &b_border,
                    );
                }
                self.ui_text(&rt, "\u{00d7}", b.close0 + 4.0 * sc, yc, fg);
            }

            rt.PopAxisAlignedClip();
            // 新規タブの「+」ボタン(ブラウザのタブバーと同じ位置づけ)
            {
                let (x0, x1) = self.plus_rect();
                let yc = tab_top + tab_h / 2.0;
                let hot = self.hover == Hover::NewTab;
                if hot {
                    rt.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: x0,
                                top: yc - 12.0 * sc,
                                right: x1,
                                bottom: yc + 12.0 * sc,
                            },
                            radiusX: 6.0 * sc,
                            radiusY: 6.0 * sc,
                        },
                        &b_half,
                    );
                }
                let w = self.ui_width("+");
                self.ui_text(
                    &rt,
                    "+",
                    (x0 + x1) / 2.0 - w / 2.0,
                    yc,
                    if hot { &b_text } else { &b_muted },
                );
            }
            // タブ一覧ボタン(タブがあふれたときだけ右端に出す。E70D=下向きの山形)
            if let Some((x0, x1)) = self.tab_list_rect() {
                let yc = tab_top + tab_h / 2.0;
                let hot = self.hover == Hover::TabList;
                if hot {
                    rt.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: x0,
                                top: yc - 12.0 * sc,
                                right: x1,
                                bottom: yc + 12.0 * sc,
                            },
                            radiusX: 6.0 * sc,
                            radiusY: 6.0 * sc,
                        },
                        &b_half,
                    );
                }
                let fg = if hot { &b_text } else { &b_muted };
                if self.g.glyph_fmt.is_some() {
                    let l = self.glyph_layout("\u{e70d}");
                    let mut m = DWRITE_TEXT_METRICS::default();
                    let _ = l.GetMetrics(&mut m);
                    rt.DrawTextLayout(
                        windows_numerics::Vector2 {
                            X: (x0 + x1) / 2.0 - m.width / 2.0,
                            Y: yc - m.height / 2.0,
                        },
                        &l,
                        fg,
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                    );
                } else {
                    let w = self.ui_width("\u{25be}");
                    self.ui_text(&rt, "\u{25be}", (x0 + x1) / 2.0 - w / 2.0, yc, fg);
                }
            }
            // 保存アイコン(☰ の右。「+」と同じ控えめな見た目。E74E=保存、E792=名前を付けて保存)
            for (k, (x0, x1)) in self.save_icon_rects().into_iter().enumerate() {
                let hot = self.hover
                    == if k == 0 {
                        Hover::SaveBtn
                    } else {
                        Hover::SaveAsBtn
                    };
                let yc = tab_top + tab_h / 2.0;
                if hot {
                    rt.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: x0,
                                top: yc - 12.0 * sc,
                                right: x1,
                                bottom: yc + 12.0 * sc,
                            },
                            radiusX: 6.0 * sc,
                            radiusY: 6.0 * sc,
                        },
                        &b_half,
                    );
                }
                let l = self.glyph_layout(if k == 0 { "\u{e74e}" } else { "\u{e792}" });
                let mut m = DWRITE_TEXT_METRICS::default();
                let _ = l.GetMetrics(&mut m);
                rt.DrawTextLayout(
                    windows_numerics::Vector2 {
                        X: (x0 + x1) / 2.0 - m.width / 2.0,
                        Y: yc - m.height / 2.0,
                    },
                    &l,
                    if hot { &b_text } else { &b_muted },
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }
            self.draw_banner(&rt, &p);
            self.draw_find_bar(&rt, &p);

            // ---- エディタ領域
            let (ed_top, ed_bot) = (self.ed_top(), self.work_bottom());
            let ed_right = self.ed_right();
            let ed_left = self.ed_left();
            rt.PushAxisAlignedClip(
                &D2D_RECT_F {
                    left: ed_left,
                    top: ed_top,
                    right: ed_right,
                    bottom: ed_bot,
                },
                D2D1_ANTIALIAS_MODE_ALIASED,
            );
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: ed_left,
                    top: ed_top,
                    right: ed_right,
                    bottom: ed_bot,
                },
                &b_edbg,
            );
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: gut - 1.0,
                    top: ed_top,
                    right: gut,
                    bottom: ed_bot,
                },
                &b_border,
            );
            let (sa, sb) = d.sel();
            let (cl, _, cc) = self.locate(d.caret);
            let sels = d.sel_list();
            let md_on = self.md_active();
            let rows = if md_on {
                Vec::new()
            } else {
                self.visible_rows()
            };
            let mut fold_hits: Vec<(f32, f32, f32, f32, usize)> = Vec::new();
            // 桁ガイド(設定の桁数の位置に縦線)
            if self.settings.ruler {
                let rx = tx + (self.settings.column as f32 - d.left as f32) * g.cw;
                if rx > ed_left && rx < ed_right {
                    rt.FillRectangle(
                        &D2D_RECT_F {
                            left: rx,
                            top: ed_top,
                            right: rx + 1.0,
                            bottom: ed_bot,
                        },
                        &b_border,
                    );
                }
            }
            let bracket_pair = crate::pair::matching_bracket(&d.rope, d.caret);
            let b_guide = br(rgb(p.border, 0.45));
            let b_brk_bg = br(rgb(p.accent, 0.16));
            let b_brk_bd = br(rgb(p.accent, 0.55));
            let indent_w = d.tab_size.clamp(1, 16) as usize;
            let multiline_hits: Option<Vec<(usize, usize)>> = if self.find.open
                && crate::search::is_multiline(&self.find.query.text, self.find.regex)
            {
                self.find.re.as_ref().map(|re| {
                    let first = rows.first().map(|r| r.line).unwrap_or(0);
                    let last = rows.last().map(|r| r.line + 1).unwrap_or(0);
                    crate::search::multiline_matches_in_lines(&d.rope, re, first, last)
                })
            } else {
                None
            };
            for r in &rows {
                let y = r.y;
                if r.line == cl && sa == sb && d.extra.is_empty() {
                    rt.FillRectangle(
                        &D2D_RECT_F {
                            left: ed_left,
                            top: y,
                            right: ed_right,
                            bottom: y + g.lh,
                        },
                        &b_active,
                    );
                }
                if r.idx == 0 {
                    let num = format!("{}", r.line + 1);
                    let nu: Vec<u16> = num.encode_utf16().collect();
                    let nx = gut - 17.0 * sc - num.len() as f32 * g.cw;
                    rt.DrawText(
                        &nu,
                        &fmt,
                        &D2D_RECT_F {
                            left: nx,
                            top: y + g.ty,
                            right: gut,
                            bottom: y + g.lh,
                        },
                        if r.line == cl { &b_fg } else { &b_gutfg },
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
                // ブックマーク行の印(行番号ガターの左端)
                if r.idx == 0 && d.is_bookmarked(r.line) {
                    rt.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: self.ed_left() + 2.0 * sc,
                                top: y + 2.0 * sc,
                                right: self.ed_left() + 5.5 * sc,
                                bottom: y + g.lh - 2.0 * sc,
                            },
                            radiusX: 1.5 * sc,
                            radiusY: 1.5 * sc,
                        },
                        &br(rgb(p.accent, 0.9)),
                    );
                }
                // 折りたたみの印(行番号の右)。現行は CodeMirror の foldGutter
                if r.idx == 0 {
                    let folded = d.is_fold_header(r.line);
                    if folded || d.fold_range(r.line).is_some() {
                        let (cx, cy, s) = (gut - 9.0 * sc, y + g.lh / 2.0, 3.0 * sc);
                        let pts = if folded {
                            [
                                (cx - s * 0.6, cy - s),
                                (cx + s * 0.6, cy),
                                (cx - s * 0.6, cy + s),
                            ]
                        } else {
                            [
                                (cx - s, cy - s * 0.5),
                                (cx, cy + s * 0.5),
                                (cx + s, cy - s * 0.5),
                            ]
                        };
                        for k in 0..2 {
                            let (a, b) = (pts[k], pts[k + 1]);
                            rt.DrawLine(
                                windows_numerics::Vector2 { X: a.0, Y: a.1 },
                                windows_numerics::Vector2 { X: b.0, Y: b.1 },
                                &b_gutfg,
                                1.3 * sc,
                                None,
                            );
                        }
                        fold_hits.push((gut - 16.0 * sc, y, gut - 1.0, y + g.lh, r.line));
                    }
                }
                let row_hits = match &multiline_hits {
                    Some(hits) => {
                        crate::search::slice_matches_for_row(&d.rope, hits, r.line, r.range)
                    }
                    None => self.row_matches(r.line, r.range),
                };
                for (ma, mb) in row_hits {
                    let xa = tx + self.x_in_row(r.line, r.idx, ma, false);
                    let xb = tx + self.x_in_row(r.line, r.idx, mb, false);
                    rt.FillRectangle(
                        &D2D_RECT_F {
                            left: xa,
                            top: y,
                            right: xb,
                            bottom: y + g.lh,
                        },
                        &b_match,
                    );
                }
                let start = d.rope.line_to_char(r.line);
                let (row_a, row_b) = (start + r.range.0, start + r.range.1);
                // インデントガイド(論理行の先頭空白に tab_size ごとの薄い縦線)
                if r.idx == 0 && indent_w >= 2 {
                    let mut cols = 0usize;
                    for c in d.rope.line(r.line).chars() {
                        if c == ' ' {
                            cols += 1;
                        } else if c == '\t' {
                            cols += indent_w - (cols % indent_w);
                        } else {
                            break;
                        }
                    }
                    let mut step = indent_w;
                    while step <= cols {
                        let gx = tx + (step as f32 - d.left as f32) * g.cw;
                        if gx >= tx && gx < ed_right {
                            rt.FillRectangle(
                                &D2D_RECT_F {
                                    left: gx,
                                    top: y,
                                    right: gx + 1.0,
                                    bottom: y + g.lh,
                                },
                                &b_guide,
                            );
                        }
                        step += indent_w;
                    }
                }
                // 対応する括弧のハイライト
                if let Some((pa, pb)) = bracket_pair {
                    for pos in [pa, pb] {
                        if pos >= row_a && pos < row_b {
                            let c0 = pos - start;
                            let x0 = tx + self.x_in_row(r.line, r.idx, c0, false);
                            let x1 = tx + self.x_in_row(r.line, r.idx, c0 + 1, false);
                            let rect = D2D_RECT_F {
                                left: x0,
                                top: y + 1.0,
                                right: x1.max(x0 + g.cw),
                                bottom: y + g.lh - 1.0,
                            };
                            rt.FillRectangle(&rect, &b_brk_bg);
                            rt.DrawRectangle(&rect, &b_brk_bd, 1.0, None);
                        }
                    }
                }
                for (sel_i, _) in &sels {
                    let (sa, sb) = sel_i.range();
                    if sb > row_a && (sa < row_b || (r.last && sa <= row_b)) {
                        let c0 = sa.max(row_a) - start;
                        let c1 = sb.min(row_b) - start;
                        let x0 = tx + self.x_in_row(r.line, r.idx, c0, false);
                        let mut x1 = tx + self.x_in_row(r.line, r.idx, c1, false);
                        if r.last && sb > row_b {
                            x1 += g.cw;
                        }
                        rt.FillRectangle(
                            &D2D_RECT_F {
                                left: x0,
                                top: y,
                                right: x1,
                                bottom: y + g.lh,
                            },
                            &b_sel,
                        );
                    }
                }
                // 本文の行。構文の色は DirectWrite の描画効果(範囲ごとのブラシ)で付ける。
                // IME の未確定文字がある行は、位置がずれるので色分けを省く
                let plain = self.row_str(r.line, r.range, false);
                let shown = self.row_str(r.line, r.range, true);
                if !shown.is_empty() {
                    let layout = self.layout(&shown);
                    if shown == plain {
                        for (s0, len, group) in self.row_spans(&hl, start, r.range, &plain) {
                            let range = DWRITE_TEXT_RANGE {
                                startPosition: s0,
                                length: len,
                            };
                            if let Some(br) = syn_brushes.get(group.index()) {
                                let _ = layout.SetDrawingEffect(br, range);
                            }
                            // 現行の HighlightStyle と同じ装飾: コメントは斜体、見出しは太字、リンクは下線
                            match group {
                                Group::Comment => {
                                    let _ = layout.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, range);
                                }
                                Group::Heading | Group::Strong => {
                                    let _ = layout.SetFontWeight(DWRITE_FONT_WEIGHT_BOLD, range);
                                }
                                Group::Emph => {
                                    let _ = layout.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, range);
                                }
                                Group::Link => {
                                    let _ = layout.SetUnderline(true, range);
                                }
                                _ => {}
                            }
                        }
                    }
                    rt.DrawTextLayout(
                        windows_numerics::Vector2 { X: tx, Y: y + g.ty },
                        &layout,
                        &b_fg,
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                    );
                }
                self.draw_marks(&rt, r, y, tx, (&plain, &shown), &p);
            }
            // 折りたたまれた範囲のプレースホルダ「…」(CodeMirror の foldPlaceholder 相当)
            for r in rows.iter().filter(|r| r.last && d.is_fold_header(r.line)) {
                let mut m = DWRITE_TEXT_METRICS::default();
                let _ = self.layout("\u{2026}").GetMetrics(&mut m);
                let x0 = tx + self.x_in_row(r.line, r.idx, r.range.1, false) + 4.0 * sc;
                let (x1, y0, y1) = (
                    x0 + m.width + 6.0 * sc,
                    r.y + 2.0 * sc,
                    r.y + g.lh - 2.0 * sc,
                );
                let rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: x0,
                        top: y0,
                        right: x1,
                        bottom: y1,
                    },
                    radiusX: 3.0 * sc,
                    radiusY: 3.0 * sc,
                };
                rt.FillRoundedRectangle(&rr, &b_border);
                let u: Vec<u16> = "\u{2026}".encode_utf16().collect();
                rt.DrawText(
                    &u,
                    &fmt,
                    &D2D_RECT_F {
                        left: x0 + 3.0 * sc,
                        top: r.y + g.ty,
                        right: x1,
                        bottom: r.y + g.lh,
                    },
                    &b_muted,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
                fold_hits.push((x0, r.y, x1, r.y + g.lh, r.line));
            }
            // すべてのカーソル(複数カーソル時は複数)。IME の未確定文字は主選択だけ
            for (s, primary) in &sels {
                let (cl, ci, cc) = self.locate(s.caret);
                let Some(r) = rows.iter().find(|r| r.line == cl && r.idx == ci) else {
                    continue;
                };
                let y = r.y;
                let comp_chars = if *primary {
                    self.comp.chars().count()
                } else {
                    0
                };
                if comp_chars > 0 {
                    let (xa, xb) = (
                        tx + self.x_in_row(cl, ci, cc, true),
                        tx + self.x_in_row(cl, ci, cc + comp_chars, true),
                    );
                    rt.FillRectangle(
                        &D2D_RECT_F {
                            left: xa,
                            top: y + g.lh - 3.0 * sc,
                            right: xb,
                            bottom: y + g.lh - 2.0 * sc,
                        },
                        &b_fg,
                    );
                }
                let cur_chars = if *primary {
                    let (mut n, mut u) = (0, 0);
                    for c in self.comp.chars() {
                        if u >= self.comp_cur {
                            break;
                        }
                        u += c.len_utf16();
                        n += 1;
                    }
                    n
                } else {
                    0
                };
                let x = tx + self.x_in_row(cl, ci, cc + cur_chars, *primary);
                rt.FillRectangle(
                    &D2D_RECT_F {
                        left: x,
                        top: y,
                        right: x + 1.5 * sc,
                        bottom: y + g.lh,
                    },
                    &b_caret,
                );
            }
            if md_on {
                self.draw_md(&rt, &p);
            } else if self.csv_active() {
                self.draw_csv(&rt, &p);
            }
            self.draw_minimap(&rt, &p);
            self.draw_vbar(&rt, &p);
            rt.PopAxisAlignedClip();
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: 0.0,
                    top: g.top_px - 1.0,
                    right: size.width,
                    bottom: g.top_px,
                },
                &b_border,
            );

            self.draw_split(&rt, &p);
            self.draw_fif(&rt, &p);
            self.draw_sidebar(&rt, &p);
            self.draw_outline(&rt, &p);

            // ---- ステータスバー(右寄せ・項目間 16px)
            let sy = size.height - g.bot_px;
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: 0.0,
                    top: sy,
                    right: size.width,
                    bottom: size.height,
                },
                &br(rgb(p.bg, 1.0)),
            );
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: 0.0,
                    top: sy,
                    right: size.width,
                    bottom: sy + 1.0,
                },
                &b_border,
            );
            let eol = match d.meta.line_ending {
                LineEnding::Crlf => "CRLF",
                LineEnding::Lf => "LF",
                LineEnding::Cr => "CR",
            };
            let mixed = d.meta.mixed_line_endings;
            let eol = if mixed {
                format!("{eol} ⚠混在")
            } else {
                eol.to_string()
            };
            let eol = eol.as_str();
            let enc = if d.meta.bom {
                format!("{} (BOM)", d.meta.encoding)
            } else {
                d.meta.encoding.clone()
            };
            let wrap_label = match self.settings.wrap_mode.as_str() {
                "window" => "窓幅で折返".to_string(),
                "column" => "桁で折返".to_string(),
                _ => "折返なし".to_string(),
            };
            let wrap_label = if self.settings.ruler {
                wrap_label + " |"
            } else {
                wrap_label
            };
            // (表示, クリックで動く項目の種類)。クリック領域は描画のたびに記録する
            let (sel_a, sel_b) = d.sel();
            let count_label = if sel_b > sel_a {
                format!("選択 {} 文字", sel_b - sel_a)
            } else {
                format!("{} 文字", d.len_chars())
            };
            let lang = d.lang_name();
            let glyph_ok = g.glyph_fmt.is_some();
            let tag = |full: &str, short: &str, hit: StatusHit, hide: u8| {
                Entry::new(full, short, Some(hit), hide)
            };
            let mut settings_e = tag("設定", "設定", StatusHit::Settings, 0);
            let mut more_e = tag("\u{22ef}", "\u{22ef}", StatusHit::More, 0);
            if glyph_ok {
                // Segoe Fluent Icons: E713 = 設定(歯車)、E712 = その他
                (settings_e.full, settings_e.short, settings_e.glyph) =
                    ("\u{e713}".into(), "\u{e713}".into(), true);
                (more_e.full, more_e.short, more_e.glyph) =
                    ("\u{e712}".into(), "\u{e712}".into(), true);
            }
            let (wrap_short, count_short) = (
                match self.settings.wrap_mode.as_str() {
                    "window" => "折返".to_string(),
                    "column" => format!("{}桁", self.settings.column),
                    _ => "折返なし".to_string(),
                },
                if sel_b > sel_a {
                    format!("選択 {}", sel_b - sel_a)
                } else {
                    d.len_chars().to_string()
                },
            );
            let top_label = format!(
                "{}{}",
                if self.settings.always_on_top {
                    "📌 手前"
                } else {
                    "手前"
                },
                if self.settings.opacity < 100 {
                    format!(" {}%", self.settings.opacity)
                } else {
                    String::new()
                }
            );
            // 並び順(左→右): 文書の状態 | 文書の形式 | 表示と入力の補助 | パネル | ウィンドウ。
            // 幅が変わる項目(位置・文字数)を左端に置き、右側の項目が文字数の増減で動かないようにする
            let indent_full = if d.insert_spaces {
                format!("スペース: {}", d.tab_size)
            } else {
                format!("タブ: {}", d.tab_size)
            };
            let indent_short = if d.insert_spaces {
                format!("Sp:{}", d.tab_size)
            } else {
                format!("Tb:{}", d.tab_size)
            };
            let mut entries: Vec<Entry> = vec![
                Entry::new(
                    &format!("行 {}, 桁 {}", cl + 1, cc + 1),
                    &format!("{}:{}", cl + 1, cc + 1),
                    None,
                    0,
                ),
                tag(&count_label, &count_short, StatusHit::Count, 10),
                tag(lang, lang, StatusHit::Lang, 9),
                tag(&indent_full, &indent_short, StatusHit::Indent, 8),
                tag(&enc, &enc, StatusHit::Encoding, 0),
                tag(eol, eol, StatusHit::Eol, 0),
                tag(&wrap_label, &wrap_short, StatusHit::Wrap, 8),
                tag("¶ 表示", "¶", StatusHit::Marks, 5),
                tag("補助", "補助", StatusHit::Assist, 2),
                tag("Aa フォント", "Aa", StatusHit::Font, 4),
                tag("配色", "配色", StatusHit::Theme, 3),
                tag("ファイル", "ファイル", StatusHit::Sidebar, 6),
                tag("目次", "目次", StatusHit::Outline, 7),
                tag(&top_label, "手前", StatusHit::Top, 1),
                settings_e,
            ];
            if d.lang_name() == "Markdown" {
                // 「編集 | 閲覧」を並べ、現在の側を強調する(切り替え先だけを出すと現状と読み違える)。
                // 狭いときは現在のモード名だけ
                let (full, short) = crate::statusbar::md_mode_labels(md_on);
                entries.insert(5, tag(&full, short, StatusHit::MdView, 6));
            }
            if let Some(ts) = d.tail.as_ref() {
                let (full, short) = if ts.missing {
                    ("追従中(消失)", "追従")
                } else {
                    ("追従中(tail)", "追従")
                };
                entries.insert(5, tag(full, short, StatusHit::Tail, 0));
            }
            if self.keymacro.recording {
                entries.insert(5, tag("● マクロ記録中", "● 記録", StatusHit::MacroRec, 0));
            }
            for e in entries.iter_mut().take(6) {
                e.left = true; // 先頭 6 件(位置・文字数・言語・インデント・文字コード・改行)が「状態」グループ
            }
            let gap = 16.0 * sc;
            // 状態(左)と操作(右)の間に最低 24px の余白を残す
            let avail = size.width - 24.0 * sc - 24.0 * sc;
            let more_w = self.status_w(&more_e, true);
            let pl =
                crate::statusbar::plan(&entries, avail, gap, more_w, &|e, s| self.status_w(e, s));
            self.status_hidden = pl
                .hidden
                .iter()
                .map(|&i| {
                    let hit = entries[i].hit.unwrap();
                    // 「⋯」メニューでは強調で現状を示せないので、操作として書く
                    let label = if hit == StatusHit::MdView {
                        crate::statusbar::md_switch_label(md_on).to_string()
                    } else {
                        entries[i].full.clone()
                    };
                    (label, hit)
                })
                .collect();
            let hidden = &pl.hidden;
            let visible = |left: bool| {
                entries
                    .iter()
                    .enumerate()
                    .filter(move |(i, e)| e.left == left && !hidden.contains(i))
                    .map(|(_, e)| e)
            };
            let mut placed: Vec<(&Entry, f32)> = Vec::new();
            let mut lx = 12.0 * sc;
            for e in visible(true) {
                placed.push((e, lx));
                lx += self.status_w(e, pl.short_of(e)) + gap;
            }
            let mut right: Vec<&Entry> = Vec::new();
            if !pl.hidden.is_empty() {
                right.push(&more_e);
            }
            right.extend(visible(false));
            let mut rx = size.width - 12.0 * sc;
            for e in right.iter().rev() {
                rx -= self.status_w(e, pl.short_of(e));
                placed.push((e, rx));
                rx -= gap;
            }
            let b_red = rt.CreateSolidColorBrush(&rgb(0xc42b1c, 1.0), None).unwrap();
            let mut hits = Vec::new();
            let yc = sy + g.bot_px / 2.0 + 0.5;
            for (e, x) in placed {
                let it = e.label(pl.short_of(e));
                let w = self.status_w(e, pl.short_of(e));
                if let Some(h) = e.hit {
                    hits.push((x - 8.0 * sc, x + w + 8.0 * sc, h));
                }
                if e.hit == Some(StatusHit::MdView) {
                    use crate::statusbar::{MD_EDIT, MD_SEP, MD_VIEW};
                    if pl.short_of(e) {
                        self.ui_text(&rt, it, x, yc, &b_accent);
                        continue;
                    }
                    // 現在の側はアクセント色。もう一方は薄色で、ホバー中は本文色(押すとそちらへ切り替わる)
                    let hovered = matches!(self.hover, Hover::Status(StatusHit::MdView));
                    let other = if hovered { &b_text } else { &b_muted };
                    let (b_edit, b_view) = if md_on {
                        (other, &b_accent)
                    } else {
                        (&b_accent, other)
                    };
                    // 末尾の空白は幅に入らないので、区切りと右側は右端から位置を決める
                    let view_x = x + w - self.ui_width(MD_VIEW);
                    let sep = MD_SEP.trim();
                    let sep_x = x + self.ui_width(&format!("{MD_EDIT}{}", MD_SEP.trim_end()))
                        - self.ui_width(sep);
                    self.ui_text(&rt, MD_EDIT, x, yc, b_edit);
                    self.ui_text(&rt, sep, sep_x, yc, &b_muted);
                    self.ui_text(&rt, MD_VIEW, view_x, yc, b_view);
                    continue;
                }
                let brush = if e.hit == Some(StatusHit::Eol) && mixed {
                    &b_red
                } else if (it.starts_with('\u{b6}') && self.show_marks)
                    || (e.hit == Some(StatusHit::Top)
                        && (self.settings.always_on_top || self.settings.opacity < 100))
                {
                    &b_accent
                } else if matches!((e.hit, self.hover), (Some(h), Hover::Status(k)) if h == k && k.is_active())
                {
                    &b_text // ホバー中の項目は本文色(現行 CSS の :hover { color: var(--text) })
                } else {
                    &b_muted
                };
                if e.glyph {
                    let l = self.glyph_layout(it);
                    let mut m = DWRITE_TEXT_METRICS::default();
                    let _ = l.GetMetrics(&mut m);
                    rt.DrawTextLayout(
                        windows_numerics::Vector2 {
                            X: x,
                            Y: yc - m.height / 2.0,
                        },
                        &l,
                        brush,
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                    );
                } else {
                    self.ui_text(&rt, it, x, yc, brush);
                }
            }
            // 一時メッセージ(4 秒): 状態と操作の間の空きに出す
            if !self.msg.is_empty() && rx - lx > 60.0 * sc {
                rt.PushAxisAlignedClip(
                    &D2D_RECT_F {
                        left: lx,
                        top: sy,
                        right: rx,
                        bottom: sy + g.bot_px,
                    },
                    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                );
                self.ui_text(&rt, &self.msg, lx, yc, &b_text);
                rt.PopAxisAlignedClip();
            }
            if !self.palette.open && !self.sui.open && !self.hist.open && !self.compare.open {
                self.draw_tooltip(&rt, &p);
            }
            self.draw_assist(&rt, &p);
            self.draw_settings(&rt, &p);
            // 設定画面から開いたときも、設定画面の上に重ねて出す
            self.draw_theme_panel(&rt, &p);
            self.draw_font_panel(&rt, &p);
            self.draw_shortcuts(&rt, &p);
            self.draw_history(&rt, &p);
            self.draw_compare(&rt, &p);
            self.draw_palette(&rt, &p);
            self.draw_panel_bars(&rt, &p);
            if rt.EndDraw(None, None).is_err() {
                self.g.rt = None;
            }
            self.status_hits = hits;
            self.fold_hits = fold_hits;
        }
    }
}
