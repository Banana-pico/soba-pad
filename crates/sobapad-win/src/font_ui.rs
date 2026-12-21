//! フォント選択パネル(現行版 font-panel.ts と同じ仕様)。
//! 候補に触れるだけで、開いているエディタ本体の表示がその場で切り替わり、実際の見え方を確かめられる。
//! クリックで確定して保存する。メイン(英数字)と日本語(全角)の 2 つの一覧、サイズ・行間・合字を持つ。

use std::cell::RefCell;
use std::collections::HashMap;

use sobapad_core::fonts::SystemFont;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::UI::Input::Ime::*;
use windows::Win32::UI::Input::KeyboardAndMouse::SetCapture;

use crate::app::App;
use crate::field::Field;
use crate::find::Focus;
use crate::gfx::{Pal, rgb, text_format};
use crate::hover::CursorKind;

const SAMPLE: [&str; 6] = [
    "const π = 3.14; // 半角と全角",
    "abcdefghij 0123456789 {}[]()<>",
    "ａｂｃｄｅｆｇ １２３４５ あいうえお",
    "漢字かな交じり文 アイウエオ ｱｲｳｴｵ",
    "-> => != == === >= <= :: www",
    "O0 Il1| ,.;: `'\"  rn m",
];
const DEMO: &str = "Aa あ 0O 1l -> =>";
const TITLES: [(&str, &str); 2] = [
    (
        "メインフォント(英数字・記号)",
        "システムにインストールされている全フォントから選べます",
    ),
    (
        "日本語フォント(全角)",
        "メインにない文字(日本語)を表示するフォント。2:1 ✓ なら半角2桁分にぴったり収まります",
    ),
];
const LIST_ROWS: f32 = 6.0;

#[derive(Default)]
struct ListSt {
    search: Field,
    mono: bool,
    ja: bool,
    scroll: f32,
}

#[derive(Default)]
pub struct FontPanel {
    pub open: bool,
    scroll: f32,
    fonts: Vec<SystemFont>,
    lists: [ListSt; 2],
    hover: Option<Item>,
    drag: Option<usize>,
    ratios: RefCell<HashMap<(String, String), f32>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Item {
    Close,
    Search(usize),
    Mono(usize),
    Ja(usize),
    Row(usize, usize),
    Slider(usize),
    Lig,
    Reset,
}

#[derive(Clone, Copy, Default)]
struct Cell(f32, f32, f32, f32);

impl Cell {
    fn has(&self, x: f32, y: f32) -> bool {
        x >= self.0 && x < self.2 && y >= self.1 && y < self.3
    }
    fn d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.0,
            top: self.1,
            right: self.2,
            bottom: self.3,
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Sec {
    title_y: f32,
    note_y: f32,
    search: Cell,
    mono: Cell,
    ja: Cell,
    count_x: f32,
    bar_y: f32,
    list: Cell,
}

#[derive(Default)]
struct Lay {
    panel: Cell,
    x0: f32,
    inner_w: f32,
    head_y: f32,
    close: Cell,
    sample: Cell,
    status_y: f32,
    secs: [Sec; 2],
    sliders: [Cell; 2],
    lig: Cell,
    reset: Cell,
    max_scroll: f32,
}

const SLIDERS: [(&str, f32, f32, f32); 2] = [("サイズ", 9.0, 32.0, 1.0), ("行間", 1.0, 2.4, 0.05)];

impl App {
    fn ok_color(&self) -> u32 {
        if self.dark { 0x6ccb5f } else { 0x0f7b0f }
    }
    fn warn_color(&self) -> u32 {
        if self.dark { 0xff99a4 } else { 0xc42b1c }
    }

    // ---- 絞り込み ----
    fn font_shown(&self, l: usize) -> Vec<usize> {
        let st = &self.fnt.lists[l];
        let q = st.search.text.trim().to_lowercase();
        let cur = if l == 0 {
            &self.settings.font_family
        } else {
            &self.settings.fallback_family
        };
        self.fnt
            .fonts
            .iter()
            .enumerate()
            .filter(|(_, f)| {
                &f.name == cur
                    || ((!st.mono || f.monospaced)
                        && (!st.ja || f.japanese)
                        && (q.is_empty() || f.name.to_lowercase().contains(&q)))
            })
            .map(|(i, _)| i)
            .collect()
    }

    /// 全角 ÷ 半角の幅(2.00 ならぴったり揃う)。組み合わせごとに覚えておく
    fn font_ratio(&self, main: &str, fb: &str) -> f32 {
        let key = (main.to_string(), fb.to_string());
        if let Some(r) = self.fnt.ratios.borrow().get(&key) {
            return *r;
        }
        let r = (|| {
            let dw = self.g.dw.as_ref()?;
            let fmt = text_format(dw, main, fb, 72.0);
            let width = |s: &str| -> f32 {
                let u: Vec<u16> = s.encode_utf16().collect();
                let mut m = DWRITE_TEXT_METRICS::default();
                unsafe {
                    if let Ok(l) = dw.CreateTextLayout(&u, &fmt, 1000.0, 200.0) {
                        let _ = l.GetMetrics(&mut m);
                    }
                }
                m.widthIncludingTrailingWhitespace
            };
            let half = width("0");
            (half > 0.0).then(|| width("あ") / half)
        })()
        .unwrap_or(0.0);
        self.fnt.ratios.borrow_mut().insert(key, r);
        r
    }

    /// ホバー中の候補があれば、そのフォントと今のもう一方の組み合わせ(見本用)
    fn font_hover_pair(&self) -> Option<(String, String)> {
        let Some(Item::Row(i, k)) = self.fnt.hover else {
            return None;
        };
        let fi = *self.font_shown(i).get(k)?;
        let name = self.fnt.fonts[fi].name.clone();
        Some(if i == 0 {
            (name, self.settings.fallback_family.clone())
        } else {
            (self.settings.font_family.clone(), name)
        })
    }

    /// 見本・桁揃えの判定に使うメイン・日本語フォント(ホバー中の候補、なければ今の設定)
    fn font_current(&self) -> (String, String) {
        self.font_hover_pair()
            .unwrap_or_else(|| (self.g.cfg.family.clone(), self.g.cfg.fallback.clone()))
    }

    // ---- 配置 ----
    fn font_lay(&self) -> Lay {
        let sc = self.g.scale;
        let w = (440.0 * sc).min(self.client_width() - 16.0 * sc);
        let x1 = self.client_width() - 8.0 * sc;
        let (x0, y0) = (x1 - w, 8.0 * sc);
        let bottom = (self.client_height() - self.g.bot_px - 4.0 * sc).max(y0 + 200.0 * sc);
        let (ix0, ix1) = (x0 + 14.0 * sc, x1 - 14.0 * sc);
        let iw = ix1 - ix0;
        let mut y = y0 + 12.0 * sc - self.fnt.scroll;
        let mut l = Lay {
            panel: Cell(x0, y0, x1, bottom),
            x0: ix0,
            inner_w: iw,
            head_y: y + 10.0 * sc,
            close: Cell(ix1 - 22.0 * sc, y - 2.0 * sc, ix1, y + 22.0 * sc),
            ..Default::default()
        };
        y += 24.0 * sc + 8.0 * sc;
        let sh = 16.0 * sc + SAMPLE.len() as f32 * self.g.lh;
        l.sample = Cell(ix0, y, ix1, y + sh);
        y += sh + 4.0 * sc;
        l.status_y = y + 10.0 * sc;
        y += 24.0 * sc;
        for (i, s) in l.secs.iter_mut().enumerate() {
            s.title_y = y + 10.0 * sc;
            y += 24.0 * sc;
            s.note_y = y;
            y += self.wrap_height(TITLES[i].1, iw) + 4.0 * sc;
            s.bar_y = y;
            let (cb_m, cb_j) = (
                20.0 * sc + self.ui_width("等幅のみ"),
                20.0 * sc + self.ui_width("日本語対応のみ"),
            );
            let count_w = self.small_width("9999 / 9999") + 4.0 * sc;
            let search_w = (iw - cb_m - cb_j - count_w - 30.0 * sc).max(80.0 * sc);
            s.search = Cell(ix0, y, ix0 + search_w, y + 26.0 * sc);
            let mx = s.search.2 + 10.0 * sc;
            s.mono = Cell(mx, y, mx + cb_m, y + 26.0 * sc);
            let jx = s.mono.2 + 10.0 * sc;
            s.ja = Cell(jx, y, jx + cb_j, y + 26.0 * sc);
            s.count_x = s.ja.2 + 10.0 * sc;
            y += 30.0 * sc;
            s.list = Cell(ix0, y, ix1, y + LIST_ROWS * 26.0 * sc);
            y += LIST_ROWS * 26.0 * sc + 10.0 * sc;
        }
        y += 4.0 * sc;
        for slider in &mut l.sliders {
            *slider = Cell(
                ix0 + 58.0 * sc,
                y + 6.0 * sc,
                ix1 - 58.0 * sc,
                y + 22.0 * sc,
            );
            y += 28.0 * sc;
        }
        l.lig = Cell(ix0, y, ix1, y + 24.0 * sc);
        y += 28.0 * sc;
        l.reset = Cell(
            ix0,
            y,
            ix0 + self.ui_width("既定に戻す") + 24.0 * sc,
            y + 28.0 * sc,
        );
        y += 28.0 * sc + 12.0 * sc;
        let content_h = y + self.fnt.scroll - y0;
        l.max_scroll = (content_h - (bottom - y0)).max(0.0);
        l
    }

    fn font_item_at(&self, l: &Lay, x: f32, y: f32) -> Option<Item> {
        if !l.panel.has(x, y) {
            return None;
        }
        if l.close.has(x, y) {
            return Some(Item::Close);
        }
        for (i, s) in l.secs.iter().enumerate() {
            if s.search.has(x, y) {
                return Some(Item::Search(i));
            }
            if s.mono.has(x, y) {
                return Some(Item::Mono(i));
            }
            if s.ja.has(x, y) {
                return Some(Item::Ja(i));
            }
            if s.list.has(x, y) {
                let k =
                    ((y - s.list.1 + self.fnt.lists[i].scroll) / (26.0 * self.g.scale)) as usize;
                return (k < self.font_shown(i).len()).then_some(Item::Row(i, k));
            }
        }
        for (k, c) in l.sliders.iter().enumerate() {
            let hit = Cell(
                c.0 - 6.0 * self.g.scale,
                c.1 - 4.0 * self.g.scale,
                c.2 + 6.0 * self.g.scale,
                c.3 + 4.0 * self.g.scale,
            );
            if hit.has(x, y) {
                return Some(Item::Slider(k));
            }
        }
        if l.lig.has(x, y) {
            return Some(Item::Lig);
        }
        l.reset.has(x, y).then_some(Item::Reset)
    }

    // ---- 開閉 ----
    pub fn toggle_font_panel(&mut self) {
        if self.fnt.open {
            self.close_font_panel();
            return;
        }
        self.close_theme_panel();
        let mut fonts = sobapad_core::fonts::system_fonts();
        fonts.sort_by_key(|f| f.name.to_lowercase());
        fonts.dedup_by(|a, b| a.name == b.name);
        self.fnt = FontPanel {
            open: true,
            fonts,
            lists: [
                ListSt {
                    mono: true,
                    ..Default::default()
                },
                ListSt {
                    mono: true,
                    ja: true,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        // 確定済みのフォントが見える位置へ
        for l in 0..2 {
            let shown = self.font_shown(l);
            let cur = if l == 0 {
                self.settings.font_family.clone()
            } else {
                self.settings.fallback_family.clone()
            };
            if let Some(k) = shown.iter().position(|&i| self.fnt.fonts[i].name == cur) {
                let row_h = 26.0 * self.g.scale;
                self.fnt.lists[l].scroll = ((k as f32 + 1.0) * row_h - LIST_ROWS * row_h).max(0.0);
            }
        }
        self.invalidate();
    }

    pub fn close_font_panel(&mut self) {
        if !self.fnt.open {
            return;
        }
        self.fnt.open = false;
        if matches!(self.find.focus, Focus::FontMain | Focus::FontJa) {
            self.find.focus = Focus::Editor;
        }
        self.invalidate();
    }

    // ---- 確定 ----
    fn font_commit(&mut self, f: impl FnOnce(&mut sobapad_core::settings::Settings)) {
        f(&mut self.settings);
        self.settings_changed();
    }

    fn font_pick(&mut self, l: usize, k: usize) {
        let Some(&i) = self.font_shown(l).get(k) else {
            return;
        };
        let name = self.fnt.fonts[i].name.clone();
        self.font_commit(|s| {
            if l == 0 {
                s.font_family = name;
            } else {
                s.fallback_family = name;
            }
        });
    }

    fn font_set_slider(&mut self, k: usize, x: f32) {
        let l = self.font_lay();
        let c = l.sliders[k];
        let (_, min, max, step) = SLIDERS[k];
        let t = ((x - c.0) / (c.2 - c.0)).clamp(0.0, 1.0);
        let v = ((min + t * (max - min)) / step).round() * step;
        let v = v.clamp(min, max);
        if k == 0 {
            if (self.settings.font_size - v).abs() > 1e-3 {
                self.font_commit(|s| s.font_size = v);
            }
        } else if (self.settings.line_height - v).abs() > 1e-3 {
            self.font_commit(|s| s.line_height = (v * 100.0).round() / 100.0);
        }
    }

    // ---- 入力 ----
    pub fn font_has(&self, x: f32, y: f32) -> bool {
        self.fnt.open && self.font_lay().panel.has(x, y)
    }

    pub fn font_click(&mut self, x: f32, y: f32) -> bool {
        if !self.font_has(x, y) {
            return false;
        }
        let l = self.font_lay();
        let item = self.font_item_at(&l, x, y);
        if !matches!(item, Some(Item::Search(_)))
            && matches!(self.find.focus, Focus::FontMain | Focus::FontJa)
        {
            self.find.focus = Focus::Editor;
        }
        match item {
            Some(Item::Close) => self.close_font_panel(),
            Some(Item::Search(i)) => {
                self.find.focus = if i == 0 {
                    Focus::FontMain
                } else {
                    Focus::FontJa
                };
                let s = l.secs[i].search;
                let f = &self.fnt.lists[i].search;
                let pos = self.field_hit(&f.text, x - s.0 - 6.0 * self.g.scale);
                let f = &mut self.fnt.lists[i].search;
                f.move_to(pos, false);
            }
            Some(Item::Mono(i)) => {
                self.fnt.lists[i].mono = !self.fnt.lists[i].mono;
                self.fnt.lists[i].scroll = 0.0;
            }
            Some(Item::Ja(i)) => {
                self.fnt.lists[i].ja = !self.fnt.lists[i].ja;
                self.fnt.lists[i].scroll = 0.0;
            }
            Some(Item::Row(i, k)) => self.font_pick(i, k),
            Some(Item::Slider(k)) => {
                self.fnt.drag = Some(k);
                unsafe {
                    SetCapture(self.hwnd);
                }
                self.font_set_slider(k, x);
            }
            Some(Item::Lig) => {
                let on = !self.settings.ligatures;
                self.font_commit(|s| s.ligatures = on);
            }
            Some(Item::Reset) => {
                // フォントに関する項目だけを既定に戻す(テーマなど他の設定は触らない)
                let d = sobapad_core::settings::Settings::default();
                self.font_commit(|s| {
                    s.font_family = d.font_family;
                    s.fallback_family = d.fallback_family;
                    s.font_size = d.font_size;
                    s.line_height = d.line_height;
                    s.ligatures = d.ligatures;
                });
                self.close_font_panel();
            }
            None => {}
        }
        self.invalidate();
        true
    }

    /// マウス移動: スライダーのドラッグ、候補への仮適用
    pub fn font_move(&mut self, x: f32, y: f32) {
        if !self.fnt.open {
            return;
        }
        if let Some(k) = self.fnt.drag {
            self.font_set_slider(k, x);
            return;
        }
        let l = self.font_lay();
        let item = self.font_item_at(&l, x, y);
        if item == self.fnt.hover {
            return;
        }
        // 候補に触れたときは、パネル内の見本だけを切り替える(本体は、クリックで確定するまで変えない)
        self.fnt.hover = item;
        self.invalidate();
    }

    pub fn font_up(&mut self) {
        self.fnt.drag = None;
    }

    pub fn font_leave(&mut self) {
        if self.fnt.open && self.fnt.hover.is_some() {
            self.fnt.hover = None;
            self.invalidate();
        }
    }

    pub fn font_wheel(&mut self, rows: isize) -> bool {
        if !self.fnt.open {
            return false;
        }
        let (x, y) = self.mouse;
        let l = self.font_lay();
        if !l.panel.has(x, y) {
            return false;
        }
        let sc = self.g.scale;
        for i in 0..2 {
            if l.secs[i].list.has(x, y) {
                let row_h = 26.0 * sc;
                let max = (self.font_shown(i).len() as f32 * row_h - LIST_ROWS * row_h).max(0.0);
                let st = &mut self.fnt.lists[i];
                st.scroll = (st.scroll + rows as f32 * 10.0 * sc).clamp(0.0, max);
                self.invalidate();
                return true;
            }
        }
        self.fnt.scroll = (self.fnt.scroll + rows as f32 * 14.0 * sc).clamp(0.0, l.max_scroll);
        self.invalidate();
        true
    }

    pub fn font_cursor(&self, x: f32, y: f32) -> Option<CursorKind> {
        if !self.font_has(x, y) {
            return None;
        }
        let l = self.font_lay();
        Some(match self.font_item_at(&l, x, y) {
            Some(Item::Search(_)) => CursorKind::IBeam,
            Some(_) => CursorKind::Hand,
            None => CursorKind::Arrow,
        })
    }

    /// 絞り込み欄の入力(find.rs の入力経路から呼ぶ)
    pub fn font_field_mut(&mut self) -> &mut Field {
        let i = usize::from(self.find.focus == Focus::FontJa);
        &mut self.fnt.lists[i].search
    }

    pub fn place_ime_font(&self) {
        let i = usize::from(self.find.focus == Focus::FontJa);
        let l = self.font_lay();
        let (s, f) = (l.secs[i].search, &self.fnt.lists[i].search);
        let x = s.0 + 6.0 * self.g.scale + self.field_x(&f.text, f.caret);
        unsafe {
            let ctx = ImmGetContext(self.hwnd);
            if !ctx.is_invalid() {
                let cf = CANDIDATEFORM {
                    dwIndex: 0,
                    dwStyle: CFS_CANDIDATEPOS,
                    ptCurrentPos: windows::Win32::Foundation::POINT {
                        x: x as i32,
                        y: s.3 as i32,
                    },
                    rcArea: Default::default(),
                };
                let _ = ImmSetCandidateWindow(ctx, &cf);
                let _ = ImmReleaseContext(self.hwnd, ctx);
            }
        }
    }

    // ---- 描画 ----
    pub fn draw_font_panel(&self, rt: &ID2D1HwndRenderTarget, p: &Pal) {
        if !self.fnt.open {
            return;
        }
        let (l, sc) = (self.font_lay(), self.g.scale);
        let br = |c: u32, a: f32| unsafe { rt.CreateSolidColorBrush(&rgb(c, a), None).unwrap() };
        let (b_text, b_muted, b_border, b_accent, b_surface, b_bg) = (
            br(p.text, 1.0),
            br(p.muted, 1.0),
            br(p.border, 1.0),
            br(p.accent, 1.0),
            br(p.surface, 1.0),
            br(p.bg, 1.0),
        );
        let rr = |c: Cell, r: f32| D2D1_ROUNDED_RECT {
            rect: c.d2d(),
            radiusX: r * sc,
            radiusY: r * sc,
        };
        let hov = self.fnt.hover;
        unsafe {
            rt.FillRoundedRectangle(
                &rr(
                    Cell(
                        l.panel.0 + 2.0 * sc,
                        l.panel.1 + 4.0 * sc,
                        l.panel.2 + 2.0 * sc,
                        l.panel.3 + 4.0 * sc,
                    ),
                    8.0,
                ),
                &br(0x000000, 0.22),
            );
            rt.FillRoundedRectangle(&rr(l.panel, 8.0), &b_surface);
            rt.DrawRoundedRectangle(&rr(l.panel, 8.0), &b_border, 1.0, None);
            rt.PushAxisAlignedClip(&l.panel.d2d(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

            // 見出し
            let tw = self.ui_text(rt, "フォント", l.x0, l.head_y, &b_text);
            self.small_text(
                rt,
                "候補に触れると見本に表示 / クリックで適用",
                l.x0 + tw + 10.0 * sc,
                l.head_y,
                &b_muted,
            );
            self.ui_text(
                rt,
                "\u{00d7}",
                (l.close.0 + l.close.2) / 2.0 - 4.0 * sc,
                (l.close.1 + l.close.3) / 2.0,
                &b_muted,
            );

            // 見本(半角 1 桁ごとの目盛り: 全角が 2 目盛りに収まれば桁が揃っている)
            let s = l.sample;
            rt.FillRoundedRectangle(&rr(s, 6.0), &b_bg);
            rt.PushAxisAlignedClip(&s.d2d(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            // ホバー中の候補は、その書式で見本を描く(本体の書式は変えない)
            let preview = self.font_hover_pair().and_then(|(m, f)| {
                let dw = self.g.dw.as_ref()?;
                Some((dw, text_format(dw, &m, &f, self.settings.font_size * sc)))
            });
            let measure = |text: &str| -> IDWriteTextLayout {
                let u: Vec<u16> = text.encode_utf16().collect();
                let (dw, fmt) = preview.as_ref().unwrap();
                dw.CreateTextLayout(&u, fmt, 4000.0, self.g.lh).unwrap()
            };
            let cw = match &preview {
                Some(_) => {
                    let mut m = DWRITE_TEXT_METRICS::default();
                    let _ = measure("0").GetMetrics(&mut m);
                    m.widthIncludingTrailingWhitespace.max(1.0)
                }
                None => self.g.cw,
            };
            let grid = br(p.muted, 0.35);
            let mut gx = s.0 + 10.0 * sc;
            while gx < s.2 {
                rt.FillRectangle(&Cell(gx, s.1, gx + 1.0, s.3).d2d(), &grid);
                gx += cw;
            }
            let b_fg = br(p.ed_fg, 1.0);
            for (i, line) in SAMPLE.iter().enumerate() {
                let layout = if preview.is_some() {
                    measure(line)
                } else {
                    self.layout(line)
                };
                rt.DrawTextLayout(
                    windows_numerics::Vector2 {
                        X: s.0 + 10.0 * sc,
                        Y: s.1 + 8.0 * sc + i as f32 * self.g.lh + self.g.ty,
                    },
                    &layout,
                    &b_fg,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }
            rt.PopAxisAlignedClip();

            // 全角 ÷ 半角
            let (cm, cf) = self.font_current();
            let r = self.font_ratio(&cm, &cf);
            let ok = (r - 2.0).abs() < 0.02;
            let msg = if ok {
                format!("全角 ÷ 半角 = {r:.2} ✓ 桁がぴったり揃います")
            } else {
                format!("全角 ÷ 半角 = {r:.2} ⚠ 全角が半角のちょうど2倍になりません(桁がずれます)")
            };
            self.small_text(
                rt,
                &msg,
                l.x0 + 2.0 * sc,
                l.status_y,
                &br(
                    if ok {
                        self.ok_color()
                    } else {
                        self.warn_color()
                    },
                    1.0,
                ),
            );

            for i in 0..2 {
                self.draw_font_section(rt, p, &l, i, hov);
            }

            // サイズ・行間
            for (k, (label, min, max, _)) in SLIDERS.iter().enumerate() {
                let c = l.sliders[k];
                let yc = (c.1 + c.3) / 2.0;
                self.ui_text(rt, label, l.x0, yc, &b_text);
                let v = if k == 0 {
                    self.settings.font_size
                } else {
                    self.settings.line_height
                };
                let t = ((v - min) / (max - min)).clamp(0.0, 1.0);
                let tx = c.0 + t * (c.2 - c.0);
                rt.FillRoundedRectangle(
                    &rr(Cell(c.0, yc - 2.0 * sc, c.2, yc + 2.0 * sc), 2.0),
                    &b_border,
                );
                rt.FillRoundedRectangle(
                    &rr(Cell(c.0, yc - 2.0 * sc, tx, yc + 2.0 * sc), 2.0),
                    &b_accent,
                );
                rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: windows_numerics::Vector2 { X: tx, Y: yc },
                        radiusX: 7.0 * sc,
                        radiusY: 7.0 * sc,
                    },
                    &b_accent,
                );
                let val = if k == 0 {
                    format!("{}px", v as i32)
                } else {
                    format!("{v:.2}")
                };
                self.ui_text(
                    rt,
                    &val,
                    c.2 + 58.0 * sc - self.ui_width(&val),
                    yc,
                    &b_muted,
                );
            }
            self.draw_checkbox(
                rt,
                p,
                l.lig,
                self.settings.ligatures,
                "リガチャ(-> や != を1つの記号のように描画)",
                hov == Some(Item::Lig),
            );
            let hot = hov == Some(Item::Reset);
            rt.FillRoundedRectangle(
                &rr(l.reset, 4.0),
                &if hot {
                    br(p.border, 1.0)
                } else {
                    br(p.bg, 1.0)
                },
            );
            rt.DrawRoundedRectangle(&rr(l.reset, 4.0), &b_border, 1.0, None);
            self.ui_text(
                rt,
                "既定に戻す",
                l.reset.0 + 12.0 * sc,
                (l.reset.1 + l.reset.3) / 2.0,
                &b_text,
            );
            rt.PopAxisAlignedClip();
        }
    }

    fn draw_checkbox(
        &self,
        rt: &ID2D1HwndRenderTarget,
        p: &Pal,
        c: Cell,
        on: bool,
        label: &str,
        hot: bool,
    ) {
        let sc = self.g.scale;
        let br =
            |col: u32, a: f32| unsafe { rt.CreateSolidColorBrush(&rgb(col, a), None).unwrap() };
        let yc = (c.1 + c.3) / 2.0;
        let b = Cell(c.0, yc - 7.0 * sc, c.0 + 14.0 * sc, yc + 7.0 * sc);
        let rr = D2D1_ROUNDED_RECT {
            rect: b.d2d(),
            radiusX: 3.0 * sc,
            radiusY: 3.0 * sc,
        };
        unsafe {
            if on {
                rt.FillRoundedRectangle(&rr, &br(p.accent, 1.0));
            } else {
                rt.DrawRoundedRectangle(
                    &rr,
                    &br(if hot { p.text } else { p.muted }, 1.0),
                    1.0,
                    None,
                );
            }
        }
        if on {
            self.ui_text(rt, "✓", c.0 + 2.0 * sc, yc, &br(p.bg, 1.0));
        }
        self.ui_text(rt, label, c.0 + 20.0 * sc, yc, &br(p.text, 1.0));
    }

    fn draw_font_section(
        &self,
        rt: &ID2D1HwndRenderTarget,
        p: &Pal,
        l: &Lay,
        i: usize,
        hov: Option<Item>,
    ) {
        let (s, sc) = (l.secs[i], self.g.scale);
        let br = |c: u32, a: f32| unsafe { rt.CreateSolidColorBrush(&rgb(c, a), None).unwrap() };
        let (b_text, b_muted, b_border, b_accent, b_surface) = (
            br(p.text, 1.0),
            br(p.muted, 1.0),
            br(p.border, 1.0),
            br(p.accent, 1.0),
            br(p.surface, 1.0),
        );
        let rr = |c: Cell, r: f32| D2D1_ROUNDED_RECT {
            rect: c.d2d(),
            radiusX: r * sc,
            radiusY: r * sc,
        };
        let st = &self.fnt.lists[i];
        unsafe {
            self.ui_text(rt, TITLES[i].0, l.x0, s.title_y, &b_text);
            rt.DrawTextLayout(
                windows_numerics::Vector2 {
                    X: l.x0,
                    Y: s.note_y,
                },
                &self.wrap_layout(TITLES[i].1, l.inner_w),
                &b_muted,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );

            // 絞り込み欄
            let focused = self.find.focus
                == if i == 0 {
                    Focus::FontMain
                } else {
                    Focus::FontJa
                };
            rt.FillRoundedRectangle(&rr(s.search, 4.0), &b_surface);
            rt.DrawRoundedRectangle(
                &rr(s.search, 4.0),
                &if focused {
                    br(p.accent, 1.0)
                } else {
                    br(p.border, 1.0)
                },
                1.0,
                None,
            );
            let yc = (s.search.1 + s.search.3) / 2.0;
            let mut text = st.search.text.clone();
            if focused && !self.comp.is_empty() {
                let at = text
                    .char_indices()
                    .nth(st.search.caret)
                    .map(|(i, _)| i)
                    .unwrap_or(text.len());
                text.insert_str(at, &self.comp);
            }
            if text.is_empty() {
                self.ui_text(rt, "名前で検索", s.search.0 + 6.0 * sc, yc, &b_muted);
            } else {
                rt.PushAxisAlignedClip(
                    &Cell(
                        s.search.0 + 2.0,
                        s.search.1 + 2.0,
                        s.search.2 - 2.0,
                        s.search.3 - 2.0,
                    )
                    .d2d(),
                    D2D1_ANTIALIAS_MODE_ALIASED,
                );
                let cur = if focused {
                    self.comp.chars().take(self.comp_cur).count()
                } else {
                    0
                };
                let caret_x = self.field_x(&text, st.search.caret + cur);
                let shift = (caret_x - (s.search.2 - s.search.0 - 16.0 * sc)).max(0.0);
                self.ui_text(rt, &text, s.search.0 + 6.0 * sc - shift, yc, &b_text);
                rt.PopAxisAlignedClip();
            }
            if focused {
                let cur = self.comp.chars().take(self.comp_cur).count();
                let q = &st.search;
                let t = if self.comp.is_empty() {
                    q.text.clone()
                } else {
                    text.clone()
                };
                let cx = self.field_x(&t, q.caret + cur);
                let shift = (cx - (s.search.2 - s.search.0 - 16.0 * sc)).max(0.0);
                let x = s.search.0 + 6.0 * sc + cx - shift;
                rt.FillRectangle(
                    &Cell(x, s.search.1 + 5.0 * sc, x + 1.0, s.search.3 - 5.0 * sc).d2d(),
                    &b_text,
                );
            }
            self.draw_checkbox(
                rt,
                p,
                s.mono,
                st.mono,
                "等幅のみ",
                hov == Some(Item::Mono(i)),
            );
            self.draw_checkbox(
                rt,
                p,
                s.ja,
                st.ja,
                "日本語対応のみ",
                hov == Some(Item::Ja(i)),
            );
            let shown = self.font_shown(i);
            self.small_text(
                rt,
                &format!("{} / {}", shown.len(), self.fnt.fonts.len()),
                s.count_x,
                (s.bar_y + s.bar_y + 26.0 * sc) / 2.0,
                &b_muted,
            );

            // 一覧
            let row_h = 26.0 * sc;
            let cur = if i == 0 {
                &self.settings.font_family
            } else {
                &self.settings.fallback_family
            };
            rt.PushAxisAlignedClip(&s.list.d2d(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            let first = (st.scroll / row_h) as usize;
            for (k, &fi) in shown.iter().enumerate().skip(first) {
                let top = s.list.1 + k as f32 * row_h - st.scroll;
                if top >= s.list.3 {
                    break;
                }
                let row = Cell(s.list.0, top, s.list.2, top + row_h);
                let f = &self.fnt.fonts[fi];
                if hov == Some(Item::Row(i, k)) {
                    rt.FillRectangle(&row.d2d(), &b_border);
                }
                if &f.name == cur {
                    rt.FillRectangle(
                        &Cell(row.0, row.1, row.0 + 3.0 * sc, row.3).d2d(),
                        &b_accent,
                    );
                }
                let yc = (row.1 + row.3) / 2.0;
                rt.PushAxisAlignedClip(
                    &Cell(row.0, row.1, row.0 + 156.0 * sc, row.3).d2d(),
                    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                );
                self.ui_text(rt, &f.name, row.0 + 8.0 * sc, yc, &b_text);
                rt.PopAxisAlignedClip();
                // 見本はそのフォントで描く(日本語の一覧は、現在のメインフォントとの組み合わせ)
                let (m, fb) = if i == 0 {
                    (f.name.clone(), self.settings.fallback_family.clone())
                } else {
                    (self.settings.font_family.clone(), f.name.clone())
                };
                let badge = if i == 1 {
                    let r = self.font_ratio(&m, &fb);
                    let ok = (r - 2.0).abs() < 0.02;
                    Some((
                        if ok {
                            "2:1 ✓".to_string()
                        } else {
                            format!("{r:.2}:1")
                        },
                        ok,
                    ))
                } else {
                    None
                };
                let bw = badge
                    .as_ref()
                    .map_or(0.0, |(t, _)| self.small_width(t) + 8.0 * sc);
                if let Some(dw) = self.g.dw.as_ref() {
                    let fmt = text_format(dw, &m, &fb, 14.0 * sc);
                    let u: Vec<u16> = DEMO.encode_utf16().collect();
                    if let Ok(lay) = dw.CreateTextLayout(&u, &fmt, 1000.0, row_h) {
                        let mut mt = DWRITE_TEXT_METRICS::default();
                        let _ = lay.GetMetrics(&mut mt);
                        rt.PushAxisAlignedClip(
                            &Cell(row.0 + 160.0 * sc, row.1, row.2 - bw - 4.0 * sc, row.3).d2d(),
                            D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                        );
                        rt.DrawTextLayout(
                            windows_numerics::Vector2 {
                                X: row.0 + 160.0 * sc,
                                Y: yc - mt.height / 2.0,
                            },
                            &lay,
                            &b_text,
                            D2D1_DRAW_TEXT_OPTIONS_NONE,
                        );
                        rt.PopAxisAlignedClip();
                    }
                }
                if let Some((t, ok)) = badge {
                    self.small_text(
                        rt,
                        &t,
                        row.2 - bw,
                        yc,
                        &br(
                            if ok {
                                self.ok_color()
                            } else {
                                self.warn_color()
                            },
                            1.0,
                        ),
                    );
                }
            }
            rt.PopAxisAlignedClip();
            rt.DrawRoundedRectangle(&rr(s.list, 6.0), &b_border, 1.0, None);
        }
    }
}

impl App {
    /// フォントパネルのスクロールバー用の情報: [パネル全体, メインの一覧, 日本語の一覧](単位は px)。
    /// 一覧のバーは、一覧の上端がパネルの表示範囲にあるときだけ出す(下がはみ出す分は、表示範囲までにする)
    pub(crate) fn font_bars(&self) -> [Option<crate::vscroll::Bar>; 3] {
        if !self.fnt.open {
            return [None, None, None];
        }
        let (l, sc) = (self.font_lay(), self.g.scale);
        let view = l.panel.3 - l.panel.1;
        let panel = (l.max_scroll > 0.0).then_some(crate::vscroll::Bar {
            right: l.panel.2,
            top: l.panel.1 + 8.0 * sc,
            bottom: l.panel.3 - 8.0 * sc,
            total: view + l.max_scroll,
            view,
            off: self.fnt.scroll,
        });
        let list = |i: usize| {
            let s = l.secs[i].list;
            let row_h = 26.0 * sc;
            let total = self.font_shown(i).len() as f32 * row_h;
            let v = LIST_ROWS * row_h;
            (total > v + 1.0 && s.1 >= l.panel.1 && s.1 < l.panel.3 - 40.0 * sc).then_some(
                crate::vscroll::Bar {
                    right: s.2,
                    top: s.1,
                    bottom: s.3.min(l.panel.3 - 8.0 * sc),
                    total,
                    view: v,
                    off: self.fnt.lists[i].scroll,
                },
            )
        };
        [panel, list(0), list(1)]
    }

    pub(crate) fn font_bar_set(&mut self, which: usize, off: f32) {
        let sc = self.g.scale;
        if which == 0 {
            let max = self.font_lay().max_scroll;
            self.fnt.scroll = off.clamp(0.0, max);
        } else {
            let i = which - 1;
            let max =
                (self.font_shown(i).len() as f32 * 26.0 * sc - LIST_ROWS * 26.0 * sc).max(0.0);
            self.fnt.lists[i].scroll = off.clamp(0.0, max);
        }
        self.invalidate();
    }
}
