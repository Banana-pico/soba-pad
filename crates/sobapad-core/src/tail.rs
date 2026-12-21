//! 末尾追従(tail)モード。ログなどに追記された分だけを読む。
//!
//! 位置(バイトのオフセット)は「完結した行の終わり」までしか進めない。書きかけの行は改行が来るまで読まないので、
//! マルチバイト文字の途中で切れることがなく、デコーダの状態も持ち回らなくてよい
//! (UTF-8・Shift_JIS・EUC-JP・GBK・Big5 など、2 バイト目が 0x0A にならない文字コードが対象)。

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use encoding_rs::{Encoding, ISO_2022_JP, UTF_16BE, UTF_16LE};
use serde::Serialize;

use crate::file::{
    FileError, FileStamp, decode_detailed, frame, invalid, normalize_newlines, stamp_of,
};

/// 1 回の読み込みの最大バイト数(巨大な追記があっても一度に固まらないように、残りは次回に回す)
const READ_CAP: u64 = 64 * 1024 * 1024;

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TailChunk {
    /// "appended"(追記あり) / "nochange" / "truncated"(縮んだ=ローテーション) / "missing"
    pub status: &'static str,
    /// 次回はここから読む(バイト)
    pub offset: u64,
    pub stamp: Option<FileStamp>,
}

/// 追従できない文字コード(バイトの切れ目と文字の切れ目が一致しない、状態を持つ方式)
pub fn unsupported(enc: &'static Encoding) -> bool {
    enc == UTF_16LE || enc == UTF_16BE || enc == ISO_2022_JP
}

/// 最後の改行(0x0A)の直後の位置。改行がなければ 0
fn last_newline_end(bytes: &[u8]) -> usize {
    bytes.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1)
}

pub fn tail_read_at(
    path: &Path,
    offset: u64,
    enc: &'static Encoding,
    cap: u64,
) -> Result<(TailChunk, String), FileError> {
    let chunk = |status, offset, path: &Path| TailChunk {
        status,
        offset,
        stamp: stamp_of(path),
    };
    let Ok(meta) = fs::metadata(path) else {
        return Ok((
            TailChunk {
                status: "missing",
                offset,
                stamp: None,
            },
            String::new(),
        ));
    };
    let len = meta.len();
    if len < offset {
        return Ok((chunk("truncated", offset, path), String::new()));
    }
    if len == offset {
        return Ok((chunk("nochange", offset, path), String::new()));
    }
    let mut f = File::open(path)?;
    f.seek(SeekFrom::Start(offset))?;
    let mut buf = Vec::new();
    f.take((len - offset).min(cap)).read_to_end(&mut buf)?;
    let cut = last_newline_end(&buf);
    if cut == 0 {
        // 書きかけの行: 改行が来るまで待つ
        return Ok((chunk("nochange", offset, path), String::new()));
    }
    let (cow, _) = enc.decode_without_bom_handling(&buf[..cut]);
    let text = normalize_newlines(&cow);
    Ok((chunk("appended", offset + cut as u64, path), text))
}

/// 追従の開始: 完結した行までを読み込み、その終わりのオフセットを返す(`open_file` と同じバイナリ形式)
pub fn tail_start(path: String, encoding: Option<String>) -> Result<crate::compat::Bin, FileError> {
    let bytes = fs::read(&path)?;
    let whole = decode_detailed(&bytes, encoding.as_deref())?;
    let enc = crate::file::encoding_for_label(&whole.meta.encoding)
        .ok_or_else(|| invalid("エンコーディングを判定できません"))?;
    if unsupported(enc) {
        return Err(invalid(
            "この文字コード(UTF-16 / ISO-2022-JP)では追従モードを使えません",
        ));
    }
    let cut = last_newline_end(&bytes);
    let text = if cut == 0 {
        String::new()
    } else {
        decode_detailed(&bytes[..cut], Some(enc.name()))?.text
    };
    let header = serde_json::json!({
        "offset": cut,
        "stamp": stamp_of(Path::new(&path)),
        "encoding": whole.meta.encoding,
        "bom": whole.meta.bom,
        "lineEnding": whole.meta.line_ending,
        "mixedLineEndings": whole.meta.mixed_line_endings,
    });
    let header =
        serde_json::to_vec(&header).map_err(|e| FileError::Io(std::io::Error::other(e)))?;
    Ok(crate::compat::bin(frame(&header, text.as_bytes())?))
}

/// 追記分の取得(`frame` 形式: ヘッダ = TailChunk の JSON、本文 = 追記された行)
pub fn tail_read(
    path: String,
    offset: u64,
    encoding: String,
) -> Result<crate::compat::Bin, FileError> {
    let enc = crate::file::encoding_for_label(&encoding)
        .ok_or_else(|| invalid("未対応のエンコーディングです"))?;
    let (chunk, text) = tail_read_at(Path::new(&path), offset, enc, READ_CAP)?;
    let header = serde_json::to_vec(&chunk).map_err(|e| FileError::Io(std::io::Error::other(e)))?;
    Ok(crate::compat::bin(frame(&header, text.as_bytes())?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use encoding_rs::{SHIFT_JIS, UTF_8};
    use std::io::Write;

    fn append(p: &Path, b: &[u8]) {
        fs::OpenOptions::new()
            .append(true)
            .open(p)
            .unwrap()
            .write_all(b)
            .unwrap();
    }

    #[test]
    fn reads_only_the_appended_complete_lines() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("log.txt");
        fs::write(&p, "one\ntwo\n").unwrap();
        let (c, t) = tail_read_at(&p, 0, UTF_8, READ_CAP).unwrap();
        assert_eq!(
            (c.status, c.offset, t.as_str()),
            ("appended", 8, "one\ntwo\n")
        );
        // 変化なし
        assert_eq!(
            tail_read_at(&p, 8, UTF_8, READ_CAP).unwrap().0.status,
            "nochange"
        );
        // 追記: 書きかけの行(改行なし)は、完結するまで読まない
        append(&p, b"three\nfou");
        let (c, t) = tail_read_at(&p, 8, UTF_8, READ_CAP).unwrap();
        assert_eq!(
            (c.status, c.offset, t.as_str()),
            ("appended", 14, "three\n")
        );
        append(&p, b"r\n");
        let (c, t) = tail_read_at(&p, 14, UTF_8, READ_CAP).unwrap();
        assert_eq!((c.offset, t.as_str()), (19, "four\n"));
    }

    #[test]
    fn partial_line_only_means_nochange() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("log.txt");
        fs::write(&p, "a\n").unwrap();
        append(&p, b"partial");
        let (c, t) = tail_read_at(&p, 2, UTF_8, READ_CAP).unwrap();
        assert_eq!((c.status, c.offset, t.as_str()), ("nochange", 2, ""));
    }

    #[test]
    fn crlf_is_normalized_and_multibyte_never_split() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("sjis.log");
        let (sjis, _, _) = SHIFT_JIS.encode("エラー発生\r\n再試行\r\n");
        let bytes = sjis.into_owned();
        // 途中(2 バイト文字の途中)で切れた状態を作る
        fs::write(&p, &bytes[..bytes.len() - 3]).unwrap();
        let (c1, t1) = tail_read_at(&p, 0, SHIFT_JIS, READ_CAP).unwrap();
        assert_eq!(t1, "エラー発生\n");
        append(&p, &bytes[bytes.len() - 3..]);
        let (c2, t2) = tail_read_at(&p, c1.offset, SHIFT_JIS, READ_CAP).unwrap();
        assert_eq!(t2, "再試行\n");
        assert_eq!(c2.offset, bytes.len() as u64);
    }

    #[test]
    fn shrunk_file_is_truncated_and_missing_is_missing() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("log.txt");
        fs::write(&p, "long long line\n").unwrap();
        fs::write(&p, "x\n").unwrap();
        assert_eq!(
            tail_read_at(&p, 15, UTF_8, READ_CAP).unwrap().0.status,
            "truncated"
        );
        assert_eq!(
            tail_read_at(&d.path().join("none"), 0, UTF_8, READ_CAP)
                .unwrap()
                .0
                .status,
            "missing"
        );
    }

    #[test]
    fn read_cap_leaves_the_rest_for_the_next_poll() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("big.log");
        fs::write(&p, "aaaa\nbbbb\ncccc\n").unwrap();
        // 8 バイトまで = "aaaa\nbbb" → 完結した "aaaa\n" だけ読む
        let (c, t) = tail_read_at(&p, 0, UTF_8, 8).unwrap();
        assert_eq!((c.offset, t.as_str()), (5, "aaaa\n"));
        let (c, t) = tail_read_at(&p, c.offset, UTF_8, 8).unwrap();
        assert_eq!((c.offset, t.as_str()), (10, "bbbb\n"));
    }

    #[test]
    fn unsupported_encodings() {
        assert!(unsupported(UTF_16LE) && unsupported(ISO_2022_JP));
        assert!(!unsupported(UTF_8) && !unsupported(SHIFT_JIS));
    }
}
