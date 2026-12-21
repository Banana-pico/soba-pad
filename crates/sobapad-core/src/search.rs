//! 複数ファイル検索(Find in Files)。
//!
//! フォルダを再帰的に歩き、ファイルごとにエンコーディングを判定してから行単位で照合する。
//! バイナリ・巨大ファイル・`.git` などは飛ばす。ファイル単位で並列処理し、中止要求に応じて打ち切る。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};

use crate::file::{FileError, decode_as};

pub const MAX_HITS: usize = 5000;
const MAX_FILE_BYTES: u64 = 10 * 1024 * 1024;
const MAX_DEPTH: u32 = 30;
const SNIPPET_CHARS: usize = 300;
const SKIP_DIRS: &[&str] = &[
    ".git",
    ".svn",
    ".hg",
    "node_modules",
    "target",
    "dist",
    ".vs",
    ".idea",
    "__pycache__",
];

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchOptions {
    pub query: String,
    pub regex: bool,
    pub case_sensitive: bool,
    pub whole_word: bool,
    /// ファイル名の絞り込み(例: "*.ts, *.md")。空なら全ファイル
    pub include: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Hit {
    pub path: String,
    /// 1 始まり
    pub line: usize,
    /// 行頭からの UTF-16 オフセット(エディタ上の位置へ移動するため)
    pub col: usize,
    /// 表示用の行テキスト(長い行は一致箇所の周辺だけ)
    pub text: String,
    /// text 内の一致範囲(UTF-16 オフセット)
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResult {
    pub hits: Vec<Hit>,
    pub files_scanned: usize,
    /// バイナリ・巨大ファイルなどで飛ばした数
    pub files_skipped: usize,
    pub truncated: bool,
    pub cancelled: bool,
}

fn build_regex(o: &SearchOptions) -> Result<Regex, FileError> {
    let mut pat = if o.regex {
        o.query.clone()
    } else {
        regex::escape(&o.query)
    };
    if o.whole_word {
        pat = format!(r"\b(?:{pat})\b");
    }
    RegexBuilder::new(&pat)
        .case_insensitive(!o.case_sensitive)
        .size_limit(10 * 1024 * 1024)
        .build()
        .map_err(|e| {
            FileError::InvalidPattern(
                e.to_string()
                    .lines()
                    .last()
                    .unwrap_or("")
                    .trim()
                    .to_string(),
            )
        })
}

/// `*` と `?` だけのシンプルなワイルドカード照合(大文字小文字は無視)
fn wildcard(pat: &[char], name: &[char]) -> bool {
    match (pat.first(), name.first()) {
        (None, None) => true,
        (Some('*'), _) => {
            wildcard(&pat[1..], name) || (!name.is_empty() && wildcard(pat, &name[1..]))
        }
        (Some('?'), Some(_)) => wildcard(&pat[1..], &name[1..]),
        (Some(p), Some(n)) => p == n && wildcard(&pat[1..], &name[1..]),
        _ => false,
    }
}

fn include_matches(patterns: &[Vec<char>], file_name: &str) -> bool {
    if patterns.is_empty() {
        return true;
    }
    let n: Vec<char> = file_name.to_lowercase().chars().collect();
    patterns.iter().any(|p| wildcard(p, &n))
}

fn collect_files(root: &Path, patterns: &[Vec<char>], cancel: &AtomicBool) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![(root.to_path_buf(), 0u32)];
    while let Some((dir, depth)) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_symlink() {
                continue; // 循環を避ける
            }
            let name = e.file_name().to_string_lossy().into_owned();
            if ft.is_dir() {
                if depth < MAX_DEPTH && !SKIP_DIRS.contains(&name.as_str()) {
                    stack.push((e.path(), depth + 1));
                }
            } else if ft.is_file() && include_matches(patterns, &name) {
                out.push(e.path());
            }
        }
    }
    out.sort();
    out
}

fn u16len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// 1 行から全ての一致を取り出す。長い行は一致箇所の周辺だけを切り出す。
/// `cap` は、この呼び出しで `out` に溜めてよい上限(巨大なファイルでメモリを使い切らないため)。
/// 行の長さに比例する計算は一度だけにして、一致ごとには行わない。
fn hits_in_line(
    re: &Regex,
    path: &str,
    line_no: usize,
    line: &str,
    out: &mut Vec<Hit>,
    cap: usize,
    cancel: &AtomicBool,
) {
    let long = line.chars().count() > SNIPPET_CHARS;
    let chars: Vec<(usize, char)> = if long {
        line.char_indices().collect()
    } else {
        Vec::new()
    };
    let (mut last_byte, mut last_col) = (0usize, 0usize);
    for (k, m) in re.find_iter(line).enumerate() {
        if out.len() >= cap || (k % 1024 == 0 && cancel.load(Ordering::Relaxed)) {
            break;
        }
        if m.start() == m.end() {
            continue; // 空一致(`^` など)は結果に出しない
        }
        last_col += u16len(&line[last_byte..m.start()]);
        last_byte = m.start();
        let col = last_col;
        let (text, start, end) = if !long {
            (line.to_string(), col, col + u16len(m.as_str()))
        } else {
            let ci = chars.partition_point(|(b, _)| *b < m.start());
            let from = ci.saturating_sub(80);
            let to = (from + SNIPPET_CHARS).min(chars.len());
            let b0 = chars[from].0;
            let b1 = chars.get(to).map_or(line.len(), |c| c.0);
            let snippet = &line[b0..b1];
            let s = u16len(&line[b0..m.start()]);
            let e = (s + u16len(m.as_str())).min(u16len(snippet));
            (snippet.to_string(), s, e)
        };
        out.push(Hit {
            path: path.to_string(),
            line: line_no,
            col,
            text,
            start,
            end,
        });
    }
}

pub fn search_dir(
    root: &Path,
    o: &SearchOptions,
    cancel: &AtomicBool,
    max_hits: usize,
) -> Result<SearchResult, FileError> {
    if o.query.is_empty() {
        return Ok(SearchResult::default());
    }
    let re = build_regex(o)?;
    let patterns: Vec<Vec<char>> = o
        .include
        .split([',', ';', ' '])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_lowercase().chars().collect())
        .collect();
    let files = collect_files(root, &patterns, cancel);

    let next = AtomicUsize::new(0);
    let total_hits = AtomicUsize::new(0);
    let scanned = AtomicUsize::new(0);
    let skipped = AtomicUsize::new(0);
    let found: Mutex<Vec<(usize, Vec<Hit>)>> = Mutex::new(Vec::new());
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get().min(8));

    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                loop {
                    if cancel.load(Ordering::Relaxed)
                        || total_hits.load(Ordering::Relaxed) >= max_hits
                    {
                        break;
                    }
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(path) = files.get(i) else { break };
                    scanned.fetch_add(1, Ordering::Relaxed);
                    let too_big = fs::metadata(path).map_or(true, |m| m.len() > MAX_FILE_BYTES);
                    let Some(bytes) = (!too_big).then(|| fs::read(path).ok()).flatten() else {
                        skipped.fetch_add(1, Ordering::Relaxed);
                        continue;
                    };
                    // NUL を含み UTF-16 の BOM もないものはバイナリとみなす
                    if crate::file::looks_binary(&bytes) {
                        skipped.fetch_add(1, Ordering::Relaxed);
                        continue;
                    }
                    let Ok((text, _)) = decode_as(&bytes, None) else {
                        continue;
                    };
                    let p = path.to_string_lossy().into_owned();
                    let mut hits = Vec::new();
                    // このファイルで溜める上限: 全体の残り件数まで
                    let cap = max_hits
                        .saturating_sub(total_hits.load(Ordering::Relaxed))
                        .max(1);
                    for (n, line) in text.split('\n').enumerate() {
                        if hits.len() >= cap || (n % 4096 == 0 && cancel.load(Ordering::Relaxed)) {
                            break;
                        }
                        hits_in_line(&re, &p, n + 1, line, &mut hits, cap, cancel);
                    }
                    if !hits.is_empty() {
                        total_hits.fetch_add(hits.len(), Ordering::Relaxed);
                        if let Ok(mut f) = found.lock() {
                            f.push((i, hits));
                        }
                    }
                }
            });
        }
    });

    let mut groups = found.into_inner().unwrap_or_default();
    groups.sort_by_key(|(i, _)| *i); // ファイル順を安定させる
    let mut hits: Vec<Hit> = groups.into_iter().flat_map(|(_, h)| h).collect();
    let truncated = hits.len() > max_hits || total_hits.load(Ordering::Relaxed) >= max_hits;
    hits.truncate(max_hits);
    Ok(SearchResult {
        hits,
        files_scanned: scanned.load(Ordering::Relaxed).min(files.len()),
        files_skipped: skipped.load(Ordering::Relaxed),
        truncated,
        cancelled: cancel.load(Ordering::Relaxed),
    })
}

static CANCEL: AtomicBool = AtomicBool::new(false);

pub fn cancel_search() {
    CANCEL.store(true, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(q: &str) -> SearchOptions {
        SearchOptions {
            query: q.into(),
            regex: false,
            case_sensitive: false,
            whole_word: false,
            include: String::new(),
        }
    }
    fn run(dir: &Path, o: &SearchOptions) -> SearchResult {
        search_dir(dir, o, &AtomicBool::new(false), MAX_HITS).unwrap()
    }
    fn setup() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        fs::write(
            d.path().join("a.txt"),
            "hello world\nHello again\nnothing\n",
        )
        .unwrap();
        fs::create_dir(d.path().join("sub")).unwrap();
        fs::write(d.path().join("sub/b.md"), "say hello\r\nbye\r\n").unwrap();
        d
    }

    #[test]
    fn finds_across_files_with_line_and_col() {
        let d = setup();
        let r = run(d.path(), &opts("hello"));
        assert_eq!(r.hits.len(), 3);
        let first = &r.hits[0];
        assert!(first.path.ends_with("a.txt"));
        assert_eq!(
            (first.line, first.col, first.start, first.end),
            (1, 0, 0, 5)
        );
        let md = r.hits.iter().find(|h| h.path.ends_with("b.md")).unwrap();
        assert_eq!((md.line, md.col), (1, 4));
        assert_eq!(md.text, "say hello"); // CRLF でも行末に \r が残らない
    }

    #[test]
    fn case_word_regex_options() {
        let d = setup();
        assert_eq!(
            run(
                d.path(),
                &SearchOptions {
                    case_sensitive: true,
                    ..opts("hello")
                }
            )
            .hits
            .len(),
            2
        );
        fs::write(d.path().join("w.txt"), "cat concat cat\n").unwrap();
        assert_eq!(
            run(
                d.path(),
                &SearchOptions {
                    whole_word: true,
                    ..opts("cat")
                }
            )
            .hits
            .len(),
            2
        );
        let r = run(
            d.path(),
            &SearchOptions {
                regex: true,
                ..opts(r"^say\s+\w+")
            },
        );
        assert_eq!(r.hits.len(), 1);
    }

    #[test]
    fn invalid_regex_is_an_error_not_a_panic() {
        let d = setup();
        let e = search_dir(
            d.path(),
            &SearchOptions {
                regex: true,
                ..opts("(")
            },
            &AtomicBool::new(false),
            10,
        );
        assert!(matches!(e, Err(FileError::InvalidPattern(_))));
    }

    #[test]
    fn skips_binary_and_excluded_dirs_and_respects_include() {
        let d = setup();
        fs::write(d.path().join("bin.dat"), b"hello\0\0\0").unwrap();
        fs::create_dir(d.path().join("node_modules")).unwrap();
        fs::write(d.path().join("node_modules/x.js"), "hello").unwrap();
        let r = run(d.path(), &opts("hello"));
        assert_eq!(r.hits.len(), 3);
        assert_eq!(r.files_skipped, 1);
        let only_md = run(
            d.path(),
            &SearchOptions {
                include: "*.MD".into(),
                ..opts("hello")
            },
        );
        assert_eq!(only_md.hits.len(), 1);
    }

    #[test]
    fn searches_shift_jis_and_utf16_files() {
        let d = tempfile::tempdir().unwrap();
        let (sjis, _, _) = encoding_rs::SHIFT_JIS
            .encode("これは日本語のテキストです。\r\n検索したい言葉がここにある。\r\n");
        fs::write(d.path().join("sjis.txt"), &sjis).unwrap();
        let mut u16 = vec![0xFF, 0xFE];
        for u in "日本語の検索\n".encode_utf16() {
            u16.extend_from_slice(&u.to_le_bytes());
        }
        fs::write(d.path().join("u16.txt"), &u16).unwrap();
        let r = run(d.path(), &opts("検索"));
        assert_eq!(r.hits.len(), 2, "{:?}", r.hits);
    }

    #[test]
    fn utf16_columns_count_astral_chars_as_two() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("e.txt"), "😀x").unwrap();
        let h = &run(d.path(), &opts("x")).hits[0];
        assert_eq!((h.col, h.start, h.end), (2, 2, 3));
    }

    #[test]
    fn long_lines_are_windowed_around_the_match() {
        let d = tempfile::tempdir().unwrap();
        fs::write(
            d.path().join("min.js"),
            format!("{}NEEDLE{}", "a".repeat(1000), "b".repeat(1000)),
        )
        .unwrap();
        let h = &run(d.path(), &opts("NEEDLE")).hits[0];
        assert_eq!(h.col, 1000);
        assert!(h.text.chars().count() <= SNIPPET_CHARS);
        assert_eq!(&h.text[h.start..h.end], "NEEDLE");
    }

    #[test]
    fn hit_cap_truncates_and_cancel_stops() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("many.txt"), "x\n".repeat(100)).unwrap();
        let r = search_dir(d.path(), &opts("x"), &AtomicBool::new(false), 10).unwrap();
        assert_eq!(r.hits.len(), 10);
        assert!(r.truncated);
        let c = search_dir(d.path(), &opts("x"), &AtomicBool::new(true), 10).unwrap();
        assert!(c.cancelled && c.hits.is_empty());
    }

    #[test]
    fn a_single_huge_line_is_capped_and_linear() {
        let re = Regex::new("e").unwrap();
        let line = "e".repeat(200_000);
        let cancel = AtomicBool::new(false);
        let t = std::time::Instant::now();
        let mut out = Vec::new();
        hits_in_line(&re, "p", 1, &line, &mut out, 1000, &cancel);
        assert_eq!(out.len(), 1000);
        // before the fix, 100KB of matches took tens of seconds
        let mut many = Vec::new();
        hits_in_line(&re, "p", 1, &line, &mut many, 50_000, &cancel);
        assert_eq!(many.len(), 50_000);
        assert!(t.elapsed().as_secs() < 3, "{:?}", t.elapsed());
    }
}
