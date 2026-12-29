//! 表示行(折り返し後の 1 行分)の計算とスクロール。
//! 折り返しなしは「論理行 = 表示行 1 つ」の特殊な場合として、同じ経路で扱う。

use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::UI::Input::Ime::*;

use crate::app::{App, MAX_DRAW_COLS};

/// これを超える長さの行は折り返さず、横スクロールの窓で表示する(巨大な 1 行でレイアウトが固まらないように)
const WRAP_MAX_CHARS: usize = 20_000;

type RowVec = Vec<(usize, usize)>;

/// Per-line cache of `rows()`. Valid only while `key` (doc, revision, width, font) is unchanged.
#[derive(Default)]
pub struct RowsCache {
    key: (u32, u64, u32, u32, bool, u64, usize),
    map: std::collections::HashMap<usize, RowVec>,
}

/// 画面に出ている表示行 1 つ
pub struct RowRef {
    pub line: usize,
    /// 論理行内の何番目の表示行か
    pub idx: usize,
    /// 論理行内の文字範囲(改行を含まない)
    pub range: (usize, usize),
    pub last: bool,
    pub y: f32,
}

impl App {
    /// 折り返す幅(px)。折り返しなしなら None
    pub fn wrap_px(&self) -> Option<f32> {
        let sc = self.g.scale;
        match self.settings.wrap_mode.as_str() {
            "window" => Some((self.ed_right() - self.gutter().1 - 8.0 * sc).max(self.g.cw * 4.0)),
            "column" => Some(self.settings.column as f32 * self.g.cw),
            _ => None,
        }
    }

    /// 論理行 `line` の表示行(論理行内の文字範囲)の一覧。必ず 1 つ以上ある。
    pub fn rows(&self, line: usize) -> Vec<(usize, usize)> {
        use std::hash::{Hash, Hasher};
        let d = self.doc();
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (
            &self.g.cfg.family,
            &self.g.cfg.fallback,
            self.g.cfg.size.to_bits(),
        )
            .hash(&mut h);
        let key = (
            d.id,
            d.rev,
            self.wrap_px().map_or(0, f32::to_bits),
            self.g.cw.to_bits(),
            self.settings.ligatures,
            h.finish(),
            d.left,
        );
        if let Ok(mut c) = self.rows_cache.try_borrow_mut() {
            if c.key != key || c.map.len() > 4000 {
                c.key = key;
                c.map.clear();
            }
            if let Some(v) = c.map.get(&line) {
                return v.clone();
            }
        }
        let v = self.rows_uncached(line);
        if let Ok(mut c) = self.rows_cache.try_borrow_mut() {
            c.map.insert(line, v.clone());
        }
        v
    }

    fn rows_uncached(&self, line: usize) -> Vec<(usize, usize)> {
        let d = self.doc();
        let len = d.line_len(line);
        let window = || {
            let s = d.left.min(len);
            vec![(s, len.min(s + MAX_DRAW_COLS))]
        };
        let Some(width) = self.wrap_px() else {
            return window();
        };
        if len == 0 {
            return vec![(0, 0)];
        }
        if len > WRAP_MAX_CHARS {
            return window();
        }
        let text: String = d.rope.line(line).chars().take(len).collect();
        let u: Vec<u16> = text.encode_utf16().collect();
        let layout = unsafe {
            self.g
                .dw
                .as_ref()
                .unwrap()
                .CreateTextLayout(&u, self.g.fmt.as_ref().unwrap(), width, 1.0e6)
                .unwrap()
        };
        if !self.settings.ligatures {
            self.no_ligatures(&layout, u.len() as u32);
        }
        let mut buf = vec![DWRITE_LINE_METRICS::default(); 4096];
        let mut n = 0u32;
        if unsafe { layout.GetLineMetrics(Some(&mut buf), &mut n) }.is_err() || n == 0 {
            return vec![(0, len)];
        }
        // UTF-16 の長さを文字数へ直しながら、範囲を並べる
        let mut out = Vec::with_capacity(n as usize);
        let mut chars = text.chars();
        let mut start = 0usize;
        for m in &buf[..n as usize] {
            let mut left = m.length as usize;
            let mut cnt = 0usize;
            while left > 0 {
                match chars.next() {
                    Some(c) => {
                        left = left.saturating_sub(c.len_utf16());
                        cnt += 1;
                    }
                    None => break,
                }
            }
            out.push((start, start + cnt));
            start += cnt;
        }
        if let Some(l) = out.last_mut() {
            l.1 = len; // 取りこぼしがあっても末尾までを覆う
        }
        out
    }

    /// 表示行の文字列。`with_comp` なら IME の未確定文字をカーソル位置へ差し込む
    pub fn row_str(&self, line: usize, range: (usize, usize), with_comp: bool) -> String {
        let d = self.doc();
        let mut s: String = d
            .rope
            .line(line)
            .chars()
            .skip(range.0)
            .take(range.1 - range.0)
            .collect();
        while s.ends_with('\n') || s.ends_with('\r') {
            s.pop();
        }
        if with_comp && !self.comp.is_empty() {
            let (cl, cc) = d.pos_to_lc(d.caret);
            let at_end_of_line = range.1 >= d.line_len(line);
            if cl == line && cc >= range.0 && (cc < range.1 || at_end_of_line) {
                let rel = (cc - range.0).min(s.chars().count());
                let at = s.char_indices().nth(rel).map(|(i, _)| i).unwrap_or(s.len());
                s.insert_str(at, &self.comp);
            }
        }
        s
    }

    /// 文字位置 → (論理行, 表示行番号, 行内の桁)
    pub fn locate(&self, pos: usize) -> (usize, usize, usize) {
        let (line, col) = self.doc().pos_to_lc(pos);
        let rows = self.rows(line);
        let idx = rows
            .iter()
            .position(|r| col < r.1)
            .unwrap_or(rows.len() - 1);
        (line, idx, col)
    }

    /// 表示行内の桁 `col`(論理行内の桁)の x 座標(本文の左端が 0)
    pub fn x_in_row(&self, line: usize, idx: usize, col: usize, with_comp: bool) -> f32 {
        let rows = self.rows(line);
        let range = rows[idx.min(rows.len() - 1)];
        let s = self.row_str(line, range, with_comp);
        let u16idx: u32 = s
            .chars()
            .take(col.saturating_sub(range.0))
            .map(|c| c.len_utf16() as u32)
            .sum();
        let (mut x, mut y) = (0f32, 0f32);
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        unsafe {
            let _ = self
                .layout(&s)
                .HitTestTextPosition(u16idx, false, &mut x, &mut y, &mut m);
        }
        x
    }

    /// (line, idx) から `delta` 表示行だけ進める(負なら戻る)。端で止まる。
    pub fn step_rows(&self, line: usize, idx: usize, delta: isize) -> (usize, usize) {
        let (mut l, mut i) = (line, idx);
        let mut d = delta;
        while d > 0 {
            if i + 1 < self.rows(l).len() {
                i += 1;
            } else if let Some(n) = self.doc().next_visible(l) {
                l = n;
                i = 0;
            } else {
                break;
            }
            d -= 1;
        }
        while d < 0 {
            if i > 0 {
                i -= 1;
            } else if let Some(p) = self.doc().prev_visible(l) {
                l = p;
                i = self.rows(l).len() - 1;
            } else {
                break;
            }
            d += 1;
        }
        (l, i)
    }

    /// 画面に出ている表示行(先頭の表示行から、エディタ領域の下端まで)
    pub fn visible_rows(&self) -> Vec<RowRef> {
        let d = self.doc();
        let bottom = self.work_bottom();
        let mut out = Vec::new();
        let (mut line, mut idx) = (
            d.visible_at_or_before(d.top.min(d.line_count().saturating_sub(1))),
            d.top_sub,
        );
        let mut y = self.ed_top();
        while y < bottom {
            let rows = self.rows(line);
            idx = idx.min(rows.len() - 1);
            out.push(RowRef {
                line,
                idx,
                range: rows[idx],
                last: idx + 1 == rows.len(),
                y,
            });
            y += self.g.lh;
            if idx + 1 < rows.len() {
                idx += 1;
            } else if let Some(n) = d.next_visible(line) {
                line = n;
                idx = 0;
            } else {
                break;
            }
        }
        out
    }

    /// 画面上の点 → 文字位置
    pub fn hit(&self, x: i32, y: i32) -> usize {
        let rows = self.visible_rows();
        let n = (((y as f32 - self.ed_top()).max(0.0)) / self.g.lh) as usize;
        let Some(r) = rows.get(n).or(rows.last()) else {
            return 0;
        };
        let text = self.row_str(r.line, r.range, false);
        let (mut trailing, mut inside) = (windows::core::BOOL(0), windows::core::BOOL(0));
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        unsafe {
            let _ = self.layout(&text).HitTestPoint(
                (x as f32 - self.gutter().1).max(0.0),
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
        let mut col = r.range.0 + chars;
        if !r.last {
            col = col.min(r.range.1.saturating_sub(1).max(r.range.0)); // 折り返し行の右側は、その行の末尾に置く
        }
        self.doc().lc_to_pos(r.line, col)
    }

    /// 論理行 `line` の先頭の表示行で、x 座標(本文の左端が 0)に最も近い桁。矩形選択用。
    pub fn col_at_x(&self, line: usize, x: f32) -> usize {
        let range = self.rows(line)[0];
        let text = self.row_str(line, range, false);
        let (mut trailing, mut inside) = (windows::core::BOOL(0), windows::core::BOOL(0));
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        unsafe {
            let _ = self.layout(&text).HitTestPoint(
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
        range.0 + chars
    }

    // ---- 移動・スクロール ----
    /// カーソルを表示行で `delta` 行動かす(↑↓・PageUp/Down)。同じ x 位置に寄せる。
    pub fn move_visual(&mut self, delta: isize, extend: bool) {
        let (line, idx, col) = self.locate(self.doc().caret);
        let x = self.x_in_row(line, idx, col, false);
        let (l2, i2) = self.step_rows(line, idx, delta);
        if (l2, i2) == (line, idx) {
            // 端: 先頭/末尾へ寄せる
            let p = if delta < 0 { 0 } else { self.doc().len_chars() };
            self.doc_mut().move_to(p, extend);
            return;
        }
        let rows = self.rows(l2);
        let range = rows[i2];
        let text = self.row_str(l2, range, false);
        let (mut trailing, mut inside) = (windows::core::BOOL(0), windows::core::BOOL(0));
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        unsafe {
            let _ = self
                .layout(&text)
                .HitTestPoint(x, 0.0, &mut trailing, &mut inside, &mut m);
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
        let mut col2 = range.0 + chars;
        if i2 + 1 < rows.len() {
            col2 = col2.min(range.1.saturating_sub(1).max(range.0));
        }
        let p = self.doc().lc_to_pos(l2, col2);
        self.doc_mut().move_to(p, extend);
    }

    /// 表示行で `delta` 行スクロール(ホイール)
    pub fn scroll_by(&mut self, delta: isize) {
        let (t, s) = (self.doc().top, self.doc().top_sub);
        let (l, i) = self.step_rows(t, s, delta);
        let d = self.doc_mut();
        d.top = l;
        d.top_sub = i;
        self.split_sync_delta(delta);
        self.invalidate();
    }

    /// カーソルが見えるようスクロールし、IME 候補窓を移し、再描画する
    pub fn reveal(&mut self) {
        if self.g.rt.is_none() {
            self.invalidate();
            return;
        }
        // 折りたたみの中へカーソルが入ったら解除する(移動・検索・編集で隠れた行へ行った場合)
        let cp = self.doc().caret;
        self.doc_mut().unfold_containing(cp);
        let page = self.page_lines() as isize;
        let (line, idx, col) = self.locate(self.doc().caret);
        let (tl, ti) = (self.doc().top, self.doc().top_sub);
        if (line, idx) < (tl, ti) {
            let d = self.doc_mut();
            d.top = line;
            d.top_sub = idx;
        } else {
            let bottom = self.step_rows(tl, ti, page - 1);
            if (line, idx) > bottom {
                let (l, i) = self.step_rows(line, idx, -(page - 1));
                let d = self.doc_mut();
                d.top = l;
                d.top_sub = i;
            }
        }
        let top_delta = self.doc().top as isize - tl as isize;
        if top_delta != 0 {
            self.split_sync_delta(top_delta);
        }
        // 横スクロール(折り返しなしのときだけ)
        if self.wrap_px().is_none() {
            let d = self.doc_mut();
            if col < d.left {
                d.left = col.saturating_sub(20);
            }
            if col > d.left + MAX_DRAW_COLS {
                d.left = col - 40;
            }
        } else {
            self.doc_mut().left = 0;
        }
        self.place_ime();
        self.invalidate();
    }

    /// IME の候補窓をカーソル直下へ(未確定文字は自前描画)
    pub fn place_ime(&self) {
        if self.find.focus != crate::find::Focus::Editor {
            self.place_ime_field();
            return;
        }
        if self.g.rt.is_none() {
            return;
        }
        let (line, idx, col) = self.locate(self.doc().caret);
        let Some(r) = self
            .visible_rows()
            .into_iter()
            .find(|r| r.line == line && r.idx == idx)
        else {
            return;
        };
        let x = self.gutter().1 + self.x_in_row(line, idx, col, true);
        let y = r.y + self.g.lh;
        unsafe {
            let ctx = ImmGetContext(self.hwnd);
            if !ctx.is_invalid() {
                let cf = CANDIDATEFORM {
                    dwIndex: 0,
                    dwStyle: CFS_CANDIDATEPOS,
                    ptCurrentPos: POINT {
                        x: x as i32,
                        y: y as i32,
                    },
                    rcArea: RECT::default(),
                };
                let _ = ImmSetCandidateWindow(ctx, &cf);
                let _ = ImmReleaseContext(self.hwnd, ctx);
            }
        }
    }
}

impl App {
    /// 合字(liga / clig / calt)を無効にする。字形が変わるだけで文字数・位置の対応は変わらない
    pub fn no_ligatures(&self, layout: &IDWriteTextLayout, len: u32) {
        unsafe {
            let Ok(t) = self.g.dw.as_ref().unwrap().CreateTypography() else {
                return;
            };
            for tag in [
                DWRITE_FONT_FEATURE_TAG_STANDARD_LIGATURES,
                DWRITE_FONT_FEATURE_TAG_CONTEXTUAL_LIGATURES,
                DWRITE_FONT_FEATURE_TAG_CONTEXTUAL_ALTERNATES,
            ] {
                let _ = t.AddFontFeature(DWRITE_FONT_FEATURE {
                    nameTag: tag,
                    parameter: 0,
                });
            }
            let _ = layout.SetTypography(
                &t,
                DWRITE_TEXT_RANGE {
                    startPosition: 0,
                    length: len,
                },
            );
        }
    }
}
