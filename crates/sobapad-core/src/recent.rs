//! 最近使ったファイルの一覧(`<app_data>/recent.json`)。新しい順、重複なし、最大件数あり。

use std::fs;
use std::path::{Path, PathBuf};

use crate::file::{FileError, atomic_write};

const FILE: &str = "recent.json";
pub const MAX_RECENT: usize = 30;

/// 空文字・制御文字入り・重複を除き、先頭 MAX_RECENT 件に絞る(順序は保つ)
pub fn sanitize(list: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for p in list {
        if p.trim().is_empty() || p.chars().any(char::is_control) || out.contains(&p) {
            continue;
        }
        out.push(p);
        if out.len() >= MAX_RECENT {
            break;
        }
    }
    out
}

pub fn read_recent(dir: &Path) -> Vec<String> {
    fs::read(dir.join(FILE))
        .ok()
        .and_then(|b| serde_json::from_slice::<Vec<String>>(crate::file::strip_bom(&b)).ok())
        .map(sanitize)
        .unwrap_or_default()
}

pub fn write_recent(dir: &Path, list: Vec<String>) -> Result<(), FileError> {
    fs::create_dir_all(dir)?;
    let json = serde_json::to_vec_pretty(&sanitize(list))
        .map_err(|e| FileError::Io(std::io::Error::other(e)))?;
    atomic_write(&dir.join(FILE), &json)?;
    Ok(())
}

fn dir(app: &crate::compat::App) -> Result<PathBuf, FileError> {
    crate::compat::app_data_dir(app).map_err(|e| FileError::Io(std::io::Error::other(e)))
}

pub fn load_recent(app: crate::compat::App) -> Result<Vec<String>, FileError> {
    Ok(read_recent(&dir(&app)?))
}

pub fn save_recent(app: crate::compat::App, list: Vec<String>) -> Result<(), FileError> {
    write_recent(&dir(&app)?, list)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_dedupes_limits_and_keeps_order() {
        let mut v = vec![
            "a".to_string(),
            "".into(),
            "b".into(),
            "a".into(),
            "c\n".into(),
        ];
        v.extend((0..50).map(|i| format!("f{i}")));
        let s = sanitize(v);
        assert_eq!(&s[..3], ["a", "b", "f0"]);
        assert_eq!(s.len(), MAX_RECENT);
    }

    #[test]
    fn recent_json_with_a_bom_is_still_read() {
        let d = tempfile::tempdir().unwrap();
        let mut b = vec![0xEF, 0xBB, 0xBF];
        b.extend_from_slice(br#"["a.txt"]"#);
        fs::write(d.path().join(FILE), b).unwrap();
        assert_eq!(read_recent(d.path()), ["a.txt"]);
    }

    #[test]
    fn roundtrip_and_corrupt_file() {
        let d = tempfile::tempdir().unwrap();
        assert!(read_recent(d.path()).is_empty());
        write_recent(d.path(), vec!["x".into(), "y".into()]).unwrap();
        assert_eq!(read_recent(d.path()), ["x", "y"]);
        fs::write(d.path().join(FILE), b"{oops").unwrap();
        assert!(read_recent(d.path()).is_empty());
    }
}
