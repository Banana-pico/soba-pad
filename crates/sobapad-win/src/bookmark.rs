//! ブックマーク行(Ctrl+F2 でトグル、F2 / Shift+F2 で前後移動)。
//! 検索に一致した行を一括ブックマークし、ブックマーク行の抽出(新規タブ)・削除・非ブックマーク行の削除ができる。

use regex::Regex;

use crate::app::App;
use crate::doc::Doc;
use crate::search;

impl Doc {
    /// 指定行(0 始まり)のブックマークをトグルする
    pub fn toggle_bookmark(&mut self, line: usize) -> bool {
        if line >= self.line_count() {
            return false;
        }
        if self.bookmarks.contains(&line) {
            self.bookmarks.remove(&line);
            false
        } else {
            self.bookmarks.insert(line);
            true
        }
    }

    pub fn is_bookmarked(&self, line: usize) -> bool {
        self.bookmarks.contains(&line)
    }

    pub fn clear_bookmarks(&mut self) {
        self.bookmarks.clear();
    }

    /// 編集(`start_line` から `removed` を `inserted` に置換)に合わせてブックマーク行番号をシフトする
    pub fn bookmark_edit(&mut self, start_line: usize, removed: &str, inserted: &str) {
        if self.bookmarks.is_empty() {
            return;
        }
        let rem_nl = removed.bytes().filter(|&b| b == b'\n').count();
        let ins_nl = inserted.bytes().filter(|&b| b == b'\n').count();
        if rem_nl == 0 && ins_nl == 0 {
            return;
        }
        let mut next = std::collections::BTreeSet::new();
        for &l in &self.bookmarks {
            if l <= start_line {
                next.insert(l);
            } else if l > start_line + rem_nl {
                next.insert(l - rem_nl + ins_nl);
            }
        }
        self.bookmarks = next;
    }

    /// 現在行から次(`forward=true`)または前(`forward=false`)のブックマーク行を返す(端で回り込む)
    pub fn next_bookmark(&self, cur_line: usize, forward: bool) -> Option<usize> {
        let max = self.line_count();
        if self.bookmarks.is_empty() || max == 0 {
            return None;
        }
        if forward {
            self.bookmarks
                .range((cur_line + 1)..max)
                .next()
                .or_else(|| self.bookmarks.iter().next())
                .copied()
                .filter(|&l| l < max)
        } else {
            self.bookmarks
                .range(0..cur_line)
                .next_back()
                .or_else(|| self.bookmarks.iter().next_back())
                .copied()
                .filter(|&l| l < max)
        }
    }

    /// 検索パターンに一致する行をすべてブックマークし、新しく印を付けた件数を返す
    pub fn bookmark_matching(&mut self, re: &Regex) -> usize {
        let mut added = 0;
        for line in 0..self.line_count() {
            let text = search::line_text(&self.rope, line);
            if re.is_match(&text) && self.bookmarks.insert(line) {
                added += 1;
            }
        }
        added
    }

    /// ブックマークされた行だけを抽出して返す
    pub fn extract_bookmarked_lines(&self) -> Option<String> {
        let max = self.line_count();
        let lines: Vec<String> = self
            .bookmarks
            .iter()
            .copied()
            .filter(|&l| l < max)
            .map(|l| search::line_text(&self.rope, l))
            .collect();
        if lines.is_empty() {
            None
        } else {
            Some(lines.join("\n"))
        }
    }

    /// `remove_bookmarked == true` ならブックマーク行を削除、false なら非ブックマーク行を削除する。
    /// 削除した行数を返す(1 回の Undo で元に戻る)。
    pub fn delete_lines_by_bookmark(&mut self, remove_bookmarked: bool) -> usize {
        let n = self.line_count();
        if self.bookmarks.is_empty() || n == 0 {
            return 0;
        }
        let mut kept: Vec<String> = Vec::new();
        let mut removed = 0usize;
        for l in 0..n {
            let marked = self.bookmarks.contains(&l);
            if marked == remove_bookmarked {
                removed += 1;
            } else {
                kept.push(search::line_text(&self.rope, l));
            }
        }
        if removed == 0 {
            return 0;
        }
        let had_trailing_nl =
            self.rope.len_chars() > 0 && self.rope.char(self.rope.len_chars() - 1) == '\n';
        let mut new_text = kept.join("\n");
        if had_trailing_nl && !new_text.is_empty() {
            new_text.push('\n');
        }
        let len = self.len_chars();
        self.apply(0, len, &new_text, true);
        self.bookmarks.clear();
        removed
    }
}

impl App {
    pub fn toggle_bookmark(&mut self) {
        let line = self.doc().pos_to_lc(self.doc().caret).0;
        self.doc_mut().toggle_bookmark(line);
        self.invalidate();
    }

    pub fn jump_bookmark(&mut self, forward: bool) {
        let cur = self.doc().pos_to_lc(self.doc().caret).0;
        match self.doc().next_bookmark(cur, forward) {
            Some(line) => self.goto_line_col(line, 0),
            None => self.flash("ブックマークがありません (Ctrl+F2 で追加)"),
        }
    }

    pub fn clear_bookmarks(&mut self) {
        self.doc_mut().clear_bookmarks();
        self.flash("ブックマークをすべて解除しました");
        self.invalidate();
    }

    pub fn bookmark_search_matches(&mut self) {
        let Some(re) = self.find.re.clone() else {
            self.flash("先に Ctrl+F で検索語を入力してください");
            return;
        };
        let n = self.doc_mut().bookmark_matching(&re);
        self.flash(&format!("{n} 行をブックマークしました"));
        self.invalidate();
    }

    pub fn extract_bookmarked_to_tab(&mut self) {
        let Some(text) = self.doc().extract_bookmarked_lines() else {
            self.flash("ブックマークされた行がありません");
            return;
        };
        let meta = self.doc().meta.clone();
        let mut d = Doc::with_text(&text, None, meta, None);
        d.dirty = true;
        self.docs.push(d);
        self.switch(self.docs.len() - 1);
        self.flash("ブックマーク行を新しいタブへ抽出しました");
    }

    pub fn delete_bookmarked_lines(&mut self, remove_bookmarked: bool) {
        if self.reject_if_readonly() {
            return;
        }
        let n = self.doc_mut().delete_lines_by_bookmark(remove_bookmarked);
        if n == 0 {
            self.flash("対象の行がありません");
        } else {
            let msg = if remove_bookmarked {
                format!("ブックマーク行 {n} 行を削除しました")
            } else {
                format!("ブックマーク以外の {n} 行を削除しました")
            };
            self.flash(&msg);
            self.reveal();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::default_meta;

    #[test]
    fn bookmark_toggle_jump_and_extract_work() {
        let mut d = Doc::with_text("alpha\nbeta\ngamma\ndelta\n", None, default_meta(), None);
        assert!(d.toggle_bookmark(1));
        assert!(d.toggle_bookmark(3));
        assert_eq!(d.next_bookmark(0, true), Some(1));
        assert_eq!(d.next_bookmark(1, true), Some(3));
        assert_eq!(d.next_bookmark(3, true), Some(1)); // wrap
        assert_eq!(d.next_bookmark(1, false), Some(3)); // wrap backward
        assert_eq!(d.extract_bookmarked_lines().as_deref(), Some("beta\ndelta"));
    }

    #[test]
    fn bookmark_matching_and_delete_unbookmarked_filters_log() {
        let mut d = Doc::with_text(
            "INFO ok\nERROR fail1\nINFO ok2\nERROR fail2\n",
            None,
            default_meta(),
            None,
        );
        let re = search::build("ERROR", true, false, false).unwrap();
        assert_eq!(d.bookmark_matching(&re), 2);
        let removed = d.delete_lines_by_bookmark(false);
        assert!(removed >= 2);
        assert_eq!(d.rope.to_string(), "ERROR fail1\nERROR fail2\n");
    }

    #[test]
    fn bookmarks_shift_on_line_insert_and_delete() {
        let mut d = Doc::with_text("a\nb\nc\nd\n", None, default_meta(), None);
        d.toggle_bookmark(2); // "c"
        // 行 0 の末尾に 2 行挿入 → "c" は行 4 へ移動
        d.apply(1, 0, "\nx\ny", true);
        assert!(d.is_bookmarked(4));
        assert!(!d.is_bookmarked(2));
        // 先頭 1 行("a\n")を削除 → "c" は行 3 へ戻る
        d.apply(0, 2, "", true);
        assert!(d.is_bookmarked(3));
    }
}
