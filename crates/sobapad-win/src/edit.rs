//! 編集コマンド(行の複製・削除・移動・結合、並べ替え、大文字小文字、文字種変換、コメント、インデント)。
//! すべて文書モデル上の操作で、元に戻す操作 1 回で全体が戻る。現行版の line-ops.ts と CodeMirror 標準コマンドに合わせる。

use crate::doc::{Doc, Sel};
use crate::multi::Replacement;
use crate::syntax::Lang;

impl Doc {
    fn line_start(&self, line: usize) -> usize {
        self.rope.line_to_char(line)
    }
    fn line_end(&self, line: usize) -> usize {
        self.line_start(line) + self.line_len(line)
    }

    /// 選択にかかる行(両端を含む)。複数行にまたがり、終端が行頭ちょうどなら、その行は含めない。
    fn lines_of(&self, s: Sel) -> (usize, usize) {
        let (a, b) = s.range();
        let (la, mut lb) = (self.pos_to_lc(a).0, self.pos_to_lc(b).0);
        if b > a && lb > la && b == self.line_start(lb) {
            lb -= 1;
        }
        (la, lb)
    }

    /// すべての選択がかかる行の範囲を、重なりを併合して文書順に返す
    fn line_ranges(&self) -> Vec<(usize, usize)> {
        let mut v: Vec<(usize, usize)> = self
            .sel_list()
            .iter()
            .map(|(s, _)| self.lines_of(*s))
            .collect();
        v.sort_unstable();
        let mut out: Vec<(usize, usize)> = Vec::new();
        for (a, b) in v {
            match out.last_mut() {
                Some(last) if a <= last.1 => last.1 = last.1.max(b),
                _ => out.push((a, b)),
            }
        }
        out
    }

    fn lines_text(&self, a: usize, b: usize) -> String {
        self.rope
            .slice(self.line_start(a)..self.line_end(b))
            .to_string()
    }

    // ---- 行の複製・削除・移動・結合 ----
    /// 行を複製する。`down` なら下へ(カーソルは複製側へ)、そうでなければ上へ複製を置く。
    pub fn duplicate_lines(&mut self, down: bool) {
        let ranges = self.line_ranges();
        let reps: Vec<Replacement> = ranges
            .iter()
            .map(|&(a, b)| {
                let text = self.lines_text(a, b);
                if down {
                    (
                        self.line_end(b),
                        self.line_end(b),
                        format!("\n{text}"),
                        false,
                    )
                } else {
                    (
                        self.line_start(a),
                        self.line_start(a),
                        format!("{text}\n"),
                        false,
                    )
                }
            })
            .collect();
        self.apply_group(reps);
    }

    /// 選択行を削除する(最後の行なら、その前の改行も)
    pub fn delete_lines(&mut self) {
        let n = self.line_count();
        let reps: Vec<Replacement> = self
            .line_ranges()
            .iter()
            .map(|&(a, b)| {
                if b + 1 < n {
                    (
                        self.line_start(a),
                        self.line_start(b + 1),
                        String::new(),
                        false,
                    )
                } else if a > 0 {
                    (
                        self.line_start(a) - 1,
                        self.len_chars(),
                        String::new(),
                        false,
                    )
                } else {
                    (0, self.len_chars(), String::new(), false)
                }
            })
            .collect();
        self.apply_group(reps);
    }

    /// Alt+↑/↓ は移動、Shift+Alt+↑/↓ は複製
    pub fn move_or_dup(&mut self, up: bool, dup: bool) {
        if dup {
            self.duplicate_lines(!up);
        } else {
            self.move_lines(up);
        }
    }

    /// 選択行を 1 行上/下へ動かす(選択も一緒に動く)。先頭/末尾では何もしない。
    pub fn move_lines(&mut self, up: bool) {
        self.collapse_to_primary();
        let (a, b) = self.lines_of(Sel {
            anchor: self.anchor,
            caret: self.caret,
        });
        if (up && a == 0) || (!up && b + 1 >= self.line_count()) {
            return;
        }
        let (lo, hi) = if up { (a - 1, b) } else { (a, b + 1) };
        let (start, end) = (self.line_start(lo), self.line_end(hi));
        let block = self.lines_text(a, b);
        let other = if up {
            self.lines_text(a - 1, a - 1)
        } else {
            self.lines_text(b + 1, b + 1)
        };
        let new = if up {
            format!("{block}\n{other}")
        } else {
            format!("{other}\n{block}")
        };
        // 選択は、動いた行の長さ + 改行 1 つ分だけずれる
        let shift = other.chars().count() + 1;
        let (anchor, caret) = (self.anchor, self.caret);
        self.apply(start, end - start, &new, true);
        let mv = |p: usize| if up { p - shift } else { p + shift };
        self.anchor = mv(anchor);
        self.caret = mv(caret);
    }

    /// 選択行(選択がなければ現在行と次の行)を 1 行に結合する。つなぎ目は先頭の空白を詰めて半角空白 1 つ
    pub fn join_lines(&mut self) {
        let n = self.line_count();
        let mut reps: Vec<Replacement> = Vec::new();
        for (a, mut b) in self.line_ranges() {
            if a == b {
                b = (a + 1).min(n - 1);
            }
            for l in a..b {
                let cur: String = self.rope.line(l).chars().take(self.line_len(l)).collect();
                let next: String = self
                    .rope
                    .line(l + 1)
                    .chars()
                    .take(self.line_len(l + 1))
                    .collect();
                let lead = next
                    .chars()
                    .take_while(|c| matches!(c, ' ' | '\t' | '\u{3000}'))
                    .count();
                let no_space = cur.is_empty()
                    || next.trim().is_empty()
                    || cur.ends_with([' ', '\t', '\u{3000}']);
                let from = self.line_end(l);
                reps.push((
                    from,
                    self.line_start(l + 1) + lead,
                    if no_space { String::new() } else { " ".into() },
                    false,
                ));
            }
        }
        if !reps.is_empty() {
            self.apply_group(reps);
        }
    }

    /// 選択にかかる行(選択が空なら文書全体)に変換を適用し、結果の範囲を選択する
    pub fn transform_lines(&mut self, f: fn(Vec<String>) -> Vec<String>) {
        let (sa, sb) = self.sel();
        let (from, to) = if sa == sb {
            (0, self.len_chars())
        } else {
            let (a, b) = self.lines_of(Sel {
                anchor: sa,
                caret: sb,
            });
            (self.line_start(a), self.line_end(b))
        };
        let before = self.rope.slice(from..to).to_string();
        let after = f(before.split('\n').map(str::to_string).collect()).join("\n");
        if after == before {
            return;
        }
        self.collapse_to_primary();
        self.apply(from, to - from, &after, true);
        self.anchor = from;
        self.caret = from + after.chars().count();
    }

    // ---- 大文字小文字・文字種変換 ----
    /// 選択(空ならカーソル位置の単語)を変換する。変換後の文字列を選択する。
    pub fn map_selection(&mut self, f: impl Fn(&str) -> String) {
        let mut reps: Vec<Replacement> = Vec::new();
        for (s, primary) in self.sel_list() {
            let (mut a, mut b) = s.range();
            if a == b {
                match self.word_at(a) {
                    Some(w) => (a, b) = w,
                    None => continue,
                }
            }
            reps.push((a, b, f(&self.rope.slice(a..b).to_string()), primary));
        }
        self.apply_group_with(reps, true);
    }

    /// 選択範囲(複数可)に変換を適用する。選択が空のときは文書全体(カーソルはそのまま)。
    pub fn convert_selection(&mut self, f: fn(&str) -> String) {
        if self
            .sel_list()
            .iter()
            .all(|(s, _)| s.range().0 == s.range().1)
        {
            let (caret, text) = (self.caret, self.rope.to_string());
            let after = f(&text);
            if after != text {
                self.collapse_to_primary();
                self.apply(0, self.len_chars(), &after, true);
                let p = caret.min(self.len_chars());
                self.caret = p;
                self.anchor = p;
            }
            return;
        }
        let reps: Vec<Replacement> = self
            .sel_list()
            .iter()
            .filter(|(s, _)| s.range().0 != s.range().1)
            .filter_map(|(s, p)| {
                let (a, b) = s.range();
                let before = self.rope.slice(a..b).to_string();
                let after = f(&before);
                (after != before).then_some((a, b, after, *p))
            })
            .collect();
        if !reps.is_empty() {
            self.apply_group_with(reps, true);
        }
    }

    // ---- コメント・インデント ----
    /// コメントの切り替え。行コメントのある言語は行頭に、ブロックコメントだけの言語は選択(なければ行)を囲む。
    pub fn toggle_comment(&mut self) {
        let custom = self.user_lang.as_ref().and_then(|u| u.line_comment.clone());
        let (open_s, close): (String, &'static str) = if let Some(c) = custom {
            (c, "")
        } else if let Some((o, cl)) = comment_tokens(self.syntax.as_ref().map(|s| s.lang)) {
            (o.to_string(), cl)
        } else {
            return;
        };
        let open = open_s.as_str();
        let mut reps: Vec<Replacement> = Vec::new();
        if close.is_empty() {
            for (a, b) in self.line_ranges() {
                let lines: Vec<usize> = (a..=b)
                    .filter(|&l| {
                        self.line_len(l) > 0
                            && !self
                                .rope
                                .line(l)
                                .chars()
                                .take(self.line_len(l))
                                .all(char::is_whitespace)
                    })
                    .collect();
                let indent = |l: usize| {
                    self.rope
                        .line(l)
                        .chars()
                        .take_while(|c| matches!(c, ' ' | '\t'))
                        .count()
                };
                let commented = |l: usize| {
                    self.rope
                        .slice(self.line_start(l) + indent(l)..self.line_end(l))
                        .to_string()
                        .starts_with(open)
                };
                if lines.iter().all(|&l| commented(l)) {
                    for &l in &lines {
                        let s = self.line_start(l) + indent(l);
                        let rest = self
                            .rope
                            .slice(s + open.chars().count()..self.line_end(l))
                            .to_string();
                        let extra = usize::from(rest.starts_with(' '));
                        reps.push((s, s + open.chars().count() + extra, String::new(), false));
                    }
                } else {
                    let min = lines.iter().map(|&l| indent(l)).min().unwrap_or(0);
                    for &l in &lines {
                        let s = self.line_start(l) + min;
                        reps.push((s, s, format!("{open} "), false));
                    }
                }
            }
        } else {
            for (s, p) in self.sel_list() {
                let (mut a, mut b) = s.range();
                if a == b {
                    let l = self.pos_to_lc(a).0;
                    a = self.line_start(l)
                        + self
                            .rope
                            .line(l)
                            .chars()
                            .take_while(|c| matches!(c, ' ' | '\t'))
                            .count();
                    b = self.line_end(l);
                    if a >= b {
                        continue;
                    }
                }
                let text = self.rope.slice(a..b).to_string();
                let new = match text.strip_prefix(open).and_then(|t| t.strip_suffix(close)) {
                    Some(inner) => {
                        let t = inner.strip_prefix(' ').unwrap_or(inner);
                        t.strip_suffix(' ').unwrap_or(t).to_string()
                    }
                    None => format!("{open} {text} {close}"),
                };
                reps.push((a, b, new, p));
            }
        }
        if !reps.is_empty() {
            self.apply_group_with(reps, false);
        }
    }

    /// インデントを増やす/減らす(選択行すべて。増やすときは空行を除く)
    pub fn indent(&mut self, more: bool) {
        let unit = self.indent_unit();
        let width = self.tab_size.clamp(1, 16) as usize;
        let mut reps: Vec<Replacement> = Vec::new();
        for (a, b) in self.line_ranges() {
            for l in a..=b {
                let s = self.line_start(l);
                if more {
                    if self.line_len(l) > 0 {
                        reps.push((s, s, unit.clone(), false));
                    }
                } else {
                    let first = self.rope.get_char(s);
                    let n = if first == Some('\t') {
                        1
                    } else {
                        self.rope
                            .line(l)
                            .chars()
                            .take(width)
                            .take_while(|c| *c == ' ')
                            .count()
                    };
                    if n > 0 {
                        reps.push((s, s + n, String::new(), false));
                    }
                }
            }
        }
        if !reps.is_empty() {
            self.apply_group_with(reps, false);
        }
    }

    /// 文書全体の行頭インデントをスペースまたはタブへ一括変換する(1 回の Undo で戻る)
    pub fn convert_indent(&mut self, to_spaces: bool) {
        let width = self.tab_size.clamp(1, 16) as usize;
        let mut reps: Vec<Replacement> = Vec::new();
        for l in 0..self.line_count() {
            let s = self.line_start(l);
            let lead: String = self
                .rope
                .line(l)
                .chars()
                .take_while(|c| matches!(c, ' ' | '\t'))
                .collect();
            if lead.is_empty() {
                continue;
            }
            let mut cols = 0usize;
            for c in lead.chars() {
                if c == '\t' {
                    cols += width - (cols % width);
                } else {
                    cols += 1;
                }
            }
            let new = if to_spaces {
                " ".repeat(cols)
            } else {
                format!("{}{}", "\t".repeat(cols / width), " ".repeat(cols % width))
            };
            if new != lead {
                reps.push((s, s + lead.chars().count(), new, false));
            }
        }
        self.insert_spaces = to_spaces;
        if !reps.is_empty() {
            self.apply_group_with(reps, false);
        }
    }
}

/// 言語のコメント記号 (開き, 閉じ)。閉じが空なら行コメント。コメントのない言語は None。
fn comment_tokens(lang: Option<Lang>) -> Option<(&'static str, &'static str)> {
    Some(match lang? {
        Lang::JavaScript
        | Lang::TypeScript
        | Lang::Tsx
        | Lang::Rust
        | Lang::Cpp
        | Lang::Arduino => ("//", ""),
        Lang::Python | Lang::Yaml | Lang::Toml | Lang::PowerShell | Lang::Bash => ("#", ""),
        Lang::Sql => ("--", ""),
        Lang::Html | Lang::Xml | Lang::Markdown => ("<!--", "-->"),
        Lang::Css => ("/*", "*/"),
        Lang::Json => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::default_meta;
    use crate::textconv;
    use std::path::PathBuf;

    fn doc(text: &str) -> Doc {
        Doc::with_text(text, None, default_meta(), None)
    }

    fn doc_at(text: &str, line: usize) -> Doc {
        let mut d = doc(text);
        let p = d.lc_to_pos(line, 0);
        d.caret = p;
        d.anchor = p;
        d
    }

    #[test]
    fn duplicate_delete_and_join_lines_are_one_undo_step_each() {
        let mut d = doc_at("a\nb\nc\n", 1);
        d.duplicate_lines(true);
        assert_eq!(d.rope.to_string(), "a\nb\nb\nc\n");
        d.do_undo();
        d.duplicate_lines(false);
        assert_eq!(d.rope.to_string(), "a\nb\nb\nc\n");
        let mut e = doc_at("a\nb\nc", 2);
        e.delete_lines(); // 最後の行は直前の改行ごと
        assert_eq!(e.rope.to_string(), "a\nb");
        let mut j = doc_at("a\n   b\nc\n", 0);
        j.join_lines();
        assert_eq!(j.rope.to_string(), "a b\nc\n");
        assert!(j.do_undo());
        assert_eq!(j.rope.to_string(), "a\n   b\nc\n");
    }

    #[test]
    fn moving_lines_carries_the_caret_and_stops_at_the_ends() {
        let mut d = doc_at("a\nb\nc\n", 1);
        d.move_lines(true);
        assert_eq!(d.rope.to_string(), "b\na\nc\n");
        assert_eq!(d.pos_to_lc(d.caret).0, 0);
        d.move_lines(true); // 先頭では何もしない
        assert_eq!(d.rope.to_string(), "b\na\nc\n");
        d.move_lines(false);
        d.move_lines(false);
        assert_eq!(d.rope.to_string(), "a\nc\nb\n");
        assert_eq!(d.pos_to_lc(d.caret).0, 2);
    }

    #[test]
    fn sorting_selected_lines_selects_the_result_and_whole_doc_when_no_selection() {
        let mut d = doc("file10\nfile2\nfile1\n");
        d.transform_lines(textconv::sort_asc);
        assert_eq!(d.rope.to_string(), "\nfile1\nfile2\nfile10"); // 末尾の空行も 1 行として並ぶ
        d.do_undo();
        assert_eq!(d.rope.to_string(), "file10\nfile2\nfile1\n");
    }

    #[test]
    fn case_conversion_uses_the_word_under_the_caret_and_multiple_selections() {
        let mut d = doc("hello world\n");
        d.caret = 2;
        d.anchor = 2;
        d.map_selection(|s| s.to_uppercase());
        assert_eq!(d.rope.to_string(), "HELLO world\n");
        assert_eq!(d.selected_text(), "HELLO");
    }

    #[test]
    fn kana_conversion_applies_to_the_selection_or_everything() {
        let mut d = doc("ｶﾀｶﾅ abc\n");
        d.convert_selection(textconv::half_kana_to_full);
        assert_eq!(d.rope.to_string(), "カタカナ abc\n");
        let mut s = doc("ひら ひら\n");
        s.anchor = 0;
        s.caret = 2;
        s.convert_selection(textconv::hira_to_kata);
        assert_eq!(s.rope.to_string(), "ヒラ ひら\n");
    }

    #[test]
    fn line_comments_toggle_at_the_minimum_indent_and_block_comments_wrap() {
        let mut d = Doc::with_text(
            "fn a() {\n    let x = 1;\n}\n",
            Some(PathBuf::from("a.rs")),
            default_meta(),
            None,
        );
        d.anchor = 0;
        d.caret = d.len_chars();
        d.toggle_comment();
        assert_eq!(d.rope.to_string(), "// fn a() {\n//     let x = 1;\n// }\n");
        d.toggle_comment();
        assert_eq!(d.rope.to_string(), "fn a() {\n    let x = 1;\n}\n");
        let mut h = Doc::with_text(
            "<p>hi</p>\n",
            Some(PathBuf::from("a.html")),
            default_meta(),
            None,
        );
        h.toggle_comment();
        assert_eq!(h.rope.to_string(), "<!-- <p>hi</p> -->\n");
        h.toggle_comment();
        assert_eq!(h.rope.to_string(), "<p>hi</p>\n");
        let mut plain = doc("x\n");
        plain.toggle_comment(); // 言語がなければ何もしない
        assert_eq!(plain.rope.to_string(), "x\n");
    }

    #[test]
    fn indent_adds_configured_spaces_skipping_blank_lines_and_removes() {
        let mut d = doc("a\n\n  b\n");
        d.tab_size = 2;
        d.insert_spaces = true;
        d.anchor = 0;
        d.caret = d.len_chars();
        d.indent(true);
        assert_eq!(d.rope.to_string(), "  a\n\n    b\n");
        d.indent(false);
        d.indent(false);
        assert_eq!(d.rope.to_string(), "a\n\nb\n");
    }

    #[test]
    fn indent_with_tabs_and_conversion() {
        let mut d = doc("    a\n\t\tb\n");
        d.tab_size = 4;
        d.insert_spaces = true;
        d.convert_indent(false);
        assert!(!d.insert_spaces);
        assert_eq!(d.rope.to_string(), "\ta\n\t\tb\n");
        d.convert_indent(true);
        assert!(d.insert_spaces);
        assert_eq!(d.rope.to_string(), "    a\n        b\n");
    }

    #[test]
    fn auto_detect_indent_distinguishes_tabs_and_space_widths() {
        let mut d2 = doc("fn main() {\n  let x = 1;\n  if x > 0 {\n    x\n  }\n}\n");
        d2.apply_indent_settings(4, true, true);
        assert!(d2.insert_spaces);
        assert_eq!(d2.tab_size, 2);

        let mut dt = doc("all:\n\techo hi\n\techo bye\n");
        dt.apply_indent_settings(4, true, true);
        assert!(!dt.insert_spaces);
    }
}
