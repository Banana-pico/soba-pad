//! ファイルの読み書き: エンコーディング判定、改行コード判定、アトミック保存。
//!
//! フロントには改行を `\n` に正規化したテキストを渡し、保存時に元の改行へ戻す。
//! (混在改行は保存時に主たる改行へ統一される。)

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use encoding_rs::{Encoding, UTF_8, UTF_16BE, UTF_16LE};
use serde::{Deserialize, Serialize};

#[derive(Debug, thiserror::Error)]
pub enum FileError {
    #[error("入出力エラー: {0}")]
    Io(#[from] std::io::Error),
    #[error("未対応のエンコーディング: {0}")]
    UnknownEncoding(String),
    #[error("エンコーディング {0} で表現できない文字が含まれています")]
    Unmappable(String),
    #[error("検索パターンが不正です: {0}")]
    InvalidPattern(String),
    #[error("非常に長い行を含むファイルです")]
    LongLine,
}

// Tauri command のエラーは Serialize が必要
impl Serialize for FileError {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LineEnding {
    Crlf,
    Lf,
    Cr,
}

impl LineEnding {
    fn as_str(self) -> &'static str {
        match self {
            LineEnding::Crlf => "\r\n",
            LineEnding::Lf => "\n",
            LineEnding::Cr => "\r",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FileMeta {
    /// encoding_rs のラベル名(例: "UTF-8", "Shift_JIS", "UTF-16LE")
    pub encoding: String,
    pub bom: bool,
    pub line_ending: LineEnding,
    /// 読み込み時に複数種類の改行が混在していた(保存時に line_ending へ統一される)
    #[serde(default)]
    pub mixed_line_endings: bool,
}

/// ファイルの更新時刻(ミリ秒)とサイズ。外部変更の検知に使う
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileStamp {
    pub mtime_ms: u64,
    pub len: u64,
}

pub fn stamp_of(path: &Path) -> Option<FileStamp> {
    let m = fs::metadata(path).ok()?;
    let ms = m
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_millis();
    Some(FileStamp {
        mtime_ms: u64::try_from(ms).ok()?,
        len: m.len(),
    })
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenedFile {
    pub stamp: Option<FileStamp>,
    pub path: String,
    /// 本文はヘッダ JSON に含めず、バイナリ本体として送る
    #[serde(skip_serializing)]
    pub text: String,
    /// デコードできず置換文字になった箇所の数(0 でなければ文字化けの疑い)
    pub replacement_chars: usize,
    /// 自動判定に自信があるか
    pub confident: bool,
    /// 最も長い行のバイト数。改行のない巨大な 1 行は表示・編集が重くなるので、フロントが警告に使う
    pub longest_line: usize,
    #[serde(flatten)]
    pub meta: FileMeta,
}

const LONG_LINE_WARN_BYTES: u64 = 2 * 1024 * 1024;

/// バイト列からエンコーディングと BOM の有無を判定する。
/// 判定に使う最大バイト数。全体を食わせると 100MB で数秒かかるため、非 ASCII が現れる位置から先頭だけ使う
const DETECT_SAMPLE: usize = 1024 * 1024;

fn detection_sample(bytes: &[u8]) -> &[u8] {
    // 先頭が長い ASCII だけでも、最初の非 ASCII バイトから見れば判定に足りる
    let Some(first) = bytes.iter().position(|b| *b >= 0x80) else {
        return &[];
    };
    let start = first.saturating_sub(16);
    &bytes[start..(start + DETECT_SAMPLE).min(bytes.len())]
}

/// (エンコーディング, BOM の有無, 判定に自信があるか)
fn detect_encoding(bytes: &[u8]) -> (&'static Encoding, bool, bool) {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return (UTF_8, true, true);
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return (UTF_16LE, true, true);
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        return (UTF_16BE, true, true);
    }
    // UTF-8 として正しく読めるなら、まず UTF-8 で間違いない(ASCII のみの場合も含む)
    if std::str::from_utf8(bytes).is_ok() {
        return (UTF_8, false, true);
    }
    let mut det = chardetng::EncodingDetector::new(chardetng::Iso2022JpDetection::Allow);
    det.feed(detection_sample(bytes), true);
    let enc = det.guess(None, chardetng::Utf8Detection::Allow);
    // chardetng は確からしさを返さないので、候補での試し読みから自前で判断する
    let confident = crate::mojibake::is_confident(detection_sample(bytes), enc);
    (enc, false, confident)
}

/// (主たる改行, 混在しているか)
fn detect_line_ending(text: &str) -> (LineEnding, bool) {
    let (mut crlf, mut lf, mut cr) = (0usize, 0usize, 0usize);
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\r' if b.get(i + 1) == Some(&b'\n') => {
                crlf += 1;
                i += 1;
            }
            b'\r' => cr += 1,
            b'\n' => lf += 1,
            _ => {}
        }
        i += 1;
    }
    let mixed = [crlf, lf, cr].iter().filter(|&&n| n > 0).count() > 1;
    let main = if crlf >= lf && crlf >= cr && crlf > 0 {
        LineEnding::Crlf
    } else if cr > lf {
        LineEnding::Cr
    } else {
        LineEnding::Lf
    };
    (main, mixed)
}

pub(crate) fn normalize_newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// バイト列をデコードして (正規化済みテキスト, メタ情報) を返す。
#[cfg(test)]
pub fn decode(bytes: &[u8]) -> (String, FileMeta) {
    decode_as(bytes, None).expect("自動判定は失敗しない")
}

/// エンコーディングを指定してデコードする(誤判定時の「開き直し」用)。`None` なら自動判定。
pub fn decode_as(bytes: &[u8], label: Option<&str>) -> Result<(String, FileMeta), FileError> {
    decode_detailed(bytes, label).map(|d| (d.text, d.meta))
}

pub struct Decoded {
    pub text: String,
    pub meta: FileMeta,
    /// 自動判定に自信があるか(指定した場合は常に true)
    pub confident: bool,
}

/// `decode_as` に、判定の確からしさを加えたもの
/// ラベルからエンコーディングを引く。`replacement`(中身を 1 文字に置き換えてしまう)は受け付けない。
pub fn encoding_for_label(label: &str) -> Option<&'static Encoding> {
    Encoding::for_label(label.as_bytes()).filter(|e| *e != encoding_rs::REPLACEMENT)
}

pub fn decode_detailed(bytes: &[u8], label: Option<&str>) -> Result<Decoded, FileError> {
    let (enc, bom, confident) = match label {
        None => detect_encoding(bytes),
        Some(l) => {
            let enc =
                encoding_for_label(l).ok_or_else(|| FileError::UnknownEncoding(l.to_string()))?;
            let bom = (enc == UTF_8 && bytes.starts_with(&[0xEF, 0xBB, 0xBF]))
                || (enc == UTF_16LE && bytes.starts_with(&[0xFF, 0xFE]))
                || (enc == UTF_16BE && bytes.starts_with(&[0xFE, 0xFF]));
            (enc, bom, true)
        }
    };
    // BOM は decode_without_bom_handling で別扱いにするため自前で除去する
    let body = if bom {
        &bytes[if enc == UTF_8 { 3 } else { 2 }..]
    } else {
        bytes
    };
    let (cow, _) = enc.decode_without_bom_handling(body);
    let (line_ending, mixed_line_endings) = detect_line_ending(&cow);
    Ok(Decoded {
        text: normalize_newlines(&cow),
        meta: FileMeta {
            encoding: enc.name().to_string(),
            bom,
            line_ending,
            mixed_line_endings,
        },
        confident,
    })
}

/// 最も長い行のバイト数(改行は含まない)
pub fn longest_line_bytes(text: &str) -> usize {
    text.split('\n').map(str::len).max().unwrap_or(0)
}

/// 置換文字(U+FFFD)の個数。デコードできないバイトがあった印(文字化けの手がかり)
pub fn count_replacement(text: &str) -> usize {
    text.chars()
        .filter(|c| *c == char::REPLACEMENT_CHARACTER)
        .count()
}

/// テキストをメタ情報に従ってエンコードする。
pub fn encode(text: &str, meta: &FileMeta) -> Result<Vec<u8>, FileError> {
    let restored = text.replace('\n', meta.line_ending.as_str());
    let enc = encoding_for_label(&meta.encoding)
        .ok_or_else(|| FileError::UnknownEncoding(meta.encoding.clone()))?;
    let mut out = Vec::with_capacity(restored.len() + 3);
    if enc == UTF_16LE || enc == UTF_16BE {
        // encoding_rs は UTF-16 へのエンコードを持たないため手動で行う
        let le = enc == UTF_16LE;
        if meta.bom {
            out.extend_from_slice(if le { &[0xFF, 0xFE] } else { &[0xFE, 0xFF] });
        }
        for u in restored.encode_utf16() {
            out.extend_from_slice(&if le { u.to_le_bytes() } else { u.to_be_bytes() });
        }
        return Ok(out);
    }
    if enc == UTF_8 && meta.bom {
        out.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
    }
    let (bytes, _, had_errors) = enc.encode(&restored);
    if had_errors {
        // 黙って文字を置換するとデータが失われるためエラーにする
        return Err(FileError::Unmappable(meta.encoding.clone()));
    }
    out.extend_from_slice(&bytes);
    Ok(out)
}

/// 同一ディレクトリの一時ファイルに書いてから置き換える(破損防止)。
/// 保存先がシンボリックリンクなら、リンク自体ではなくリンク先のファイルを置き換える。
/// Windows では `ReplaceFileW` で置き換え、元のファイルの ACL・属性・代替データストリームを引き継ぐ。
pub fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let resolved: PathBuf;
    let path = if fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
        resolved = fs::canonicalize(path)?;
        resolved.as_path()
    } else {
        path
    };
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    let tmp: PathBuf = dir.join(format!(
        ".{name}.{}-{nanos:x}.sobapad-tmp",
        std::process::id()
    ));
    let result = (|| {
        // 既存のファイルやリンクを辿らず、新規に作る
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        replace_file(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// `tmp` を `target` の位置へ移す。Windows で `target` が既にあれば `ReplaceFileW`(ACL・属性・ストリームを引き継ぐ)を試し、
/// 使えない(ロックされている・別ボリュームなど)ときは通常のリネームにする。
fn replace_file(tmp: &Path, target: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    if target.exists() {
        use std::os::windows::ffi::OsStrExt;
        let wide = |p: &Path| -> Vec<u16> { p.as_os_str().encode_wide().chain(Some(0)).collect() };
        let (a, b) = (wide(target), wide(tmp));
        // 2 = REPLACEFILE_IGNORE_MERGE_ERRORS
        let ok = unsafe {
            windows_sys::Win32::Storage::FileSystem::ReplaceFileW(
                a.as_ptr(),
                b.as_ptr(),
                std::ptr::null(),
                2,
                std::ptr::null(),
                std::ptr::null(),
            )
        };
        if ok != 0 {
            return Ok(());
        }
    }
    fs::rename(tmp, target)
}

pub(crate) fn invalid(msg: &str) -> FileError {
    FileError::Io(std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        msg.to_string(),
    ))
}

/// IPC のバイナリ形式: [u32 LE ヘッダ長][ヘッダ JSON (UTF-8)][本文 (UTF-8)]
/// 大きなファイルを JSON 文字列で受け渡すと遅い(100MB で約 1 秒)ため、本文は生のバイト列で送る。
pub fn frame(header: &[u8], body: &[u8]) -> Result<Vec<u8>, FileError> {
    let len = u32::try_from(header.len()).map_err(|_| invalid("ヘッダが大きすぎます"))?;
    let mut out = Vec::with_capacity(4 + header.len() + body.len());
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(header);
    out.extend_from_slice(body);
    Ok(out)
}

pub fn unframe(data: &[u8]) -> Result<(&[u8], &[u8]), FileError> {
    let len_bytes: [u8; 4] = data
        .get(..4)
        .and_then(|b| b.try_into().ok())
        .ok_or_else(|| invalid("データが短すぎます"))?;
    let len = u32::from_le_bytes(len_bytes) as usize;
    let header = data
        .get(4..4 + len)
        .ok_or_else(|| invalid("ヘッダ長が不正です"))?;
    Ok((header, &data[4 + len..]))
}

/// バイト列をデコードして、`open_file` と同じバイナリ形式のレスポンスにする
pub fn opened_response(
    path: &str,
    bytes: &[u8],
    encoding: Option<&str>,
) -> Result<crate::compat::Bin, FileError> {
    let d = decode_detailed(bytes, encoding)?;
    let replacement_chars = count_replacement(&d.text);
    let longest_line = longest_line_bytes(&d.text);
    let opened = OpenedFile {
        stamp: stamp_of(Path::new(path)),
        path: path.to_string(),
        text: d.text,
        meta: d.meta,
        replacement_chars,
        confident: d.confident,
        longest_line,
    };
    let header =
        serde_json::to_vec(&opened).map_err(|e| FileError::Io(std::io::Error::other(e)))?;
    Ok(crate::compat::bin(frame(&header, opened.text.as_bytes())?))
}

pub fn open_file(
    path: String,
    encoding: Option<String>,
    allow_large_line: bool,
) -> Result<crate::compat::Bin, FileError> {
    if !allow_large_line && risk_of(Path::new(&path))?.longest_line_bytes >= LONG_LINE_WARN_BYTES {
        return Err(FileError::LongLine);
    }
    let bytes = fs::read(&path)?;
    opened_response(&path, &bytes, encoding.as_deref())
}

#[derive(Deserialize)]
struct SaveHeader {
    path: String,
    meta: FileMeta,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveResult {
    pub stamp: Option<FileStamp>,
    /// 旧い版を履歴に残せなかったときの理由(保存自体は成功している)
    pub history_error: Option<String>,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| u64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

/// `save_file` の本体(`frame` 形式のバイト列を受け取る。UI 非依存)
pub fn save_file_bytes(app: &crate::compat::App, data: &[u8]) -> Result<SaveResult, FileError> {
    let (header, body) = unframe(data)?;
    let h: SaveHeader = serde_json::from_slice(header).map_err(|_| invalid("ヘッダが不正です"))?;
    let text = std::str::from_utf8(body).map_err(|_| invalid("本文が UTF-8 ではありません"))?;
    let bytes = encode(text, &h.meta)?;
    let path = Path::new(&h.path);
    // 上書きする前に旧い内容を履歴へ。失敗しても保存は止めず、理由を返して利用者に知らせる
    let history_error = crate::history::history_dir(app)
        .and_then(|dir| {
            crate::history::snapshot(
                &dir,
                path,
                &bytes,
                now_ms(),
                // 履歴の上限は設定で変えられる。保存のたびに最新の設定を読む
                &crate::history::Limits::from_settings(&crate::settings::load(app)),
            )
        })
        .err()
        .map(|e| e.to_string());
    atomic_write(path, &bytes)?;
    Ok(SaveResult {
        stamp: stamp_of(path),
        history_error,
    })
}

/// 先頭の UTF-8 BOM を取り除く。Windows のメモ帳などで編集・保存した JSON は BOM 付きになることがあり、
/// そのまま JSON として読むと失敗して、設定やテーマが黙って既定値に戻ってしまうため
pub fn strip_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(bytes)
}

/// NUL バイトを含み UTF-16 の BOM もないものは、テキストではない(バイナリ)とみなす
pub fn looks_binary(head: &[u8]) -> bool {
    let utf16_bom = head.starts_with(&[0xFF, 0xFE]) || head.starts_with(&[0xFE, 0xFF]);
    !utf16_bom && head.iter().take(8000).any(|b| *b == 0)
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PathInfo {
    /// "file" / "dir" / "missing"
    pub kind: &'static str,
    pub size: u64,
    /// ファイルのとき、中身がバイナリらしいか
    pub binary: bool,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FileRisk {
    pub size: u64,
    pub longest_line_bytes: u64,
}

/// 本文を保持せず、開く前に危険な長大行だけを検査する。
pub fn risk_of(path: &Path) -> Result<FileRisk, FileError> {
    let size = fs::metadata(path)?.len();
    let mut file = fs::File::open(path)?;
    let mut buf = [0u8; 64 * 1024];
    let (mut current, mut longest) = (0u64, 0u64);
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        for byte in &buf[..n] {
            if *byte == b'\n' {
                longest = longest.max(current);
                current = 0;
            } else {
                current = current.saturating_add(1);
            }
        }
    }
    Ok(FileRisk {
        size,
        longest_line_bytes: longest.max(current),
    })
}

pub fn inspect_file(path: String) -> Result<FileRisk, FileError> {
    risk_of(Path::new(&path))
}

pub fn info_of(path: &Path) -> PathInfo {
    use std::io::Read;
    let Ok(m) = fs::metadata(path) else {
        return PathInfo {
            kind: "missing",
            size: 0,
            binary: false,
        };
    };
    if m.is_dir() {
        return PathInfo {
            kind: "dir",
            size: 0,
            binary: false,
        };
    }
    let mut head = Vec::new();
    if let Ok(f) = fs::File::open(path) {
        let _ = f.take(8000).read_to_end(&mut head);
    }
    PathInfo {
        kind: "file",
        size: m.len(),
        binary: looks_binary(&head),
    }
}

/// リンクとして開く前の確認用: パスの種類・サイズ・バイナリかどうか
pub fn path_info(path: String) -> PathInfo {
    info_of(Path::new(&path))
}

/// 現在の更新時刻。ファイルが無い(削除・移動された)ときは None
pub fn file_stamp(path: String) -> Option<FileStamp> {
    stamp_of(Path::new(&path))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(enc: &str, bom: bool, le: LineEnding) -> FileMeta {
        FileMeta {
            encoding: enc.into(),
            bom,
            line_ending: le,
            mixed_line_endings: false,
        }
    }

    #[test]
    fn utf8_plain_lf() {
        let (t, m) = decode("abc\ndef\n".as_bytes());
        assert_eq!(t, "abc\ndef\n");
        assert_eq!(m, meta("UTF-8", false, LineEnding::Lf));
    }

    #[test]
    fn utf8_bom_crlf_roundtrip() {
        let src = b"\xEF\xBB\xBFa\r\nb\r\n";
        let (t, m) = decode(src);
        assert_eq!(t, "a\nb\n");
        assert_eq!(m, meta("UTF-8", true, LineEnding::Crlf));
        assert_eq!(encode(&t, &m).unwrap(), src);
    }

    #[test]
    fn utf16le_roundtrip() {
        let mut src = vec![0xFF, 0xFE];
        for u in "日本\r\n語".encode_utf16() {
            src.extend_from_slice(&u.to_le_bytes());
        }
        let (t, m) = decode(&src);
        assert_eq!(t, "日本\n語");
        assert_eq!(m.encoding, "UTF-16LE");
        assert_eq!(encode(&t, &m).unwrap(), src);
    }

    #[test]
    fn shift_jis_detect_and_roundtrip() {
        let (bytes, _, _) = encoding_rs::SHIFT_JIS
            .encode("これは日本語のテキストです。\r\n文字コード判定のテスト。\r\n");
        let (t, m) = decode(&bytes);
        assert_eq!(m.encoding, "Shift_JIS");
        assert!(t.starts_with("これは日本語"));
        assert_eq!(encode(&t, &m).unwrap(), bytes.to_vec());
    }

    #[test]
    fn mixed_line_endings_flagged_on_decode() {
        let (t, m) = decode(b"a\r\nb\nc\r\n");
        assert_eq!(t, "a\nb\nc\n");
        assert!(m.mixed_line_endings);
        assert_eq!(m.line_ending, LineEnding::Crlf);
    }

    #[test]
    fn forced_encoding_reinterprets() {
        let (bytes, _, _) = encoding_rs::SHIFT_JIS.encode("日本語");
        let (t, m) = decode_as(&bytes, Some("shift_jis")).unwrap();
        assert_eq!((t.as_str(), m.encoding.as_str()), ("日本語", "Shift_JIS"));
        assert!(decode_as(b"x", Some("no-such-enc")).is_err());
    }

    #[test]
    fn mixed_newlines_pick_majority() {
        assert_eq!(
            detect_line_ending("a\r\nb\r\nc\n"),
            (LineEnding::Crlf, true)
        );
        assert_eq!(detect_line_ending("a\rb\rc\n"), (LineEnding::Cr, true));
        assert_eq!(detect_line_ending("abc"), (LineEnding::Lf, false));
        assert_eq!(detect_line_ending("a\r\nb\r\n"), (LineEnding::Crlf, false));
    }

    #[test]
    fn unmappable_is_error_not_replacement() {
        let m = meta("Shift_JIS", false, LineEnding::Lf);
        assert!(matches!(encode("😀", &m), Err(FileError::Unmappable(_))));
    }

    #[test]
    fn frame_roundtrip_and_rejects_malformed() {
        let f = frame(b"{\"a\":1}", "本文\n".as_bytes()).unwrap();
        let (h, b) = unframe(&f).unwrap();
        assert_eq!(h, b"{\"a\":1}");
        assert_eq!(std::str::from_utf8(b).unwrap(), "本文\n");
        assert!(unframe(&[1, 2]).is_err());
        assert!(
            unframe(&[10, 0, 0, 0, 1]).is_err(),
            "ヘッダ長が実データを超える"
        );
        assert_eq!(
            unframe(&frame(b"", b"").unwrap()).unwrap(),
            (&b""[..], &b""[..])
        );
    }

    #[test]
    fn detection_uses_only_a_window_but_still_finds_late_non_ascii() {
        // 2MB の ASCII の後に Shift_JIS が現れても、そこから判定できる
        let (sjis, _, _) =
            encoding_rs::SHIFT_JIS.encode("これは日本語のテキストです。文字コード判定のテスト。");
        let mut data = vec![b'a'; 2 * 1024 * 1024];
        data.extend_from_slice(&sjis);
        let (_, m) = decode_as(&data, None).unwrap();
        assert_eq!(m.encoding, "Shift_JIS");
        // ASCII だけなら標本は空
        assert!(detection_sample(b"plain ascii").is_empty());
        // 標本の長さは上限以内
        let big: Vec<u8> = std::iter::repeat_n(0x82u8, 3 * 1024 * 1024).collect();
        assert!(detection_sample(&big).len() <= DETECT_SAMPLE);
    }

    #[test]
    fn decode_detailed_reports_confidence_and_replacements() {
        let (sjis, _, _) = encoding_rs::SHIFT_JIS
            .encode("これは日本語のテキストです。文字コードの判定を確かめます。");
        // 自動判定: Shift_JIS と判定でき、自信もある
        let d = decode_detailed(&sjis, None).unwrap();
        assert_eq!(d.meta.encoding, "Shift_JIS");
        assert!(d.confident);
        assert_eq!(count_replacement(&d.text), 0);
        // UTF-8 を指定して読むと、デコードできないバイトが置換文字になる(文字化けの検知材料)
        let forced = decode_detailed(&sjis, Some("utf-8")).unwrap();
        assert!(count_replacement(&forced.text) > 0);
        // 正しい UTF-8 は常に自信あり
        assert!(
            decode_detailed("日本語".as_bytes(), None)
                .unwrap()
                .confident
        );
    }

    #[test]
    fn path_info_distinguishes_text_binary_dir_and_missing() {
        let d = tempfile::tempdir().unwrap();
        let text = d.path().join("a.txt");
        let bin = d.path().join("b.bin");
        fs::write(&text, "hello").unwrap();
        fs::write(&bin, [b'M', b'Z', 0, 0, 0x90]).unwrap();
        assert_eq!(
            info_of(&text),
            PathInfo {
                kind: "file",
                size: 5,
                binary: false
            }
        );
        assert!(info_of(&bin).binary);
        assert_eq!(info_of(d.path()).kind, "dir");
        assert_eq!(info_of(&d.path().join("none")).kind, "missing");
        // UTF-16 は NUL を含むが BOM があるのでテキスト扱い
        assert!(!looks_binary(&[0xFF, 0xFE, b'a', 0]));
    }

    #[test]
    fn longest_line_is_measured_without_the_newline() {
        assert_eq!(longest_line_bytes(""), 0);
        assert_eq!(longest_line_bytes("ab\ncde\nf"), 3);
        assert_eq!(longest_line_bytes("日本\nx"), 6); // バイト数
        assert_eq!(longest_line_bytes(&"a".repeat(5000)), 5000);
    }

    #[test]
    fn risk_scan_does_not_load_the_file_into_a_string() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("large-line.txt");
        fs::write(&p, b"abc\ndefgh").unwrap();
        assert_eq!(
            risk_of(&p).unwrap(),
            FileRisk {
                size: 9,
                longest_line_bytes: 5
            }
        );
    }

    #[test]
    fn stamp_changes_when_file_changes_and_is_none_when_missing() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.txt");
        assert!(stamp_of(&p).is_none());
        atomic_write(&p, b"one").unwrap();
        let a = stamp_of(&p).unwrap();
        assert_eq!(a.len, 3);
        atomic_write(&p, b"three").unwrap();
        assert_ne!(stamp_of(&p).unwrap(), a);
    }

    #[test]
    fn atomic_write_replaces_and_leaves_no_tmp() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.txt");
        atomic_write(&p, b"one").unwrap();
        atomic_write(&p, b"two").unwrap();
        assert_eq!(fs::read(&p).unwrap(), b"two");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn the_replacement_encoding_is_refused() {
        assert!(encoding_for_label("hz-gb-2312").is_none());
        assert!(encoding_for_label("utf-8").is_some() && encoding_for_label("shift_jis").is_some());
        assert!(decode_detailed(b"abc", Some("hz-gb-2312")).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn atomic_write_keeps_alternate_data_streams() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.txt");
        fs::write(&p, b"one").unwrap();
        let stream = format!("{}:zone", p.display());
        fs::write(&stream, b"keep me").unwrap();
        atomic_write(&p, b"two").unwrap();
        assert_eq!(fs::read(&p).unwrap(), b"two");
        assert_eq!(fs::read(&stream).unwrap(), b"keep me");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
