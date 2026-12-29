//! 複数選択(複数カーソル・矩形選択)の操作。主選択は `Doc::caret/anchor`、残りは `Doc::extra`。
//! 編集はすべての選択に一括で適用し、元に戻す操作 1 回で全体を戻せる(1 つのグループとして記録)。

use crate::doc::{Doc, Edit, Sel};
use crate::search;

/// 1 回の一括編集の 1 件分: (開始, 終了, 置き換える文字列, 主選択か)
pub type Replacement = (usize, usize, String, bool);

/// 「すべて選択」系で上限とする一致数
const MAX_OCCURRENCES: usize = 10_000;

impl Doc {
    pub fn has_multi(&self) -> bool {
        !self.extra.is_empty()
    }

    /// 全選択を文書順に並べて返す。(選択, 主選択か)
    pub fn sel_list(&self) -> Vec<(Sel, bool)> {
        let mut v: Vec<(Sel, bool)> = std::iter::once((
            Sel {
                anchor: self.anchor,
                caret: self.caret,
            },
            true,
        ))
        .chain(self.extra.iter().map(|s| (*s, false)))
        .collect();
        v.sort_by_key(|(s, _)| s.range());
        v
    }

    /// 選択の一覧を正規化して設定する。重なる選択は 1 つに併合し、主選択がなければ先頭を主選択にする。
    pub fn set_sels(&mut self, mut list: Vec<(Sel, bool)>) {
        list.sort_by_key(|(s, _)| s.range());
        let mut out: Vec<(Sel, bool)> = Vec::new();
        for (s, primary) in list {
            if let Some((prev, prev_primary)) = out.last_mut() {
                let ((pa, pb), (a, b)) = (prev.range(), s.range());
                // 重なる、または空の選択(カーソル)が接している場合は併合する
                if a < pb || (a == pb && (a == b || pa == pb)) {
                    *prev = Sel {
                        anchor: pa.min(a),
                        caret: pb.max(b),
                    };
                    *prev_primary |= primary;
                    continue;
                }
            }
            out.push((s, primary));
        }
        let pi = out.iter().position(|(_, p)| *p).unwrap_or(0);
        self.anchor = out[pi].0.anchor;
        self.caret = out[pi].0.caret;
        self.extra = out
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != pi)
            .map(|(_, (s, _))| *s)
            .collect();
    }

    /// 追加の選択をすべて捨てて、主選択だけにする
    pub fn collapse_to_primary(&mut self) {
        self.extra.clear();
    }

    /// 文書順に並んだ互いに重ならない範囲を、後ろから順に置き換える(前の範囲の位置がずれない)。
    /// 結果は、各範囲の置換後の末尾にカーソルを置いた選択になる。元に戻す操作 1 回で全体が戻る。
    pub fn apply_group(&mut self, ranges: Vec<Replacement>) {
        self.apply_group_with(ranges, false);
    }

    /// `apply_group` の本体。`select` なら、置き換えた文字列そのものを選択する(大文字小文字・文字種変換用)。
    pub fn apply_group_with(&mut self, ranges: Vec<Replacement>, select: bool) {
        let mut edits: Vec<Edit> = Vec::new();
        for (s, e, t, _) in ranges.iter().rev() {
            if s == e && t.is_empty() {
                continue;
            }
            let start_line = self.rope.char_to_line((*s).min(self.rope.len_chars()));
            let removed = self.rope.slice(*s..*e).to_string();
            if let Some(sy) = self.syntax.as_mut() {
                sy.record_edit(&self.rope, *s, *e - *s, t);
            }
            if e > s {
                self.rope.remove(*s..*e);
            }
            if !t.is_empty() {
                self.rope.insert(*s, t);
            }
            self.fold_edit(*s, *e - *s, t.chars().count());
            self.bookmark_edit(start_line, &removed, t);
            edits.push(Edit {
                pos: *s,
                removed,
                inserted: t.clone(),
            });
        }
        // 新しいカーソル位置: 前の範囲の増減分だけ後ろへずれる
        let mut delta: isize = 0;
        let mut sels = Vec::new();
        for (s, e, t, primary) in &ranges {
            let n = t.chars().count();
            let pos = (*s as isize + delta) as usize + n;
            let start = (*s as isize + delta) as usize;
            sels.push((
                Sel {
                    anchor: if select { start } else { pos },
                    caret: pos,
                },
                *primary,
            ));
            delta += n as isize - (*e - *s) as isize;
        }
        if !edits.is_empty() {
            self.dirty = true;
            self.rev += 1;
            self.redo.clear();
            self.trim_undo();
            self.undo.push(edits);
        }
        self.set_sels(sels);
    }

    /// すべての選択を `texts` で置き換える。件数が合えば選択ごとに別の文字列(貼り付けの行配り)、合わなければ先頭を全員に。
    pub fn insert_each(&mut self, texts: &[String]) {
        let list = self.sel_list();
        let n = list.len();
        let ranges = list
            .iter()
            .enumerate()
            .map(|(i, (s, primary))| {
                let (a, b) = s.range();
                let t = if texts.len() == n {
                    &texts[i]
                } else {
                    &texts[0]
                };
                (a, b, t.clone(), *primary)
            })
            .collect();
        self.apply_group(ranges);
    }

    /// 複数選択時の BackSpace / Delete(選択があればそれを、なければ前/後ろの 1 文字を消す)
    pub fn backspace_multi(&mut self, forward: bool) {
        let len = self.len_chars();
        let mut ranges: Vec<Replacement> = Vec::new();
        for (s, primary) in self.sel_list() {
            let (a, b) = s.range();
            let (a, b) = if a != b {
                (a, b)
            } else if !forward {
                (a.saturating_sub(1), a)
            } else {
                (a, (a + 1).min(len))
            };
            // 隣のカーソルの削除範囲と重なったら併合する
            if let Some(prev) = ranges.last_mut()
                && a < prev.1
            {
                prev.1 = prev.1.max(b);
                prev.3 |= primary;
                continue;
            }
            ranges.push((a, b, String::new(), primary));
        }
        self.apply_group(ranges);
    }

    /// すべての選択の位置を `f` で動かす(`extend` なら起点は動かさず、範囲を伸ばす)
    pub fn move_all(&mut self, f: impl Fn(&Doc, usize) -> usize, extend: bool) {
        let list = self.sel_list();
        let moved = list
            .iter()
            .map(|(s, primary)| {
                let c = f(self, s.caret);
                (
                    Sel {
                        anchor: if extend { s.anchor } else { c },
                        caret: c,
                    },
                    *primary,
                )
            })
            .collect();
        self.set_sels(moved);
    }

    /// 各選択の真上/真下の行の同じ桁にカーソルを追加する。最後に追加したものを主選択にする。
    pub fn add_cursors_vertical(&mut self, up: bool) {
        let mut list: Vec<(Sel, bool)> = self
            .sel_list()
            .into_iter()
            .map(|(s, _)| (s, false))
            .collect();
        let mut added = Vec::new();
        for (s, _) in &list {
            let (line, col) = self.pos_to_lc(s.caret);
            let target = if up {
                line.checked_sub(1)
            } else {
                (line + 1 < self.line_count()).then_some(line + 1)
            };
            if let Some(l) = target {
                let p = self.lc_to_pos(l, col);
                added.push((
                    Sel {
                        anchor: p,
                        caret: p,
                    },
                    false,
                ));
            }
        }
        if let Some(last) = added.last_mut() {
            last.1 = true;
        } else if let Some(first) = list.first_mut() {
            first.1 = true;
        }
        list.extend(added);
        self.set_sels(list);
    }

    /// 矩形選択: (行, 開始桁, 終了桁) の一覧から、行ごとの選択を作る。最後の行を主選択にする。
    pub fn set_rect(&mut self, rows: &[(usize, usize, usize)]) {
        let n = rows.len();
        let list = rows
            .iter()
            .enumerate()
            .map(|(i, (line, c0, c1))| {
                (
                    Sel {
                        anchor: self.lc_to_pos(*line, *c0),
                        caret: self.lc_to_pos(*line, *c1),
                    },
                    i + 1 == n,
                )
            })
            .collect();
        self.set_sels(list);
    }

    /// Ctrl+クリック: その位置にカーソルを追加して主選択にする
    pub fn add_cursor_at(&mut self, pos: usize) {
        let mut list: Vec<(Sel, bool)> = self
            .sel_list()
            .into_iter()
            .map(|(s, _)| (s, false))
            .collect();
        list.push((
            Sel {
                anchor: pos,
                caret: pos,
            },
            true,
        ));
        self.set_sels(list);
    }

    /// `pos` を含む(または接する)単語の範囲。単語は英数字(日本語を含む)と `_`。
    pub fn word_at(&self, pos: usize) -> Option<(usize, usize)> {
        let (line, col) = self.pos_to_lc(pos);
        let text: Vec<char> = self
            .rope
            .line(line)
            .chars()
            .take(self.line_len(line))
            .collect();
        let is_word = |c: char| c.is_alphanumeric() || c == '_';
        let col = col.min(text.len());
        if !((col < text.len() && is_word(text[col])) || (col > 0 && is_word(text[col - 1]))) {
            return None;
        }
        let (mut a, mut b) = (col, col);
        while a > 0 && is_word(text[a - 1]) {
            a -= 1;
        }
        while b < text.len() && is_word(text[b]) {
            b += 1;
        }
        let base = self.rope.line_to_char(line);
        Some((base + a, base + b))
    }

    /// Ctrl+D: 選択がなければカーソルの下の単語を選ぶ。あれば、同じ文字列の次の出現を選択に加える。
    pub fn select_next_occurrence(&mut self) {
        let (a, b) = self.sel();
        if a == b {
            if let Some((s, e)) = self.word_at(a) {
                self.anchor = s;
                self.caret = e;
            }
            return;
        }
        let text = self.rope.slice(a..b).to_string();
        if text.contains('\n') {
            return;
        }
        let Ok(re) = search::build(&text, true, false, false) else {
            return;
        };
        let list = self.sel_list();
        let from = list.last().map(|(s, _)| s.range().1).unwrap_or(b);
        let Some((s, e)) = search::find_next(&self.rope, &re, from, true) else {
            return;
        };
        if list.iter().any(|(x, _)| x.range() == (s, e)) {
            return; // 一周した(すべて選択済み)
        }
        let mut next: Vec<(Sel, bool)> = list.into_iter().map(|(x, _)| (x, false)).collect();
        next.push((
            Sel {
                anchor: s,
                caret: e,
            },
            true,
        ));
        self.set_sels(next);
    }

    /// Ctrl+Shift+L: 選択(なければカーソルの下の単語)と同じ文字列をすべて選択する(最大 10,000 件)。
    pub fn select_all_occurrences(&mut self) {
        let (a, b) = self.sel();
        let (a, b) = if a == b {
            match self.word_at(a) {
                Some(r) => r,
                None => return,
            }
        } else {
            (a, b)
        };
        let text = self.rope.slice(a..b).to_string();
        if text.contains('\n') {
            return;
        }
        let Ok(re) = search::build(&text, true, false, false) else {
            return;
        };
        let mut found: Vec<(usize, usize)> = Vec::new();
        let mut pos = 0;
        while found.len() < MAX_OCCURRENCES {
            let Some((s, e)) = search::find_next(&self.rope, &re, pos, true) else {
                break;
            };
            if found.last().is_some_and(|l| s <= l.0) {
                break; // 回り込んだ
            }
            found.push((s, e));
            pos = e;
        }
        if found.is_empty() {
            return;
        }
        let main = found.iter().position(|f| *f == (a, b)).unwrap_or(0);
        let list = found
            .iter()
            .enumerate()
            .map(|(i, (s, e))| {
                (
                    Sel {
                        anchor: *s,
                        caret: *e,
                    },
                    i == main,
                )
            })
            .collect();
        self.set_sels(list);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::default_meta;

    fn doc(text: &str) -> Doc {
        Doc::with_text(text, None, default_meta(), None)
    }

    fn cursors(d: &Doc) -> Vec<usize> {
        d.sel_list().iter().map(|(s, _)| s.caret).collect()
    }

    #[test]
    fn typing_goes_to_every_cursor_and_undoes_in_one_step() {
        let mut d = doc("ab\ncd\nef\n");
        d.set_sels(vec![
            (
                Sel {
                    anchor: 0,
                    caret: 0,
                },
                true,
            ),
            (
                Sel {
                    anchor: 3,
                    caret: 3,
                },
                false,
            ),
            (
                Sel {
                    anchor: 6,
                    caret: 6,
                },
                false,
            ),
        ]);
        d.insert("X");
        assert_eq!(d.rope.to_string(), "Xab\nXcd\nXef\n");
        assert_eq!(cursors(&d), vec![1, 5, 9]);
        d.insert("Y");
        assert_eq!(d.rope.to_string(), "XYab\nXYcd\nXYef\n");
        assert!(d.do_undo());
        assert!(d.do_undo());
        assert_eq!(d.rope.to_string(), "ab\ncd\nef\n");
        assert!(d.do_redo());
        assert_eq!(d.rope.to_string(), "Xab\nXcd\nXef\n");
    }

    #[test]
    fn backspace_deletes_at_each_cursor_and_merges_adjacent() {
        let mut d = doc("abc\nabc\n");
        d.set_sels(vec![
            (
                Sel {
                    anchor: 2,
                    caret: 2,
                },
                true,
            ),
            (
                Sel {
                    anchor: 6,
                    caret: 6,
                },
                false,
            ),
        ]);
        d.backspace(false);
        assert_eq!(d.rope.to_string(), "ac\nac\n");
        // 隣り合ったカーソルは、削除範囲が重なっても壊れない
        let mut e = doc("abcd");
        e.set_sels(vec![
            (
                Sel {
                    anchor: 2,
                    caret: 2,
                },
                true,
            ),
            (
                Sel {
                    anchor: 3,
                    caret: 3,
                },
                false,
            ),
        ]);
        e.backspace(false);
        assert_eq!(e.rope.to_string(), "ad");
    }

    #[test]
    fn overlapping_selections_merge_and_same_position_cursors_merge() {
        let mut d = doc("abcdefgh");
        d.set_sels(vec![
            (
                Sel {
                    anchor: 1,
                    caret: 5,
                },
                true,
            ),
            (
                Sel {
                    anchor: 3,
                    caret: 7,
                },
                false,
            ),
            (
                Sel {
                    anchor: 7,
                    caret: 7,
                },
                false,
            ),
        ]);
        assert_eq!(d.sel_list().len(), 1);
        assert_eq!(d.sel(), (1, 7));
        d.set_sels(vec![
            (
                Sel {
                    anchor: 2,
                    caret: 2,
                },
                true,
            ),
            (
                Sel {
                    anchor: 2,
                    caret: 2,
                },
                false,
            ),
        ]);
        assert!(!d.has_multi());
    }

    #[test]
    fn vertical_cursors_keep_the_column_and_clip_to_short_lines() {
        let mut d = doc("abcdef\nab\nabcdef\n");
        d.caret = 4;
        d.anchor = 4;
        d.add_cursors_vertical(false);
        d.add_cursors_vertical(false);
        // 2 行目は短いので行末(桁 2)へ切り詰められ、3 行目は桁 2 になる(元の桁の記憶は未対応)
        assert_eq!(cursors(&d), vec![4, 9, 12]);
        let mut up = doc("a\nb\n");
        up.caret = 0;
        up.anchor = 0;
        up.add_cursors_vertical(true); // 先頭行より上は無い
        assert!(!up.has_multi());
    }

    #[test]
    fn ctrl_d_selects_word_then_adds_next_occurrences_and_stops_after_a_lap() {
        let mut d = doc("foo bar foo baz foo\n");
        d.caret = 1;
        d.anchor = 1;
        d.select_next_occurrence();
        assert_eq!(d.sel(), (0, 3));
        d.select_next_occurrence();
        d.select_next_occurrence();
        assert_eq!(d.sel_list().len(), 3);
        d.select_next_occurrence(); // 一周したら増えない
        assert_eq!(d.sel_list().len(), 3);
    }

    #[test]
    fn select_all_occurrences_then_replace_all_at_once() {
        let mut d = doc("x1 x2 y x3\n");
        d.caret = 1;
        d.anchor = 0;
        d.select_all_occurrences(); // 選択は "x"
        assert_eq!(d.sel_list().len(), 3);
        d.insert("Z");
        assert_eq!(d.rope.to_string(), "Z1 Z2 y Z3\n");
        d.do_undo();
        assert_eq!(d.rope.to_string(), "x1 x2 y x3\n");
    }

    #[test]
    fn rectangle_selection_makes_one_selection_per_line_and_paste_distributes_lines() {
        let mut d = doc("abcd\nefgh\nijkl\n");
        d.set_rect(&[(0, 1, 3), (1, 1, 3), (2, 1, 3)]);
        assert_eq!(d.sel_list().len(), 3);
        assert_eq!(d.selected_text(), "bc\nfg\njk");
        d.insert_each(&["1".to_string(), "2".to_string(), "3".to_string()]);
        assert_eq!(d.rope.to_string(), "a1d\ne2h\ni3l\n");
    }

    #[test]
    fn word_at_handles_japanese_and_boundaries() {
        let d = doc("日本語 test_1 end\n");
        assert_eq!(d.word_at(1), Some((0, 3)));
        assert_eq!(d.word_at(3), Some((0, 3))); // 語の直後
        assert_eq!(d.word_at(5), Some((4, 10)));
        let s = doc("  \n");
        assert_eq!(s.word_at(1), None);
    }
}
