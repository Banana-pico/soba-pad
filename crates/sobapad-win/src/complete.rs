//! 単語補完。入力中の語の先頭(2 文字以上)に合う語を、開いている文書から集めて候補に出す。
//! ↑↓で選び、Tab / Enter で確定、Esc で閉じる。文書・版・カーソルが変わったら無効(描画も操作もしない)。

use std::collections::HashMap;

use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;

use crate::app::App;
use crate::gfx::{Pal, rgb};

/// 候補の最大数・走査する文字数の上限(大きなファイルでも入力が重くならないように)
const MAX_ITEMS: usize = 8;
const SCAN_CHARS: usize = 400_000;
const MIN_PREFIX: usize = 2;

pub struct Assist {
    pub items: Vec<String>,
    pub sel: usize,
    pub prefix_len: usize,
    doc_id: u32,
    rev: u64,
    caret: usize,
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// `text` から `prefix` で始まる語を、出現回数の多い順(同数なら辞書順)に最大 `MAX_ITEMS` 件。
/// 入力中の語そのもの(= prefix と同じ)は除く。
pub fn candidates(text: &str, prefix: &str) -> Vec<String> {
    let mut count: HashMap<&str, usize> = HashMap::new();
    for w in text.split(|c: char| !is_word(c)) {
        if w.len() > prefix.len() && w.starts_with(prefix) {
            *count.entry(w).or_default() += 1;
        }
    }
    let mut v: Vec<_> = count.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    v.into_iter()
        .take(MAX_ITEMS)
        .map(|(w, _)| w.to_string())
        .collect()
}

impl App {
    /// 文字を入力したあとに呼ぶ。候補があれば表示、なければ閉じる
    pub fn update_assist(&mut self) {
        self.assist = None;
        let plain = self.doc().lang_name() == crate::lang::PLAIN;
        if !crate::pair::enabled(&self.settings.complete_mode, plain) {
            return;
        }
        let d = self.doc();
        if d.has_multi() || d.anchor != d.caret {
            return;
        }
        let mut start = d.caret;
        while start > 0 && is_word(d.rope.char(start - 1)) {
            start -= 1;
        }
        let prefix_len = d.caret - start;
        if prefix_len < MIN_PREFIX {
            return;
        }
        let prefix = d.rope.slice(start..d.caret).to_string();
        let total = d.len_chars();
        let (a, b) = (
            d.caret.saturating_sub(SCAN_CHARS / 2),
            (d.caret + SCAN_CHARS / 2).min(total),
        );
        let items = candidates(&d.rope.slice(a..b).to_string(), &prefix);
        if items.is_empty() {
            return;
        }
        self.assist = Some(Assist {
            items,
            sel: 0,
            prefix_len,
            doc_id: d.id,
            rev: d.rev,
            caret: d.caret,
        });
    }

    fn assist_valid(&self) -> bool {
        let d = self.doc();
        self.assist
            .as_ref()
            .is_some_and(|a| a.doc_id == d.id && a.rev == d.rev && a.caret == d.caret)
    }

    /// 補完表示中のキー処理。処理したら true。それ以外のキーは閉じて通常処理へ
    pub fn assist_key(&mut self, vk: u16) -> bool {
        use windows::Win32::UI::Input::KeyboardAndMouse::*;
        if self.assist.is_none() {
            return false;
        }
        if !self.assist_valid() {
            self.assist = None;
            return false;
        }
        let k = VIRTUAL_KEY(vk);
        // 修飾キーだけの押下では閉じない
        if matches!(k, VK_SHIFT | VK_CONTROL | VK_MENU) {
            return false;
        }
        let a = self.assist.as_mut().unwrap();
        match k {
            VK_DOWN | VK_UP => {
                let n = a.items.len();
                a.sel = if k == VK_DOWN {
                    (a.sel + 1) % n
                } else {
                    (a.sel + n - 1) % n
                };
                self.invalidate();
                true
            }
            VK_TAB | VK_RETURN => {
                let a = self.assist.take().unwrap();
                let c = self.doc().caret;
                let word = a.items[a.sel].clone();
                self.doc_mut()
                    .apply_group(vec![(c - a.prefix_len, c, word, true)]);
                self.reveal();
                self.invalidate();
                true
            }
            VK_ESCAPE => {
                self.assist = None;
                self.invalidate();
                true
            }
            _ => {
                self.assist = None;
                self.invalidate();
                false
            }
        }
    }

    pub fn draw_assist(&self, rt: &ID2D1HwndRenderTarget, p: &Pal) {
        let Some(a) = self.assist.as_ref().filter(|_| self.assist_valid()) else {
            return;
        };
        if self.find.focus != crate::find::Focus::Editor || self.g.rt.is_none() {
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
        let sc = self.g.scale;
        let row_h = 24.0 * sc;
        let w = a
            .items
            .iter()
            .map(|s| self.ui_width(s))
            .fold(0.0f32, f32::max)
            + 24.0 * sc;
        let h = row_h * a.items.len() as f32 + 8.0 * sc;
        let (cw, ch) = (self.client_width(), self.client_height());
        let x = (self.gutter().1 + self.x_in_row(line, idx, col - a.prefix_len.min(col), false))
            .min(cw - w - 4.0 * sc)
            .max(4.0 * sc);
        let below = r.y + self.g.lh;
        let y = if below + h > ch { r.y - h } else { below };
        unsafe {
            let br = |c: u32, a: f32| rt.CreateSolidColorBrush(&rgb(c, a), None).unwrap();
            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: x,
                    top: y,
                    right: x + w,
                    bottom: y + h,
                },
                radiusX: 4.0 * sc,
                radiusY: 4.0 * sc,
            };
            rt.FillRoundedRectangle(&rr, &br(p.surface, 1.0));
            rt.DrawRoundedRectangle(&rr, &br(p.border, 1.0), 1.0, None);
            for (i, s) in a.items.iter().enumerate() {
                let top = y + 4.0 * sc + row_h * i as f32;
                if i == a.sel {
                    rt.FillRectangle(
                        &D2D_RECT_F {
                            left: x + 3.0 * sc,
                            top,
                            right: x + w - 3.0 * sc,
                            bottom: top + row_h,
                        },
                        &br(p.accent, 0.25),
                    );
                }
                self.ui_text(rt, s, x + 12.0 * sc, top + row_h / 2.0, &br(p.text, 1.0));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidates_are_ranked_by_frequency_and_exclude_the_prefix_itself() {
        let t = "foo_bar foo_baz foo_bar fo foo_bar foo_baz";
        assert_eq!(candidates(t, "fo"), ["foo_bar", "foo_baz"]);
        assert!(candidates(t, "foo_bar").is_empty());
        assert_eq!(
            candidates("日本語 日本人 日本語", "日本"),
            ["日本語", "日本人"]
        );
    }
}
