//! ユーザー定義の配色テーマ(`<app_data>/themes/*.json`)。
//!
//! 中身の検証・既定色での補完はフロント側で行う。ここはファイルの列挙・安全な書き出し・フォルダを開く役。
//! 既存ファイルは絶対に上書きしない(重複時は連番を付ける)。

use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::file::{FileError, atomic_write};

const MAX_FILES: usize = 100;
const MAX_BYTES: u64 = 256 * 1024;

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct UserThemeFile {
    pub file: String,
    pub json: String,
}

fn themes_dir(app: &crate::compat::App) -> Result<PathBuf, FileError> {
    crate::compat::app_data_dir(app)
        .map(|d| d.join("themes"))
        .map_err(|e| FileError::Io(std::io::Error::other(e)))
}

pub fn list_files(dir: &Path) -> Vec<UserThemeFile> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut v: Vec<UserThemeFile> = rd
        .flatten()
        .filter(|e| {
            let p = e.path();
            p.extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("json"))
                && e.metadata()
                    .is_ok_and(|m| m.is_file() && m.len() <= MAX_BYTES)
        })
        .filter_map(|e| {
            Some(UserThemeFile {
                file: e.file_name().to_string_lossy().into_owned(),
                // BOM 付き(Windows のメモ帳で保存したもの)でも JSON として読めるように外す
                json: String::from_utf8_lossy(crate::file::strip_bom(&fs::read(e.path()).ok()?))
                    .into_owned(),
            })
        })
        .collect();
    v.sort_by(|a, b| a.file.cmp(&b.file));
    v.truncate(MAX_FILES);
    v
}

/// ファイル名に使える文字だけ残す(パス区切り・予約文字を除く)。空なら "theme"。
fn safe_stem(name: &str) -> String {
    let s: String = name
        .trim_end_matches(".json")
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | ' '))
        .take(60)
        .collect();
    let s = s.trim().to_string();
    if s.is_empty() { "theme".into() } else { s }
}

/// 既存ファイルを上書きしない保存。実際に書いたファイル名を返す。
pub fn save_new(dir: &Path, name: &str, json: &str) -> Result<String, FileError> {
    fs::create_dir_all(dir)?;
    let stem = safe_stem(name);
    let mut n = 1;
    loop {
        let file = if n == 1 {
            format!("{stem}.json")
        } else {
            format!("{stem}-{n}.json")
        };
        let path = dir.join(&file);
        if !path.exists() {
            atomic_write(&path, json.as_bytes())?;
            return Ok(file);
        }
        n += 1;
    }
}

pub fn list_user_themes(app: crate::compat::App) -> Result<Vec<UserThemeFile>, FileError> {
    Ok(list_files(&themes_dir(&app)?))
}

pub fn save_user_theme(
    app: crate::compat::App,
    name: String,
    json: String,
) -> Result<String, FileError> {
    save_new(&themes_dir(&app)?, &name, &json)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_stem_strips_path_tricks() {
        assert_eq!(safe_stem("../../evil"), "evil");
        assert_eq!(safe_stem("a/b\\c:d.json"), "abcd");
        assert_eq!(safe_stem("私のテーマ"), "私のテーマ");
        assert_eq!(safe_stem("???"), "theme");
    }

    #[test]
    fn save_never_overwrites() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(save_new(d.path(), "my", "{\"a\":1}").unwrap(), "my.json");
        assert_eq!(save_new(d.path(), "my", "{\"a\":2}").unwrap(), "my-2.json");
        assert_eq!(
            fs::read_to_string(d.path().join("my.json")).unwrap(),
            "{\"a\":1}"
        );
    }

    #[test]
    fn theme_json_saved_with_a_bom_is_returned_without_it() {
        let d = tempfile::tempdir().unwrap();
        let mut b = vec![0xEF, 0xBB, 0xBF];
        b.extend_from_slice(br#"{"name":"x"}"#);
        fs::write(d.path().join("t.json"), b).unwrap();
        assert_eq!(list_files(d.path())[0].json, r#"{"name":"x"}"#);
    }

    #[test]
    fn list_skips_non_json_and_oversized() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("b.json"), "{}").unwrap();
        fs::write(d.path().join("a.JSON"), "{}").unwrap();
        fs::write(d.path().join("c.txt"), "x").unwrap();
        fs::write(
            d.path().join("big.json"),
            vec![b' '; (MAX_BYTES + 1) as usize],
        )
        .unwrap();
        let names: Vec<_> = list_files(d.path()).into_iter().map(|f| f.file).collect();
        assert_eq!(names, ["a.JSON", "b.json"]);
        assert!(list_files(&d.path().join("none")).is_empty());
    }
}
