//! 検索・置換バー(エディタ領域の上)。描画・入力・クリック。検索そのものは search.rs。

use regex::{NoExpand, Regex};
use windows::Win32::Foundation::POINT;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::UI::Input::Ime::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

use crate::app::App;
use crate::field::Field;
use crate::gfx::{Pal, rgb};
use crate::hover::Hover;
use crate::search;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Editor,
    FifQuery,
    FifReplace,
    FifInclude,
    Palette,
    Outline,
    Query,
    Replace,
    FontMain,
    FontJa,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FindHit {
    Query,
    Replace,
    Case,
    Word,
    Regex,
    Prev,
    Next,
    Close,
    ReplaceOne,
    ReplaceAll,
    InSelection,
}

pub struct FindState {
    pub open: bool,
    pub focus: Focus,
    pub query: Field,
    pub replace: Field,
    pub case: bool,
    pub word: bool,
    pub regex: bool,
    pub in_selection: bool,
    pub re: Option<Regex>,
    pub err: Option<String>,
    pub count: Option<usize>,
    pub msg: String,
    pub query_hist: Vec<String>,
    pub replace_hist: Vec<String>,
    pub hist_idx: Option<usize>,
}

impl Default for FindState {
    fn default() -> Self {
        FindState {
            open: false,
            focus: Focus::Editor,
            query: Field::default(),
            replace: Field::default(),
            case: false,
            word: false,
            regex: false,
            in_selection: false,
            re: None,
            err: None,
            count: None,
            msg: String::new(),
            query_hist: Vec::new(),
            replace_hist: Vec::new(),
            hist_idx: None,
        }
    }
}

struct FRect {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

impl FRect {
    fn contains(&self, x: f32, y: f32) -> bool {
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

/// 巨大な文書では総数の計算を省く(文字数)
const COUNT_MAX_CHARS: usize = 3_000_000;

impl App {
    pub fn find_h(&self) -> f32 {
        if self.find.open {
            68.0 * self.g.scale
        } else {
            0.0
        }
    }

    /// エディタ領域の上端(タブ列と、開いていれば警告バー・検索バー・分割主ペインヘッダの下)
    pub fn ed_top(&self) -> f32 {
        self.g.top_px + self.banner_h() + self.find_h() + self.main_split_hdr_h()
    }

    // ---- 開閉・検索の実行 ----
    pub fn open_find(&mut self, replace: bool) {
        self.find.open = true;
        self.find.focus = if replace {
            Focus::Replace
        } else {
            Focus::Query
        };
        let sel = self.doc().selected_text();
        if !sel.is_empty() && !sel.contains('\n') && sel.chars().count() < 200 {
            self.find.query.set(&sel);
        }
        self.find.query.select_all();
        self.refresh_find(false);
        self.reveal();
    }

    pub fn close_find(&mut self) {
        self.find.open = false;
        self.find.focus = Focus::Editor;
        self.reveal();
    }

    /// 検索語・オプションが変わったときにパターンと件数を更新する。`jump` なら最初の一致へ移る。
    pub fn refresh_find(&mut self, jump: bool) {
        self.find.msg.clear();
        let f = &self.find;
        match search::build(&f.query.text, f.case, f.word, f.regex) {
            Ok(re) => {
                let multi = search::is_multiline(&f.query.text, f.regex);
                let n = (self.doc().len_chars() < COUNT_MAX_CHARS).then(|| {
                    if multi {
                        search::count_multiline(&self.doc().rope, &re, 100_000)
                    } else {
                        search::count(&self.doc().rope, &re, 100_000)
                    }
                });
                self.find.err = None;
                self.find.count = n;
                self.find.re = Some(re);
                if jump {
                    self.find_step(true, true);
                }
            }
            Err(e) => {
                self.find.re = None;
                self.find.count = None;
                self.find.err = (!self.find.query.text.is_empty()).then_some(e);
            }
        }
        self.invalidate();
    }

    fn push_find_history(&mut self, is_replace: bool) {
        let text = if is_replace {
            self.find.replace.text.clone()
        } else {
            self.find.query.text.clone()
        };
        if text.is_empty() {
            return;
        }
        let hist = if is_replace {
            &mut self.find.replace_hist
        } else {
            &mut self.find.query_hist
        };
        if hist.last().map(String::as_str) != Some(text.as_str()) {
            hist.retain(|h| h != &text);
            hist.push(text);
            if hist.len() > 30 {
                hist.remove(0);
            }
        }
        self.find.hist_idx = None;
    }

    fn step_find_history(&mut self, up: bool) {
        let is_replace = self.find.focus == Focus::Replace;
        let len = if is_replace {
            self.find.replace_hist.len()
        } else {
            self.find.query_hist.len()
        };
        if len == 0 {
            return;
        }
        let next_idx = match self.find.hist_idx {
            None if up => Some(len - 1),
            None => None,
            Some(i) if up => Some(i.saturating_sub(1)),
            Some(i) if i + 1 < len => Some(i + 1),
            Some(_) => None,
        };
        self.find.hist_idx = next_idx;
        let text = next_idx
            .map(|i| {
                if is_replace {
                    self.find.replace_hist[i].clone()
                } else {
                    self.find.query_hist[i].clone()
                }
            })
            .unwrap_or_default();
        if is_replace {
            self.find.replace.set(&text);
            self.invalidate();
        } else {
            self.find.query.set(&text);
            self.refresh_find(true);
        }
    }

    /// 次/前の一致へ。`from_start` なら現在の選択の先頭から探す(入力中の絞り込み用)
    pub fn find_step(&mut self, forward: bool, from_start: bool) {
        let Some(re) = self.find.re.clone() else {
            return;
        };
        if !from_start {
            self.push_find_history(false);
        }
        let (a, b) = self.doc().sel();
        let pos = if forward && !from_start { b } else { a };
        let multi = search::is_multiline(&self.find.query.text, self.find.regex);
        let hit = if multi {
            search::find_next_multiline(&self.doc().rope, &re, pos, forward)
        } else {
            search::find_next(&self.doc().rope, &re, pos, forward)
        };
        match hit {
            Some((s, e)) => {
                let d = self.doc_mut();
                d.anchor = s;
                d.caret = e;
                self.find.msg.clear();
                self.reveal();
            }
            None => {
                self.find.msg = "見つかりません".into();
                self.invalidate();
            }
        }
    }

    pub fn replace_one(&mut self) {
        if self.reject_if_readonly() {
            return;
        }
        let Some(re) = self.find.re.clone() else {
            return;
        };
        self.push_find_history(false);
        self.push_find_history(true);
        let sel = self.doc().selected_text();
        let is_match = !sel.is_empty()
            && re
                .find(&sel)
                .is_some_and(|m| m.start() == 0 && m.end() == sel.len());
        if is_match {
            let repl = self.find.replace.text.clone();
            let new = if self.find.regex {
                let exp = search::unescape_replace(&repl);
                re.replace(&sel, exp.as_str()).into_owned()
            } else {
                re.replace(&sel, NoExpand(&repl)).into_owned()
            };
            let (a, b) = self.doc().sel();
            self.doc_mut().apply(a, b - a, &new, true);
            self.refresh_find(false);
        }
        self.find_step(true, false);
    }

    pub fn replace_all(&mut self) {
        if self.reject_if_readonly() {
            return;
        }
        let Some(re) = self.find.re.clone() else {
            return;
        };
        self.push_find_history(false);
        self.push_find_history(true);
        let repl = self.find.replace.text.clone();
        let multi = search::is_multiline(&self.find.query.text, self.find.regex);
        let res = if self.find.in_selection {
            let (a, b) = self.doc().sel();
            if a == b {
                self.find.msg = "選択範囲がありません".into();
                self.invalidate();
                return;
            }
            search::replace_in_range(&self.doc().rope, &re, &repl, !self.find.regex, a, b)
        } else if multi {
            search::replace_all_multiline(&self.doc().rope, &re, &repl, !self.find.regex)
        } else {
            search::replace_all(&self.doc().rope, &re, &repl, !self.find.regex)
        };
        match res {
            Some((s, e, text, n)) => {
                self.doc_mut().apply(s, e - s, &text, true);
                self.doc_mut().caret = s;
                self.doc_mut().anchor = s;
                self.refresh_find(false);
                self.find.msg = format!("{n} 件を置換しました");
                self.reveal();
            }
            None => {
                self.find.msg = "見つかりません".into();
                self.invalidate();
            }
        }
    }

    /// 入力(文字・IME 確定)を、フォーカス中の場所へ入れる
    pub fn insert_text(&mut self, s: &str) {
        match self.find.focus {
            Focus::Editor => {
                if self.split_active_focus() {
                    self.split_insert_text(s);
                    return;
                }
                if self.md_active() || self.csv_active() || self.reject_if_readonly() {
                    return;
                }
                self.keymacro
                    .record(crate::keymacro::MacroStep::Insert(s.to_string()));
                let mut cs = s.chars();
                let single = cs.next().filter(|_| cs.next().is_none());
                let plain = self.doc().lang_name() == crate::lang::PLAIN;
                let on = crate::pair::enabled(&self.settings.brackets_mode, plain);
                if !(on && single.is_some_and(|c| self.doc_mut().auto_pair(c))) {
                    self.doc_mut().insert(s);
                }
                if single.is_some() || s == "\n" {
                    self.update_assist();
                }
                self.reveal();
            }
            Focus::Query => {
                self.find.query.insert(s);
                self.refresh_find(true);
            }
            Focus::Replace => {
                self.find.replace.insert(s);
                self.invalidate();
            }
            Focus::FifQuery | Focus::FifReplace | Focus::FifInclude => {
                self.field_mut().insert(s);
                self.invalidate();
            }
            Focus::Palette => {
                self.palette.field.insert(s);
                self.refilter_palette();
                self.invalidate();
            }
            Focus::FontMain | Focus::FontJa => {
                self.font_field_mut().insert(s);
                self.invalidate();
            }
            Focus::Outline => {
                self.outline.query.insert(s);
                self.outline.scroll = 0;
                self.invalidate();
            }
        }
    }

    // ---- キー ----
    fn field_mut(&mut self) -> &mut Field {
        match self.find.focus {
            Focus::Replace => &mut self.find.replace,
            Focus::Outline => &mut self.outline.query,
            Focus::Palette => &mut self.palette.field,
            Focus::FontMain | Focus::FontJa => self.font_field_mut(),
            Focus::FifQuery => &mut self.fif.query,
            Focus::FifReplace => &mut self.fif.replace,
            Focus::FifInclude => &mut self.fif.include,
            _ => &mut self.find.query,
        }
    }

    /// 検索が有効なら次/前へ、なければ検索バーを開く(F3)
    pub fn find_or_open(&mut self, forward: bool) {
        if self.find.re.is_none() {
            self.open_find(false);
        } else {
            self.find_step(forward, false);
        }
    }

    /// 入力欄にフォーカスがあるときのキー。処理したら true。
    pub fn find_key(&mut self, vk: u16) -> bool {
        if self.find.focus == Focus::Editor {
            return false;
        }
        let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
        let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
        let before = self.field_mut().text.clone();
        match VIRTUAL_KEY(vk) {
            VK_LEFT => {
                let f = self.field_mut();
                f.move_to(f.caret.saturating_sub(1), shift);
            }
            VK_RIGHT => {
                let f = self.field_mut();
                f.move_to(f.caret + 1, shift);
            }
            VK_HOME => self.field_mut().move_to(0, shift),
            VK_END => self.field_mut().move_to(usize::MAX / 2, shift),
            VK_BACK => self.field_mut().backspace(false),
            VK_DELETE => self.field_mut().backspace(true),
            VK_A if ctrl => self.field_mut().select_all(),
            VK_C if ctrl => {
                let t = self.field_mut().selected();
                self.set_clipboard(&t);
                return true;
            }
            VK_X if ctrl => {
                let t = self.field_mut().selected();
                self.set_clipboard(&t);
                self.field_mut().backspace(false);
            }
            VK_V if ctrl => {
                let t = self.get_clipboard();
                self.field_mut().insert(&t);
            }
            _ => return self.find_command_key(vk, shift),
        }
        if self.find.focus == Focus::Palette && self.palette.field.text != before {
            self.refilter_palette();
        }
        if self.find.focus == Focus::Query && self.find.query.text != before {
            self.refresh_find(true);
        }
        self.invalidate();
        true
    }

    /// 編集以外のキー(Esc・Enter・Tab)
    fn find_command_key(&mut self, vk: u16, shift: bool) -> bool {
        if matches!(self.find.focus, Focus::FontMain | Focus::FontJa) {
            return match VIRTUAL_KEY(vk) {
                VK_ESCAPE => {
                    self.close_font_panel();
                    true
                }
                _ => false,
            };
        }
        if matches!(
            self.find.focus,
            Focus::FifQuery | Focus::FifReplace | Focus::FifInclude
        ) {
            return match VIRTUAL_KEY(vk) {
                VK_ESCAPE => {
                    self.close_fif();
                    true
                }
                VK_RETURN => {
                    if self.find.focus == Focus::FifReplace {
                        self.run_fif_replace();
                    } else {
                        self.run_fif();
                    }
                    true
                }
                VK_TAB => {
                    self.find.focus = match self.find.focus {
                        Focus::FifQuery => Focus::FifReplace,
                        Focus::FifReplace => Focus::FifInclude,
                        _ => Focus::FifQuery,
                    };
                    self.invalidate();
                    true
                }
                _ => false,
            };
        }
        if self.find.focus == Focus::Palette {
            return self.palette_key(vk);
        }
        if self.find.focus == Focus::Outline {
            return match VIRTUAL_KEY(vk) {
                VK_ESCAPE => {
                    self.find.focus = Focus::Editor;
                    self.invalidate();
                    true
                }
                VK_RETURN => {
                    if let Some(&i) = self.outline.shown.first() {
                        let line = self.outline.items[i].line;
                        self.outline_jump(line);
                    }
                    true
                }
                _ => false,
            };
        }
        match VIRTUAL_KEY(vk) {
            VK_ESCAPE => self.close_find(),
            VK_UP => self.step_find_history(true),
            VK_DOWN => self.step_find_history(false),
            VK_RETURN => {
                if self.find.focus == Focus::Query {
                    self.find_step(!shift, false);
                } else {
                    self.replace_one();
                }
            }
            VK_TAB => {
                self.find.focus = if self.find.focus == Focus::Query {
                    Focus::Replace
                } else {
                    Focus::Query
                };
                self.invalidate();
            }
            _ => return false,
        }
        true
    }

    // ---- 配置 ----
    fn find_layout(&self) -> Vec<(FindHit, FRect)> {
        let sc = self.g.scale;
        let (y1, row_h) = (self.g.top_px + self.banner_h() + 6.0 * sc, 26.0 * sc);
        let y2 = y1 + 32.0 * sc;
        let (fx0, fw) = (self.ed_left() + 52.0 * sc, 280.0 * sc);
        let r = |x0: f32, y0: f32, x1: f32, y1: f32| FRect { x0, y0, x1, y1 };
        let mut v = vec![
            (FindHit::Query, r(fx0, y1, fx0 + fw, y1 + row_h)),
            (FindHit::Replace, r(fx0, y2, fx0 + fw, y2 + row_h)),
        ];
        let mut x = fx0 + fw + 8.0 * sc;
        for (h, label) in [
            (FindHit::Case, "Aa"),
            (FindHit::Word, "単語"),
            (FindHit::Regex, ".*"),
            (FindHit::Prev, "\u{2191}"),
            (FindHit::Next, "\u{2193}"),
        ] {
            let w = self.ui_width(label) + 16.0 * sc;
            v.push((h, r(x, y1, x + w, y1 + row_h)));
            x += w + 4.0 * sc;
        }
        let mut x = fx0 + fw + 8.0 * sc;
        for (h, label) in [
            (FindHit::ReplaceOne, "置換"),
            (FindHit::ReplaceAll, "すべて置換"),
            (FindHit::InSelection, "選択内"),
        ] {
            let w = self.ui_width(label) + 16.0 * sc;
            v.push((h, r(x, y2, x + w, y2 + row_h)));
            x += w + 4.0 * sc;
        }
        let cw = self.ed_right();
        v.push((
            FindHit::Close,
            r(cw - 36.0 * sc, y1, cw - 8.0 * sc, y1 + row_h),
        ));
        v
    }

    fn label_of(h: FindHit) -> &'static str {
        match h {
            FindHit::Case => "Aa",
            FindHit::Word => "単語",
            FindHit::Regex => ".*",
            FindHit::Prev => "\u{2191}",
            FindHit::Next => "\u{2193}",
            FindHit::Close => "\u{00d7}",
            FindHit::ReplaceOne => "置換",
            FindHit::ReplaceAll => "すべて置換",
            FindHit::InSelection => "選択内",
            _ => "",
        }
    }

    /// 点の下にある検索バーの部品
    pub fn find_hit_at(&self, x: f32, y: f32) -> Option<FindHit> {
        self.find_layout()
            .into_iter()
            .find(|(_, r)| r.contains(x, y))
            .map(|(h, _)| h)
    }

    // ---- クリック ----
    /// 検索バー内のクリック。処理したら true。
    pub fn find_click(&mut self, x: f32, y: f32) -> bool {
        let fy0 = self.g.top_px + self.banner_h();
        if !self.find.open || y < fy0 || y >= self.ed_top() {
            return false;
        }
        let Some((hit, rect)) = self
            .find_layout()
            .into_iter()
            .find(|(_, r)| r.contains(x, y))
        else {
            return true;
        };
        let left = rect.x0;
        match hit {
            FindHit::Query | FindHit::Replace => {
                let text = if hit == FindHit::Query {
                    self.find.query.text.clone()
                } else {
                    self.find.replace.text.clone()
                };
                let pos = self.field_hit(&text, x - left - 6.0 * self.g.scale);
                self.find.focus = if hit == FindHit::Query {
                    Focus::Query
                } else {
                    Focus::Replace
                };
                let f = if hit == FindHit::Query {
                    &mut self.find.query
                } else {
                    &mut self.find.replace
                };
                f.move_to(pos, false);
            }
            FindHit::Case => {
                self.find.case = !self.find.case;
                self.refresh_find(true);
            }
            FindHit::Word => {
                self.find.word = !self.find.word;
                self.refresh_find(true);
            }
            FindHit::Regex => {
                self.find.regex = !self.find.regex;
                self.refresh_find(true);
            }
            FindHit::Prev => self.find_step(false, false),
            FindHit::Next => self.find_step(true, false),
            FindHit::Close => self.close_find(),
            FindHit::ReplaceOne => self.replace_one(),
            FindHit::ReplaceAll => self.replace_all(),
            FindHit::InSelection => {
                self.find.in_selection = !self.find.in_selection;
            }
        }
        self.invalidate();
        true
    }

    // ---- 入力欄の測定 ----
    pub(crate) fn field_x(&self, text: &str, chars: usize) -> f32 {
        let u16idx: u32 = text.chars().take(chars).map(|c| c.len_utf16() as u32).sum();
        let (mut x, mut y) = (0f32, 0f32);
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        unsafe {
            let _ = self
                .ui_layout(text)
                .HitTestTextPosition(u16idx, false, &mut x, &mut y, &mut m);
        }
        x
    }

    pub(crate) fn field_hit(&self, text: &str, x: f32) -> usize {
        let (mut trailing, mut inside) = (windows::core::BOOL(0), windows::core::BOOL(0));
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        unsafe {
            let _ = self.ui_layout(text).HitTestPoint(
                x.max(0.0),
                0.0,
                &mut trailing,
                &mut inside,
                &mut m,
            );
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
    }

    /// IME の候補窓を、フォーカス中の入力欄のカーソル直下へ
    pub fn place_ime_field(&self) {
        if matches!(self.find.focus, Focus::FontMain | Focus::FontJa) {
            return self.place_ime_font();
        }
        if matches!(
            self.find.focus,
            Focus::FifQuery | Focus::FifReplace | Focus::FifInclude
        ) {
            return self.place_ime_fif();
        }
        if self.find.focus == Focus::Palette {
            return self.place_ime_palette();
        }
        if self.find.focus == Focus::Outline {
            return self.place_ime_outline();
        }
        let (hit, f) = match self.find.focus {
            Focus::Query => (FindHit::Query, &self.find.query),
            Focus::Replace => (FindHit::Replace, &self.find.replace),
            Focus::Editor
            | Focus::Outline
            | Focus::Palette
            | Focus::FontMain
            | Focus::FontJa
            | Focus::FifQuery
            | Focus::FifReplace
            | Focus::FifInclude => return,
        };
        let Some((_, r)) = self.find_layout().into_iter().find(|(h, _)| *h == hit) else {
            return;
        };
        let x = r.x0 + 6.0 * self.g.scale + self.field_x(&f.text, f.caret);
        unsafe {
            let ctx = ImmGetContext(self.hwnd);
            if !ctx.is_invalid() {
                let cf = CANDIDATEFORM {
                    dwIndex: 0,
                    dwStyle: CFS_CANDIDATEPOS,
                    ptCurrentPos: POINT {
                        x: x as i32,
                        y: r.y1 as i32,
                    },
                    rcArea: RECT::default(),
                };
                let _ = ImmSetCandidateWindow(ctx, &cf);
                let _ = ImmReleaseContext(self.hwnd, ctx);
            }
        }
    }

    /// 表示行 `range` 内の一致(論理行内の桁範囲)。強調表示用
    pub fn row_matches(&self, line: usize, range: (usize, usize)) -> Vec<(usize, usize)> {
        let Some(re) = self.find.re.as_ref().filter(|_| self.find.open) else {
            return Vec::new();
        };
        if self.doc().line_len(line) > 20_000 {
            return Vec::new();
        }
        let text = search::line_text(&self.doc().rope, line);
        search::line_matches(re, &text)
            .into_iter()
            .filter(|m| m.1 > range.0 && m.0 < range.1)
            .map(|m| (m.0.max(range.0), m.1.min(range.1)))
            .collect()
    }

    // ---- 描画 ----
    pub fn draw_find_bar(&self, rt: &ID2D1HwndRenderTarget, p: &Pal) {
        if !self.find.open {
            return;
        }
        let sc = self.g.scale;
        unsafe {
            let br = |c: u32| rt.CreateSolidColorBrush(&rgb(c, 1.0), None).unwrap();
            let (b_bg, b_surface, b_border, b_accent, b_text, b_muted) = (
                br(p.bg),
                br(p.surface),
                br(p.border),
                br(p.accent),
                br(p.text),
                br(p.muted),
            );
            let b_sel = rt.CreateSolidColorBrush(&rgb(p.sel, 0.5), None).unwrap();
            let (top, bot) = (self.g.top_px + self.banner_h(), self.ed_top());
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: self.ed_left(),
                    top,
                    right: self.ed_right(),
                    bottom: bot,
                },
                &b_bg,
            );
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: self.ed_left(),
                    top: bot - 1.0,
                    right: self.ed_right(),
                    bottom: bot,
                },
                &b_border,
            );
            let layout = self.find_layout();
            let yc_of = |r: &FRect| (r.y0 + r.y1) / 2.0;
            for (h, r) in &layout {
                let rr = D2D1_ROUNDED_RECT {
                    rect: r.d2d(),
                    radiusX: 4.0 * sc,
                    radiusY: 4.0 * sc,
                };
                match h {
                    FindHit::Query | FindHit::Replace => {
                        let (f, focused) = if *h == FindHit::Query {
                            (&self.find.query, self.find.focus == Focus::Query)
                        } else {
                            (&self.find.replace, self.find.focus == Focus::Replace)
                        };
                        rt.FillRoundedRectangle(&rr, &b_surface);
                        rt.DrawRoundedRectangle(
                            &rr,
                            if focused { &b_accent } else { &b_border },
                            1.0,
                            None,
                        );
                        self.ui_text(
                            rt,
                            if *h == FindHit::Query {
                                "検索"
                            } else {
                                "置換"
                            },
                            self.ed_left() + 12.0 * sc,
                            yc_of(r),
                            &b_muted,
                        );
                        // 入力欄の内側にだけ描く。長い文字列はカーソルが見えるよう左へずらす
                        rt.PushAxisAlignedClip(
                            &D2D_RECT_F {
                                left: r.x0 + 2.0,
                                top: r.y0 + 2.0,
                                right: r.x1 - 2.0,
                                bottom: r.y1 - 2.0,
                            },
                            D2D1_ANTIALIAS_MODE_ALIASED,
                        );
                        let mut text = f.text.clone();
                        if focused && !self.comp.is_empty() {
                            let at = text
                                .char_indices()
                                .nth(f.caret)
                                .map(|(i, _)| i)
                                .unwrap_or(text.len());
                            text.insert_str(at, &self.comp);
                        }
                        let cur_chars = if focused {
                            self.comp.chars().take(self.comp_cur).count()
                        } else {
                            0
                        };
                        let caret_x = self.field_x(&text, f.caret + cur_chars);
                        let shift = (caret_x - (r.x1 - r.x0 - 16.0 * sc)).max(0.0);
                        let tx = r.x0 + 6.0 * sc - shift;
                        if f.sel().0 != f.sel().1 {
                            let (a, b) = (
                                self.field_x(&text, f.sel().0),
                                self.field_x(&text, f.sel().1),
                            );
                            rt.FillRectangle(
                                &D2D_RECT_F {
                                    left: tx + a,
                                    top: r.y0 + 3.0 * sc,
                                    right: tx + b,
                                    bottom: r.y1 - 3.0 * sc,
                                },
                                &b_sel,
                            );
                        }
                        self.ui_text(rt, &text, tx, yc_of(r), &b_text);
                        if !self.comp.is_empty() && focused {
                            let (xa, xb) = (
                                self.field_x(&text, f.caret),
                                self.field_x(&text, f.caret + self.comp.chars().count()),
                            );
                            rt.FillRectangle(
                                &D2D_RECT_F {
                                    left: tx + xa,
                                    top: r.y1 - 5.0 * sc,
                                    right: tx + xb,
                                    bottom: r.y1 - 4.0 * sc,
                                },
                                &b_text,
                            );
                        }
                        if focused {
                            rt.FillRectangle(
                                &D2D_RECT_F {
                                    left: tx + caret_x,
                                    top: r.y0 + 4.0 * sc,
                                    right: tx + caret_x + 1.5 * sc,
                                    bottom: r.y1 - 4.0 * sc,
                                },
                                &b_text,
                            );
                        }
                        rt.PopAxisAlignedClip();
                    }
                    _ => {
                        let on = match h {
                            FindHit::Case => self.find.case,
                            FindHit::Word => self.find.word,
                            FindHit::Regex => self.find.regex,
                            FindHit::InSelection => self.find.in_selection,
                            _ => false,
                        };
                        if on {
                            rt.FillRoundedRectangle(&rr, &b_sel);
                        } else if self.hover == Hover::Find(*h) {
                            rt.FillRoundedRectangle(&rr, &b_border);
                        }
                        if *h != FindHit::Close {
                            rt.DrawRoundedRectangle(
                                &rr,
                                if on { &b_accent } else { &b_border },
                                1.0,
                                None,
                            );
                        }
                        let label = Self::label_of(*h);
                        let w = self.ui_width(label);
                        self.ui_text(
                            rt,
                            label,
                            (r.x0 + r.x1) / 2.0 - w / 2.0,
                            yc_of(r),
                            if on { &b_text } else { &b_muted },
                        );
                    }
                }
            }
            // 件数・メッセージ(1 行目の右側)
            if let Some((_, next)) = layout.iter().find(|(h, _)| *h == FindHit::Next) {
                let text = if let Some(e) = &self.find.err {
                    e.lines().last().unwrap_or("").trim().to_string()
                } else if !self.find.msg.is_empty() {
                    self.find.msg.clone()
                } else if let Some(n) = self.find.count {
                    if n >= 100_000 {
                        "100000+ 件".to_string()
                    } else {
                        format!("{n} 件")
                    }
                } else {
                    String::new()
                };
                let b = if self.find.err.is_some() {
                    rt.CreateSolidColorBrush(&rgb(0xc42b1c, 1.0), None).unwrap()
                } else {
                    br(p.muted)
                };
                self.ui_text(
                    rt,
                    &text,
                    next.x1 + 12.0 * sc,
                    (next.y0 + next.y1) / 2.0,
                    &b,
                );
            }
        }
    }
}
