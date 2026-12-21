//! インストール済みフォントの列挙。
//!
//! フォントフォルダ内のファイル(ttf/otf/ttc/otc)の name / post / cmap を読み、
//! ファミリ名・等幅か・日本語(「あ」)を含むかを返す。結果はプロセス内でキャッシュする。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use read_fonts::types::NameId;
use read_fonts::{FileRef, FontRef, TableProvider};
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemFont {
    pub name: String,
    pub monospaced: bool,
    pub japanese: bool,
}

pub fn font_dirs() -> Vec<PathBuf> {
    let mut v = Vec::new();
    #[cfg(windows)]
    {
        if let Some(w) = std::env::var_os("WINDIR") {
            v.push(PathBuf::from(w).join("Fonts"));
        }
        if let Some(l) = std::env::var_os("LOCALAPPDATA") {
            // ユーザー単位でインストールしたフォント
            v.push(PathBuf::from(l).join("Microsoft/Windows/Fonts"));
        }
    }
    #[cfg(not(windows))]
    {
        v.push(PathBuf::from("/usr/share/fonts"));
        v.push(PathBuf::from("/Library/Fonts"));
        if let Some(h) = std::env::var_os("HOME") {
            v.push(PathBuf::from(h).join(".fonts"));
            v.push(PathBuf::from(h).join(".local/share/fonts"));
        }
    }
    v
}

fn collect_files(dir: &Path, out: &mut Vec<PathBuf>, depth: u32) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            if depth < 4 {
                collect_files(&p, out, depth + 1);
            }
        } else if p.extension().and_then(|x| x.to_str()).is_some_and(|x| {
            matches!(
                x.to_ascii_lowercase().as_str(),
                "ttf" | "otf" | "ttc" | "otc"
            )
        }) {
            out.push(p);
        }
    }
}

/// ファミリ名: タイポグラフィックファミリ(16) → ファミリ(1) の順。英語名を優先する。
fn family_name(font: &FontRef) -> Option<String> {
    let name = font.name().ok()?;
    let data = name.string_data();
    let pick = |id: NameId| {
        let mut fallback = None;
        for r in name.name_record() {
            // プラットフォーム 3 = Windows
            if r.name_id() != id || r.platform_id() != 3 {
                continue;
            }
            let Ok(s) = r.string(data) else { continue };
            let s: String = s.chars().collect();
            if r.language_id() == 0x0409 {
                return Some(s);
            }
            fallback.get_or_insert(s);
        }
        fallback
    };
    pick(NameId::TYPOGRAPHIC_FAMILY_NAME).or_else(|| pick(NameId::FAMILY_NAME))
}

/// 1 ファイル(コレクションなら全フェイス)から情報を取り出す。壊れたファイルは無視。
pub fn inspect(data: &[u8]) -> Vec<SystemFont> {
    let fonts: Vec<FontRef> = match FileRef::new(data) {
        Ok(FileRef::Font(f)) => vec![f],
        Ok(FileRef::Collection(c)) => (0..c.len()).filter_map(|i| c.get(i).ok()).collect(),
        Err(_) => return Vec::new(),
    };
    fonts
        .into_iter()
        .filter_map(|font| {
            let name = family_name(&font)?;
            // 縦書き用(@付き)や空の名前は除く
            if name.starts_with('@') || name.trim().is_empty() {
                return None;
            }
            Some(SystemFont {
                name,
                monospaced: font.post().is_ok_and(|p| p.is_fixed_pitch() != 0),
                japanese: font
                    .cmap()
                    .ok()
                    .and_then(|c| c.map_codepoint('あ'))
                    .is_some(),
            })
        })
        .collect()
}

pub fn scan(dirs: &[PathBuf]) -> Vec<SystemFont> {
    let mut files = Vec::new();
    for d in dirs {
        collect_files(d, &mut files, 0);
    }
    let next = AtomicUsize::new(0);
    let found: Mutex<BTreeMap<String, SystemFont>> = Mutex::new(BTreeMap::new());
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get().min(8));
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(p) = files.get(i) else { break };
                    let Ok(data) = fs::read(p) else { continue };
                    for f in inspect(&data) {
                        if let Ok(mut m) = found.lock() {
                            // 同じファミリの複数ウェイトは「どれかが等幅/日本語対応なら」で統合
                            let e = m.entry(f.name.to_lowercase()).or_insert_with(|| f.clone());
                            e.monospaced |= f.monospaced;
                            e.japanese |= f.japanese;
                        }
                    }
                }
            });
        }
    });
    found
        .into_inner()
        .map(|m| m.into_values().collect())
        .unwrap_or_default()
}

static CACHE: OnceLock<Vec<SystemFont>> = OnceLock::new();

/// 同期版(ネイティブ版用): フォント一覧を返す。初回だけディスクを走査する
pub fn system_fonts() -> Vec<SystemFont> {
    CACHE.get_or_init(|| scan(&font_dirs())).clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn garbage_and_empty_dirs_are_ignored() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("broken.ttf"), b"not a font").unwrap();
        fs::write(d.path().join("note.txt"), b"x").unwrap();
        assert!(scan(&[d.path().to_path_buf()]).is_empty());
        assert!(scan(&[d.path().join("missing")]).is_empty());
        assert!(inspect(b"").is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn reads_real_windows_fonts() {
        let dir = PathBuf::from(std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into()))
            .join("Fonts");
        let Ok(data) = fs::read(dir.join("consola.ttf")) else {
            return;
        };
        let f = inspect(&data);
        assert!(
            f.iter()
                .any(|x| x.name == "Consolas" && x.monospaced && !x.japanese),
            "{f:?}"
        );
        if let Ok(data) = fs::read(dir.join("msgothic.ttc")) {
            let f = inspect(&data);
            assert!(
                f.iter().any(|x| x.name == "MS Gothic" && x.japanese),
                "{f:?}"
            );
        }
    }

    /// 実機確認用: `cargo test scan_this_machine -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn scan_this_machine() {
        let t = std::time::Instant::now();
        let f = scan(&font_dirs());
        let mono = f.iter().filter(|x| x.monospaced).count();
        let ja = f.iter().filter(|x| x.japanese).count();
        println!(
            "{} families (mono {mono}, ja {ja}) in {:?}",
            f.len(),
            t.elapsed()
        );
        for x in f.iter().filter(|x| x.monospaced) {
            println!("  mono: {} ja={}", x.name, x.japanese);
        }
    }
}
