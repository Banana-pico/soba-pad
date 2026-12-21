//! 文字化け(エンコーディングの判定ミス)の検知と、開き直し候補の提示。
//!
//! 候補のエンコーディングで実際にデコードしてみて、「デコードできなかったバイト(置換文字)の少なさ」と
//! 「日本語らしさ(かな・漢字が非 ASCII のうちに占める割合)」で順位を付ける。

use std::fs::File;
use std::io::Read;

use encoding_rs::{
    BIG5, EUC_JP, Encoding, GBK, ISO_2022_JP, SHIFT_JIS, UTF_8, UTF_16BE, UTF_16LE, WINDOWS_1252,
};
use serde::Serialize;

use crate::file::{FileError, count_replacement};

/// 候補の試し読みに使う最大バイト数
const SAMPLE_BYTES: usize = 4 * 1024 * 1024;

const CANDIDATES: [&Encoding; 9] = [
    UTF_8,
    SHIFT_JIS,
    EUC_JP,
    ISO_2022_JP,
    UTF_16LE,
    UTF_16BE,
    GBK,
    BIG5,
    WINDOWS_1252,
];

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    pub encoding: String,
    /// この候補で読んだときの置換文字の数(少ないほど良い)
    pub replacement_chars: usize,
    /// 非 ASCII 文字の「日本語らしさ」(かな・全角記号 1.0、漢字 0.5 の平均。0.0〜1.0)
    pub japanese_ratio: f32,
}

/// 日本語らしさの重み。かな・全角記号は日本語に特有なので 1.0、漢字は中国語でも使うので 0.5
fn japanese_weight(c: char) -> f32 {
    match c as u32 {
        0x3000..=0x30FF | 0xFF00..=0xFFEF => 1.0,
        0x4E00..=0x9FFF | 0x3400..=0x4DBF => 0.5,
        _ => 0.0,
    }
}

fn ratio(text: &str) -> f32 {
    let (mut non_ascii, mut weight) = (0u32, 0.0f32);
    for c in text
        .chars()
        .filter(|c| !c.is_ascii() && *c != char::REPLACEMENT_CHARACTER)
    {
        non_ascii += 1;
        weight += japanese_weight(c);
    }
    if non_ascii == 0 {
        0.0
    } else {
        weight / non_ascii as f32
    }
}

fn assess(bytes: &[u8], enc: &'static Encoding) -> Candidate {
    let (text, _) = enc.decode_without_bom_handling(bytes);
    Candidate {
        encoding: enc.name().to_string(),
        replacement_chars: count_replacement(&text),
        japanese_ratio: ratio(&text),
    }
}

/// 各候補で試し読みして、良さそうな順に並べる。ASCII だけなら空(どれで読んでも同じ)。
pub fn rank_candidates(bytes: &[u8], extra: Option<&'static Encoding>) -> Vec<Candidate> {
    if bytes.is_ascii() {
        return Vec::new();
    }
    let mut encs: Vec<&'static Encoding> = CANDIDATES.to_vec();
    if let Some(e) = extra.filter(|e| !encs.contains(e)) {
        encs.push(e);
    }
    let mut v: Vec<Candidate> = encs.into_iter().map(|e| assess(bytes, e)).collect();
    v.sort_by(|a, b| {
        a.replacement_chars
            .cmp(&b.replacement_chars)
            .then(b.japanese_ratio.total_cmp(&a.japanese_ratio))
    });
    v
}

/// 自動判定の結果 `chosen` に自信があるか。
/// 置換文字が出ず、かつ他に「同じくらいうまく読める」候補がない(日本語らしさで明確に勝つ)なら true。
pub fn is_confident(bytes: &[u8], chosen: &'static Encoding) -> bool {
    let ranked = rank_candidates(bytes, Some(chosen));
    let Some(me) = ranked.iter().find(|c| c.encoding == chosen.name()) else {
        return true; // ASCII のみ
    };
    if me.replacement_chars > 0 {
        return false;
    }
    ranked
        .iter()
        .filter(|c| c.encoding != me.encoding && c.replacement_chars == 0)
        .all(|c| c.japanese_ratio + 0.15 < me.japanese_ratio)
}

/// 開き直しの候補(良い順、最大 5 件)。大きなファイルは先頭だけで判断する。
pub fn suggest_encodings(path: String) -> Result<Vec<Candidate>, FileError> {
    let mut buf = Vec::new();
    File::open(&path)?
        .take(SAMPLE_BYTES as u64)
        .read_to_end(&mut buf)?;
    // 途中で切れたマルチバイト文字が置換文字にならないよう、BOM は先に外す
    let body = buf.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(&buf);
    let mut v = rank_candidates(body, None);
    v.truncate(5);
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sjis() -> Vec<u8> {
        SHIFT_JIS
            .encode("これは日本語のテキストです。文字コードの判定を確かめます。")
            .0
            .into_owned()
    }

    #[test]
    fn shift_jis_bytes_rank_shift_jis_first() {
        let r = rank_candidates(&sjis(), None);
        assert_eq!(r[0].encoding, "Shift_JIS");
        assert_eq!(r[0].replacement_chars, 0);
        assert!(r[0].japanese_ratio > 0.7);
    }

    #[test]
    fn utf8_bytes_rank_utf8_first_even_if_misread_as_shift_jis() {
        let bytes = "これは日本語のテキストです。".as_bytes();
        let r = rank_candidates(bytes, None);
        assert_eq!(r[0].encoding, "UTF-8");
    }

    #[test]
    fn ascii_has_no_candidates_and_is_confident() {
        assert!(rank_candidates(b"plain text", None).is_empty());
        assert!(is_confident(b"plain text", UTF_8));
    }

    #[test]
    fn wrong_encoding_with_replacements_is_not_confident() {
        // Shift_JIS のバイト列を UTF-8 と決めつけた場合は、置換文字が出るので自信なし
        assert!(!is_confident(&sjis(), UTF_8));
        assert!(is_confident(&sjis(), SHIFT_JIS));
    }
}
