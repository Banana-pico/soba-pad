//! 文字数・全角半角・原稿用紙換算(ステータスバーの「文字数」メニュー用)。純粋関数。
//! 現行の src/text-stats.ts と同じ数え方。

use unicode_segmentation::UnicodeSegmentation;

#[derive(Debug, PartialEq)]
pub struct Stats {
    /// 改行を含む文字数(見た目の 1 文字 = 1。絵文字や結合文字は 1 つと数える)
    pub chars: usize,
    pub chars_no_newline: usize,
    pub lines: usize,
    pub full_width: usize,
    pub half_width: usize,
    /// 400 字詰め原稿用紙の枚数(改行を除いた文字数 ÷ 400)
    pub manuscript_pages: f64,
}

/// これより長いテキストは、速度のためコードポイント数で数える(結合文字のずれは許容)
const GRAPHEME_LIMIT: usize = 300_000;

/// 全角(幅 2)として数える文字か。半角カナは半角。
pub fn is_full_width(c: char) -> bool {
    let u = c as u32;
    if u < 0x80 || (0xff61..=0xff9f).contains(&u) {
        return false;
    }
    (0xff00..=0xff60).contains(&u)
        || (0xffe0..=0xffe6).contains(&u)
        || (0x1100..=0x115f).contains(&u)
        || (0x2e80..=0xa4cf).contains(&u)
        || (0xac00..=0xd7a3).contains(&u)
        || (0xf900..=0xfaff).contains(&u)
        || (0x1f300..=0x1faff).contains(&u)
        || (0x20000..=0x3ffff).contains(&u)
}

pub fn compute(text: &str) -> Stats {
    let units: Vec<&str> = if text.chars().count() <= GRAPHEME_LIMIT {
        text.graphemes(true).collect()
    } else {
        text.char_indices()
            .map(|(i, c)| &text[i..i + c.len_utf8()])
            .collect()
    };
    let (mut newlines, mut full) = (0, 0);
    for g in &units {
        if matches!(*g, "\n" | "\r\n" | "\r") {
            newlines += 1;
        } else if g.chars().next().is_some_and(is_full_width) {
            full += 1;
        }
    }
    let no_nl = units.len() - newlines;
    Stats {
        chars: units.len(),
        chars_no_newline: no_nl,
        lines: if text.is_empty() { 1 } else { newlines + 1 },
        full_width: full,
        half_width: no_nl - full,
        manuscript_pages: no_nl as f64 / 400.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_japanese_and_ascii() {
        let s = compute("あいうabc\n");
        assert_eq!((s.chars, s.chars_no_newline, s.lines), (7, 6, 2));
        assert_eq!((s.full_width, s.half_width), (3, 3));
        assert!((s.manuscript_pages - 6.0 / 400.0).abs() < 1e-12);
    }

    #[test]
    fn emoji_family_and_combining_marks_are_one_character() {
        assert_eq!(compute("👨\u{200d}👩\u{200d}👧").chars, 1);
        assert_eq!(compute("e\u{0301}").chars, 1);
    }

    #[test]
    fn half_width_katakana_is_half_width_and_empty_has_one_line() {
        let s = compute("ｱｲ");
        assert_eq!((s.full_width, s.half_width), (0, 2));
        assert_eq!(compute("").lines, 1);
    }
}
