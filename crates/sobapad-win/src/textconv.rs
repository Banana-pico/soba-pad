//! 全角↔半角・ひらがな↔カタカナの変換と、行の並べ替え。純粋な文字列関数(現行の text-convert.ts / line-ops.ts と同じ規則)。

use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::LazyLock;

const HALF_KANA: &str = "｡｢｣､･ｦｧｨｩｪｫｬｭｮｯｰｱｲｳｴｵｶｷｸｹｺｻｼｽｾｿﾀﾁﾂﾃﾄﾅﾆﾇﾈﾉﾊﾋﾌﾍﾎﾏﾐﾑﾒﾓﾔﾕﾖﾗﾘﾙﾚﾛﾜﾝ";
const FULL_KANA: &str = "。「」、・ヲァィゥェォャュョッーアイウエオカキクケコサシスセソタチツテトナニヌネノハヒフヘホマミムメモヤユヨラリルレロワン";
const DAKUTEN: char = 'ﾞ';
const HANDAKUTEN: char = 'ﾟ';

static HALF_TO_FULL: LazyLock<HashMap<char, char>> =
    LazyLock::new(|| HALF_KANA.chars().zip(FULL_KANA.chars()).collect());
static FULL_TO_HALF: LazyLock<HashMap<char, char>> =
    LazyLock::new(|| FULL_KANA.chars().zip(HALF_KANA.chars()).collect());

fn shift(c: char, delta: i32) -> char {
    char::from_u32((c as i32 + delta) as u32).unwrap_or(c)
}

/// 濁点を付けられる全角カナ → 濁音(カ・サ・タ・ハ行は +1、ウ→ヴ)
fn voiced(c: char) -> Option<char> {
    if "カキクケコサシスセソタチツテトハヒフヘホ".contains(c) {
        Some(shift(c, 1))
    } else if c == 'ウ' {
        Some('ヴ')
    } else {
        None
    }
}

fn semi_voiced(c: char) -> Option<char> {
    "ハヒフヘホ".contains(c).then(|| shift(c, 2))
}

/// 全角英数字(Ａ-Ｚ ａ-ｚ ０-９)を半角に
pub fn full_alnum_to_half(s: &str) -> String {
    s.chars()
        .map(|c| {
            if matches!(c, 'Ａ'..='Ｚ' | 'ａ'..='ｚ' | '０'..='９') {
                shift(c, -0xfee0)
            } else {
                c
            }
        })
        .collect()
}

/// 全角の英数字・記号(！～)と全角空白を半角に
pub fn full_ascii_to_half(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '！'..='～' => shift(c, -0xfee0),
            '\u{3000}' => ' ',
            _ => c,
        })
        .collect()
}

/// 半角英数字を全角に(記号と空白は変えない。文章中の記号を壊さないため)
pub fn half_alnum_to_full(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                shift(c, 0xfee0)
            } else {
                c
            }
        })
        .collect()
}

/// 半角カナを全角カナに(濁点・半濁点は直前の文字と合成する: ｶﾞ → ガ)
pub fn half_kana_to_full(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let Some(&full) = HALF_TO_FULL.get(&chars[i]) else {
            out.push(match chars[i] {
                DAKUTEN => '゛',
                HANDAKUTEN => '゜',
                c => c,
            });
            i += 1;
            continue;
        };
        match chars.get(i + 1) {
            Some(&DAKUTEN) if voiced(full).is_some() => {
                out.push(voiced(full).unwrap());
                i += 1;
            }
            Some(&HANDAKUTEN) if semi_voiced(full).is_some() => {
                out.push(semi_voiced(full).unwrap());
                i += 1;
            }
            _ => out.push(full),
        }
        i += 1;
    }
    out
}

/// 全角カナを半角カナに(濁音は 2 文字になる: ガ → ｶﾞ)
pub fn full_kana_to_half(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if let Some(base) = FULL_KANA.chars().find(|&b| voiced(b) == Some(c)) {
            out.push(FULL_TO_HALF[&base]);
            out.push(DAKUTEN);
        } else if let Some(base) = FULL_KANA.chars().find(|&b| semi_voiced(b) == Some(c)) {
            out.push(FULL_TO_HALF[&base]);
            out.push(HANDAKUTEN);
        } else if let Some(&h) = FULL_TO_HALF.get(&c) {
            out.push(h);
        } else {
            out.push(match c {
                '゛' => DAKUTEN,
                '゜' => HANDAKUTEN,
                _ => c,
            });
        }
    }
    out
}

/// ひらがな → カタカナ(ゔ→ヴ、ゝゞ→ヽヾ も含む)
pub fn hira_to_kata(s: &str) -> String {
    s.chars()
        .map(|c| {
            if matches!(c, 'ぁ'..='ゖ' | 'ゝ' | 'ゞ') {
                shift(c, 0x60)
            } else {
                c
            }
        })
        .collect()
}

/// カタカナ → ひらがな(長音「ー」と中黒「・」は変えない)
pub fn kata_to_hira(s: &str) -> String {
    s.chars()
        .map(|c| {
            if matches!(c, 'ァ'..='ヶ' | 'ヽ' | 'ヾ') {
                shift(c, -0x60)
            } else {
                c
            }
        })
        .collect()
}

/// メニューの順(文字種の変換)
/// 文字種変換の 1 項目(メニューの題名, 変換関数)
pub type Conversion = (&'static str, fn(&str) -> String);

pub const CONVERSIONS: [Conversion; 7] = [
    ("全角英数字を半角に", full_alnum_to_half),
    ("全角の英数字・記号・空白を半角に", full_ascii_to_half),
    ("半角英数字を全角に", half_alnum_to_full),
    ("半角カナを全角カナに", half_kana_to_full),
    ("全角カナを半角カナに", full_kana_to_half),
    ("ひらがなをカタカナに", hira_to_kata),
    ("カタカナをひらがなに", kata_to_hira),
];

// ---- 行の並べ替え ----
/// 自然順・大文字小文字を無視(file2 < file10)。カナの種類も区別しない(現行の Intl.Collator "ja" 相当)
fn fold(s: &str) -> String {
    kata_to_hira(&s.to_lowercase())
}

#[derive(PartialEq, Eq)]
enum Chunk {
    Num(String),
    Text(String),
}

fn chunks(s: &str) -> Vec<Chunk> {
    let mut out: Vec<Chunk> = Vec::new();
    for c in fold(s).chars() {
        match (c.is_ascii_digit(), out.last_mut()) {
            (true, Some(Chunk::Num(n))) => n.push(c),
            (false, Some(Chunk::Text(t))) => t.push(c),
            (true, _) => out.push(Chunk::Num(c.to_string())),
            (false, _) => out.push(Chunk::Text(c.to_string())),
        }
    }
    out
}

pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (ca, cb) = (chunks(a), chunks(b));
    for (x, y) in ca.iter().zip(&cb) {
        let o = match (x, y) {
            (Chunk::Num(p), Chunk::Num(q)) => {
                let (p, q) = (p.trim_start_matches('0'), q.trim_start_matches('0'));
                p.len().cmp(&q.len()).then_with(|| p.cmp(q))
            }
            (Chunk::Text(p), Chunk::Text(q)) => p.cmp(q),
            (Chunk::Num(_), Chunk::Text(_)) => Ordering::Less,
            (Chunk::Text(_), Chunk::Num(_)) => Ordering::Greater,
        };
        if o != Ordering::Equal {
            return o;
        }
    }
    ca.len().cmp(&cb.len())
}

pub fn sort_asc(l: Vec<String>) -> Vec<String> {
    let mut v = l;
    v.sort_by(|a, b| natural_cmp(a, b));
    v
}

pub fn sort_desc(l: Vec<String>) -> Vec<String> {
    let mut v = l;
    v.sort_by(|a, b| natural_cmp(b, a));
    v
}

pub fn reverse(l: Vec<String>) -> Vec<String> {
    l.into_iter().rev().collect()
}

/// 重複行を、最初に現れたものだけ残して取り除く(順序は保つ)
pub fn unique(l: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    l.into_iter().filter(|x| seen.insert(x.clone())).collect()
}

pub fn remove_blank(l: Vec<String>) -> Vec<String> {
    l.into_iter().filter(|x| !x.trim().is_empty()).collect()
}

pub fn trim_trailing(l: Vec<String>) -> Vec<String> {
    l.into_iter()
        .map(|x| x.trim_end_matches([' ', '\t', '\u{3000}']).to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn width_conversions_match_the_old_rules() {
        assert_eq!(full_alnum_to_half("Ａｂ１２、"), "Ab12、");
        assert_eq!(full_ascii_to_half("（ａ）！　ｚ"), "(a)! z");
        assert_eq!(half_alnum_to_full("a1-b"), "ａ１-ｂ");
    }

    #[test]
    fn kana_conversions_compose_and_decompose_voicing() {
        assert_eq!(half_kana_to_full("ｶﾞｷﾞﾊﾟｳﾞﾝ"), "ガギパヴン");
        assert_eq!(half_kana_to_full("ﾞ"), "゛");
        assert_eq!(full_kana_to_half("ガパヴン"), "ｶﾞﾊﾟｳﾞﾝ");
        assert_eq!(hira_to_kata("ひらがなゔ"), "ヒラガナヴ");
        assert_eq!(kata_to_hira("カタカナー・"), "かたかなー・");
    }

    #[test]
    fn natural_sort_orders_numbers_and_ignores_case_and_kana_type() {
        let v = sort_asc(["file10", "File2", "file1"].map(String::from).to_vec());
        assert_eq!(v, ["file1", "File2", "file10"]);
        assert_eq!(sort_desc(vec!["a".into(), "b".into()]), ["b", "a"]);
        assert_eq!(natural_cmp("ひ", "ヒ"), Ordering::Equal);
    }

    #[test]
    fn line_filters_keep_order_and_trim_all_kinds_of_blanks() {
        assert_eq!(
            unique(["a", "b", "a"].map(String::from).to_vec()),
            ["a", "b"]
        );
        assert_eq!(
            remove_blank(["a", "  ", "", "b"].map(String::from).to_vec()),
            ["a", "b"]
        );
        assert_eq!(trim_trailing(vec!["x \t\u{3000}".into()]), ["x"]);
        assert_eq!(reverse(["1", "2"].map(String::from).to_vec()), ["2", "1"]);
    }
}
