//! フォルダツリー用のディレクトリ一覧。1 階層ずつ(展開したときに)読む。

use std::fs;
use std::path::Path;

use serde::Serialize;

use crate::file::FileError;

/// 1 つのフォルダから返す最大件数(巨大なフォルダで固まらないように)
const MAX_ENTRIES: usize = 5000;

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DirEntry {
    pub name: String,
    pub is_dir: bool,
}

/// フォルダ → ファイルの順、それぞれ名前順(大文字小文字を無視)。シンボリックリンクは辿らない
pub fn list(dir: &Path) -> Result<(Vec<DirEntry>, bool), FileError> {
    let mut v: Vec<DirEntry> = fs::read_dir(dir)?
        .flatten()
        .filter_map(|e| {
            let ft = e.file_type().ok()?;
            if ft.is_symlink() {
                return None;
            }
            Some(DirEntry {
                name: e.file_name().to_string_lossy().into_owned(),
                is_dir: ft.is_dir(),
            })
        })
        .collect();
    v.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    let truncated = v.len() > MAX_ENTRIES;
    v.truncate(MAX_ENTRIES);
    Ok((v, truncated))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listing {
    pub entries: Vec<DirEntry>,
    pub truncated: bool,
}

pub fn list_dir(path: String) -> Result<Listing, FileError> {
    let (entries, truncated) = list(Path::new(&path))?;
    Ok(Listing { entries, truncated })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_first_then_files_each_sorted_case_insensitively() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("b.txt"), "").unwrap();
        fs::write(d.path().join("A.txt"), "").unwrap();
        fs::create_dir(d.path().join("zdir")).unwrap();
        fs::create_dir(d.path().join("Adir")).unwrap();
        let (v, t) = list(d.path()).unwrap();
        let names: Vec<_> = v.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["Adir", "zdir", "A.txt", "b.txt"]);
        assert!(!t);
        assert!(v[0].is_dir && !v[2].is_dir);
    }

    #[test]
    fn missing_folder_is_an_error() {
        assert!(list(Path::new("D:/definitely/not/here/xyz")).is_err());
    }
}
