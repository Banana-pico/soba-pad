//! 文書内の検索・置換(ウィンドウ非依存)。ロープを行ごとに調べるので、巨大な文書でも本文全体を複製しない。
//! 照合は 1 行の範囲内(改行をまたぐパターンは扱わない)。

use regex::{NoExpand, Regex, RegexBuilder};
use ropey::Rope;

/// 検索パターンを作る。通常検索は文字列として扱い、単語単位なら `\b` で囲む。
/// 空文字列に一致するパターン(`a*` など)は、置換が暴走するので受け付けない。
pub fn build(
    query: &str,
    case_sensitive: bool,
    whole_word: bool,
    use_regex: bool,
) -> Result<Regex, String> {
    if query.is_empty() {
        return Err("検索語が空です".into());
    }
    let mut pat = if use_regex {
        query.to_string()
    } else {
        regex::escape(query)
    };
    if whole_word {
        pat = format!(r"\b(?:{pat})\b");
    }
    let re = RegexBuilder::new(&pat)
        .case_insensitive(!case_sensitive)
        .build()
        .map_err(|e| e.to_string())?;
    if re.is_match("") {
        return Err("空の文字列に一致するパターンは使えません".into());
    }
    Ok(re)
}

/// 改行を除いた行の文字列
pub fn line_text(rope: &Rope, line: usize) -> String {
    let mut s = rope.line(line).to_string();
    while s.ends_with('\n') || s.ends_with('\r') {
        s.pop();
    }
    s
}

fn byte_of_col(s: &str, col: usize) -> usize {
    s.char_indices().nth(col).map(|(i, _)| i).unwrap_or(s.len())
}

fn col_of_byte(s: &str, byte: usize) -> usize {
    s[..byte].chars().count()
}

/// `from` 以降の最初の「空でない」一致 (開始, 終了)(バイト位置)
fn first_match(re: &Regex, text: &str, from: usize) -> Option<(usize, usize)> {
    let mut at = from;
    while at <= text.len() {
        let m = re.find_at(text, at)?;
        if m.start() != m.end() {
            return Some((m.start(), m.end()));
        }
        at = m.end()
            + text[m.end()..]
                .chars()
                .next()
                .map(char::len_utf8)
                .unwrap_or(1);
    }
    None
}

fn all_matches(re: &Regex, text: &str) -> Vec<(usize, usize)> {
    re.find_iter(text)
        .filter(|m| m.start() != m.end())
        .map(|m| (m.start(), m.end()))
        .collect()
}

/// 1 行の中の一致を、文字単位の桁範囲で返す(強調表示用)
pub fn line_matches(re: &Regex, text: &str) -> Vec<(usize, usize)> {
    all_matches(re, text)
        .into_iter()
        .map(|(a, b)| (col_of_byte(text, a), col_of_byte(text, b)))
        .collect()
}

/// `pos`(文字位置)以降(`forward`)/以前(逆方向)の一致を探す。端まで行ったら反対側へ回り込む。
/// 逆方向は「`pos` より前で終わる一致」を返す。
pub fn find_next(rope: &Rope, re: &Regex, pos: usize, forward: bool) -> Option<(usize, usize)> {
    let n = rope.len_lines();
    let pos = pos.min(rope.len_chars());
    let l0 = rope.char_to_line(pos);
    let c0 = pos - rope.line_to_char(l0);
    for k in 0..=n {
        let line = if forward {
            (l0 + k) % n
        } else {
            (l0 + n - k % n) % n
        };
        let text = line_text(rope, line);
        let at = byte_of_col(&text, c0.min(text.chars().count()));
        let found = if forward {
            let from = if k == 0 { at } else { 0 };
            first_match(re, &text, from).filter(|m| k != n || m.0 < at)
        } else {
            all_matches(re, &text).into_iter().rfind(|m| {
                if k == 0 {
                    m.1 <= at
                } else if k == n {
                    m.0 >= at
                } else {
                    true
                }
            })
        };
        if let Some((a, b)) = found {
            let base = rope.line_to_char(line);
            return Some((base + col_of_byte(&text, a), base + col_of_byte(&text, b)));
        }
    }
    None
}

/// 一致の総数(`limit` に達したら打ち切る)
pub fn count(rope: &Rope, re: &Regex, limit: usize) -> usize {
    let mut n = 0;
    for line in 0..rope.len_lines() {
        n += all_matches(re, &line_text(rope, line)).len();
        if n >= limit {
            return limit;
        }
    }
    n
}

/// すべて置換する。変更のあった範囲 (開始, 終了, 新しい本文) と置換数を返す。一致がなければ None。
/// `literal` なら置換文字列の `$1` などを展開しない(通常検索)。
pub fn replace_all(
    rope: &Rope,
    re: &Regex,
    repl: &str,
    literal: bool,
) -> Option<(usize, usize, String, usize)> {
    let mut changed: Vec<(usize, String)> = Vec::new();
    let mut total = 0;
    for line in 0..rope.len_lines() {
        let text = line_text(rope, line);
        let k = all_matches(re, &text).len();
        if k == 0 {
            continue;
        }
        total += k;
        let new = if literal {
            re.replace_all(&text, NoExpand(repl)).into_owned()
        } else {
            re.replace_all(&text, repl).into_owned()
        };
        changed.push((line, new));
    }
    let (first, last) = (changed.first()?.0, changed.last()?.0);
    let mut out = String::new();
    let mut it = changed.into_iter().peekable();
    for line in first..=last {
        if it.peek().map(|c| c.0) == Some(line) {
            let (_, new) = it.next().unwrap();
            out.push_str(&new);
            // 改行は元のまま(本文は常に \n)
            if rope.line(line).chars().last() == Some('\n') {
                out.push('\n');
            }
        } else {
            out.push_str(&rope.line(line).to_string());
        }
    }
    let start = rope.line_to_char(first);
    let end = if last + 1 < rope.len_lines() {
        rope.line_to_char(last + 1)
    } else {
        rope.len_chars()
    };
    Some((start, end, out, total))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rope(s: &str) -> Rope {
        Rope::from_str(s)
    }

    #[test]
    fn plain_search_ignores_regex_meta_and_case_by_default() {
        let r = rope("a.b\nA.B x\n");
        let re = build("a.b", false, false, false).unwrap();
        assert_eq!(find_next(&r, &re, 0, true), Some((0, 3)));
        assert_eq!(find_next(&r, &re, 3, true), Some((4, 7)));
        let cs = build("a.b", true, false, false).unwrap();
        assert_eq!(find_next(&r, &cs, 3, true), Some((0, 3))); // 大小区別あり: 回り込んで最初へ
    }

    #[test]
    fn forward_wraps_and_backward_finds_previous() {
        let r = rope("foo bar\nfoo\n");
        let re = build("foo", true, false, false).unwrap();
        assert_eq!(find_next(&r, &re, 5, true), Some((8, 11)));
        assert_eq!(find_next(&r, &re, 11, true), Some((0, 3))); // 回り込み
        assert_eq!(find_next(&r, &re, 8, false), Some((0, 3)));
        assert_eq!(find_next(&r, &re, 0, false), Some((8, 11))); // 逆方向の回り込み
    }

    #[test]
    fn whole_word_and_japanese() {
        let r = rope("concat cat\n日本語の検索\n");
        let w = build("cat", true, true, false).unwrap();
        assert_eq!(find_next(&r, &w, 0, true), Some((7, 10)));
        let j = build("検索", true, false, false).unwrap();
        assert_eq!(find_next(&r, &j, 0, true), Some((15, 17)));
        assert_eq!(count(&r, &j, 100), 1);
    }

    #[test]
    fn invalid_or_empty_matching_patterns_are_rejected() {
        assert!(build("", false, false, false).is_err());
        assert!(build("(", false, false, true).is_err());
        assert!(build("a*", false, false, true).is_err());
    }

    #[test]
    fn not_found_returns_none() {
        let r = rope("abc\n");
        let re = build("zzz", false, false, false).unwrap();
        assert_eq!(find_next(&r, &re, 0, true), None);
        assert_eq!(find_next(&r, &re, 0, false), None);
    }

    #[test]
    fn replace_all_spans_only_changed_lines_and_keeps_others() {
        let r = rope("keep\nfoo 1\nmiddle\nfoo 2\ntail\n");
        let re = build("foo", true, false, false).unwrap();
        let (s, e, text, n) = replace_all(&r, &re, "BAR", true).unwrap();
        assert_eq!(n, 2);
        assert_eq!(text, "BAR 1\nmiddle\nBAR 2\n");
        // 先頭の "keep\n"(5 文字)と末尾の "tail\n" は範囲に含まれない
        assert_eq!((s, e), (5, 24));
    }

    #[test]
    fn regex_replacement_expands_groups_but_plain_does_not() {
        let r = rope("x=1\n");
        let re = build(r"(\w)=(\d)", true, false, true).unwrap();
        assert_eq!(replace_all(&r, &re, "$2=$1", false).unwrap().2, "1=x\n");
        let plain = build("x", true, false, false).unwrap();
        assert_eq!(replace_all(&r, &plain, "$1", true).unwrap().2, "$1=1\n");
    }
}
