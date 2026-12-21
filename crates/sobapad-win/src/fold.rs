//! 折りたたみ(インデント基準)。構文木のない文書(メモ・ログ・インデントで階層を表した文書)でも折りたためる。
//! 現行の src/indent-fold.ts と同じ規則。折りたたみ範囲は本文中の文字位置
//! (開始 = 見出し行の末尾、終了 = 最後の隠れる行の末尾)で持ち、編集に追従する。

use crate::doc::Doc;

/// 1 回の判定で先読みする最大行数(巨大ファイルでガター描画が重くならないように)
const MAX_SCAN: usize = 5000;
/// 「すべて折りたたむ」で調べる最大行数
const FOLD_ALL_MAX_LINES: usize = 200_000;

impl Doc {
    /// 行頭の空白の幅。タブは 4、全角空白は 2 として数える
    fn indent_of(&self, line: usize) -> usize {
        let mut w = 0;
        for c in self.rope.line(line).chars() {
            match c {
                ' ' => w += 1,
                '\t' => w += 4,
                '\u{3000}' => w += 2,
                _ => break,
            }
        }
        w
    }

    fn is_blank(&self, line: usize) -> bool {
        self.rope.line(line).chars().all(char::is_whitespace)
    }

    /// その行を見出しにして折りたためる範囲 (開始, 終了)。続くインデントの深い行がなければ None。
    pub fn fold_range(&self, line: usize) -> Option<(usize, usize)> {
        if line >= self.line_count() || self.is_blank(line) {
            return None;
        }
        // 構文木があれば、それを優先する(ブロック・関数・見出しの節など)
        if let Some(e) = self
            .syntax
            .as_ref()
            .and_then(|s| s.fold_end_line(&self.rope, line))
        {
            return Some((
                self.rope.line_to_char(line) + self.line_len(line),
                self.rope.line_to_char(e) + self.line_len(e),
            ));
        }
        let base = self.indent_of(line);
        let end = (line + MAX_SCAN).min(self.line_count() - 1);
        let mut last = None;
        for n in line + 1..=end {
            if self.is_blank(n) {
                continue;
            }
            if self.indent_of(n) > base {
                last = Some(n);
            } else {
                break;
            }
        }
        last.map(|l| {
            (
                self.rope.line_to_char(line) + self.line_len(line),
                self.rope.line_to_char(l) + self.line_len(l),
            )
        })
    }

    fn line_of(&self, pos: usize) -> usize {
        self.rope.char_to_line(pos.min(self.len_chars()))
    }

    /// 隠れている行の範囲(行番号、両端を含む)を作り直す。入れ子や重なりは併合する。
    pub fn refresh_hidden(&mut self) {
        let mut ranges: Vec<(usize, usize)> = self
            .folds
            .iter()
            .map(|&(f, t)| (self.line_of(f) + 1, self.line_of(t)))
            .filter(|(a, b)| a <= b)
            .collect();
        ranges.sort_unstable();
        let mut merged: Vec<(usize, usize)> = Vec::new();
        for (a, b) in ranges {
            match merged.last_mut() {
                Some(last) if a <= last.1 + 1 => last.1 = last.1.max(b),
                _ => merged.push((a, b)),
            }
        }
        self.hidden = merged;
    }

    fn hidden_range(&self, line: usize) -> Option<(usize, usize)> {
        self.hidden
            .binary_search_by(|&(a, b)| {
                if b < line {
                    std::cmp::Ordering::Less
                } else if a > line {
                    std::cmp::Ordering::Greater
                } else {
                    std::cmp::Ordering::Equal
                }
            })
            .ok()
            .map(|i| self.hidden[i])
    }

    pub fn is_hidden(&self, line: usize) -> bool {
        self.hidden_range(line).is_some()
    }

    /// 次に表示される行(折りたたまれた行は飛ばす)。最後の行なら None。
    pub fn next_visible(&self, line: usize) -> Option<usize> {
        let mut l = line + 1;
        if let Some((_, b)) = self.hidden_range(l) {
            l = b + 1;
        }
        (l < self.line_count()).then_some(l)
    }

    /// 前に表示される行。先頭なら None。
    pub fn prev_visible(&self, line: usize) -> Option<usize> {
        let l = line.checked_sub(1)?;
        Some(self.hidden_range(l).map(|(a, _)| a - 1).unwrap_or(l))
    }

    /// 行が隠れていれば、それを隠している見出し行へ寄せる(画面の先頭行の補正用)
    pub fn visible_at_or_before(&self, line: usize) -> usize {
        self.hidden_range(line).map(|(a, _)| a - 1).unwrap_or(line)
    }

    /// その行が折りたたまれた見出しか
    pub fn is_fold_header(&self, line: usize) -> bool {
        self.folds
            .iter()
            .any(|&(f, t)| self.line_of(f) == line && self.line_of(t) > line)
    }

    pub fn fold_line(&mut self, line: usize) -> bool {
        let Some(r) = self.fold_range(line) else {
            return false;
        };
        if !self.folds.contains(&r) {
            self.folds.push(r);
            self.folds.sort_unstable();
            self.refresh_hidden();
        }
        true
    }

    pub fn unfold_line(&mut self, line: usize) {
        let before = self.folds.len();
        let keep: Vec<(usize, usize)> = self
            .folds
            .iter()
            .copied()
            .filter(|&(f, _)| self.line_of(f) != line)
            .collect();
        self.folds = keep;
        if self.folds.len() != before {
            self.refresh_hidden();
        }
    }

    /// 見出し行ならトグル(折りたたみ/解除)。折りたためない行では何もしない。
    pub fn toggle_fold(&mut self, line: usize) {
        if self.is_fold_header(line) {
            self.unfold_line(line);
        } else {
            self.fold_line(line);
        }
    }

    /// Ctrl+Shift+[ : カーソルのある行、またはそれを囲む最も内側の範囲を折りたたむ。
    /// カーソルが隠れる範囲に入っていたら、見出し行の末尾へ移す。
    pub fn fold_caret(&mut self) {
        let cl = self.pos_to_lc(self.caret).0;
        for l in (cl.saturating_sub(MAX_SCAN)..=cl).rev() {
            let Some((f, t)) = self.fold_range(l) else {
                continue;
            };
            if l != cl && self.line_of(t) < cl {
                continue;
            }
            if self.fold_line(l) && self.caret > f {
                self.caret = f;
                self.anchor = f;
                self.extra.clear();
            }
            break;
        }
    }

    /// Ctrl+Shift+] : カーソルの行の折りたたみ(見出し、またはそれに含まれる範囲)を解除する
    pub fn unfold_caret(&mut self) {
        let cl = self.pos_to_lc(self.caret).0;
        self.unfold_covering(cl, true);
    }

    /// カーソルが折りたたみの中に入ったら解除する(移動・検索・編集で隠れた行へ行った場合)
    pub fn unfold_containing(&mut self, pos: usize) {
        let line = self.line_of(pos);
        if self.is_hidden(line) {
            self.unfold_covering(line, false);
        }
    }

    fn unfold_covering(&mut self, line: usize, include_header: bool) {
        let before = self.folds.len();
        let keep: Vec<(usize, usize)> = self
            .folds
            .iter()
            .copied()
            .filter(|&(f, t)| {
                let (h, e) = (self.line_of(f), self.line_of(t));
                !((include_header && h == line) || (h < line && line <= e))
            })
            .collect();
        self.folds = keep;
        if self.folds.len() != before {
            self.refresh_hidden();
        }
    }

    pub fn fold_all(&mut self) {
        let n = self.line_count().min(FOLD_ALL_MAX_LINES);
        let mut all: Vec<(usize, usize)> = (0..n).filter_map(|l| self.fold_range(l)).collect();
        all.sort_unstable();
        all.dedup();
        self.folds = all;
        self.refresh_hidden();
        if self.is_hidden(self.pos_to_lc(self.caret).0) {
            let h = self.visible_at_or_before(self.pos_to_lc(self.caret).0);
            let p = self.lc_to_pos(h, usize::MAX / 2);
            self.caret = p;
            self.anchor = p;
            self.extra.clear();
        }
    }

    pub fn unfold_all(&mut self) {
        if !self.folds.is_empty() {
            self.folds.clear();
            self.hidden.clear();
        }
    }

    /// 編集(`pos` から `removed` 文字を `inserted` 文字に)に折りたたみ範囲を追従させる。
    /// 隠れた範囲に触れる編集は、その折りたたみを解除する。
    pub fn fold_edit(&mut self, pos: usize, removed: usize, inserted: usize) {
        if self.folds.is_empty() {
            return;
        }
        let end = pos + removed;
        let shift = |p: usize| p + inserted - removed;
        let mut out = Vec::with_capacity(self.folds.len());
        for &(f, t) in &self.folds {
            if end <= f {
                out.push((shift(f), shift(t))); // 見出しより前、または見出し行の末尾までの編集
            } else if pos > t {
                out.push((f, t)); // 隠れた範囲より後ろ
            }
            // それ以外(隠れた範囲に触れる編集)は解除
        }
        self.folds = out;
        self.refresh_hidden();
    }
}

#[cfg(test)]
mod tests {
    use crate::doc::{Doc, default_meta};

    fn doc(text: &str) -> Doc {
        Doc::with_text(text, None, default_meta(), None)
    }

    const SAMPLE: &str = "root\n  a\n  b\n    b1\n\n  c\nnext\n";

    #[test]
    fn range_covers_deeper_indented_lines_and_skips_blanks() {
        let d = doc(SAMPLE);
        // "root" の行末(4)から、最後に深い行 "  c" の末尾まで
        let (f, t) = d.fold_range(0).unwrap();
        assert_eq!(f, 4);
        assert_eq!(d.rope.slice(t - 3..t).to_string(), "  c");
        assert!(d.fold_range(1).is_none()); // "  a" の次は同じ深さ
        assert!(d.fold_range(2).is_some()); // "  b" の下に "    b1"
        assert!(d.fold_range(4).is_none()); // 空行
        assert!(d.fold_range(6).is_none()); // 最後の行
    }

    #[test]
    fn folding_hides_lines_and_navigation_skips_them() {
        let mut d = doc(SAMPLE);
        assert!(d.fold_line(0));
        assert!(d.is_fold_header(0));
        assert!((1..=5).all(|l| d.is_hidden(l)));
        assert!(!d.is_hidden(6));
        assert_eq!(d.next_visible(0), Some(6));
        assert_eq!(d.prev_visible(6), Some(0));
        assert_eq!(d.visible_at_or_before(3), 0);
        d.unfold_line(0);
        assert!(!d.is_hidden(2));
        assert_eq!(d.next_visible(0), Some(1));
    }

    #[test]
    fn edits_shift_folds_and_edits_inside_unfold() {
        let mut d = doc(SAMPLE);
        d.fold_line(0);
        d.apply(0, 0, "XX\n", false); // 見出しより前に 1 行足す
        assert!(d.is_hidden(2) && d.is_hidden(6) && !d.is_hidden(7));
        d.apply(0, 3, "", false); // 戻す
        assert!(d.is_hidden(1));
        d.apply(7, 0, "Z", false); // 隠れた範囲の中を編集 → 解除
        assert!(d.folds.is_empty() && !d.is_hidden(1));
    }

    #[test]
    fn typing_at_the_end_of_the_header_keeps_the_fold() {
        let mut d = doc(SAMPLE);
        d.fold_line(0);
        d.apply(4, 0, "!", false); // 見出し行の末尾に追記
        assert!(d.is_fold_header(0));
        assert!(d.is_hidden(1));
    }

    #[test]
    fn fold_all_nests_and_unfold_caret_reveals() {
        let mut d = doc(SAMPLE);
        d.fold_all();
        assert!(d.is_hidden(1) && d.is_hidden(5)); // 外側が全体を隠す
        d.caret = 0;
        d.anchor = 0;
        d.unfold_caret(); // 外側だけ解除 → 内側("  b")は折りたたまれたまま
        assert!(!d.is_hidden(1) && !d.is_hidden(2) && d.is_hidden(3));
        d.unfold_all();
        assert!(d.hidden.is_empty());
    }

    #[test]
    fn fold_caret_moves_a_hidden_caret_to_the_header() {
        let mut d = doc(SAMPLE);
        d.caret = d.lc_to_pos(3, 2); // "    b1" の中
        d.anchor = d.caret;
        d.fold_caret(); // 最も内側の "  b" を折りたたむ
        assert!(d.is_fold_header(2));
        assert_eq!(d.pos_to_lc(d.caret).0, 2);
    }

    #[test]
    fn unfold_containing_reveals_when_the_caret_enters_a_fold() {
        let mut d = doc(SAMPLE);
        d.fold_line(0);
        let p = d.lc_to_pos(2, 1);
        d.unfold_containing(p);
        assert!(d.folds.is_empty());
    }
}
