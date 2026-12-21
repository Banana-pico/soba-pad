//! セッション(開いていたタブ)と未保存内容のバックアップの保存・復元。
//!
//! `<app_data>/session/session.json` にタブ一覧、未保存タブの本文は `<id>.txt` に UTF-8 で保存する。
//! 保存はすべてアトミック書き込み。保存のたびに不要になったバックアップを掃除する。

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::file::{FileError, FileMeta, atomic_write, unframe};

const MANIFEST: &str = "session.json";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SessionTab {
    pub id: u32,
    pub path: Option<String>,
    pub meta: FileMeta,
    pub dirty: bool,
    pub cursor: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub tabs: Vec<SessionTab>,
    pub active: usize,
}

fn backup_name(id: u32) -> String {
    format!("{id}.txt")
}

/// 未保存タブ 1 つの本文を保存する。変更があったタブだけ呼ぶ(巨大ファイルで毎回全タブを書かないため)。
pub fn write_backup(dir: &Path, id: u32, text: &[u8]) -> Result<(), FileError> {
    fs::create_dir_all(dir)?;
    atomic_write(&dir.join(backup_name(id)), text)?;
    Ok(())
}

/// マニフェストを書き、未保存でなくなったタブのバックアップを掃除する。
/// バックアップ(`write_backup`)は必ずこの前に書き終えておく(途中で落ちても整合が取れる)。
pub fn write_session(dir: &Path, session: &Session) -> Result<(), FileError> {
    fs::create_dir_all(dir)?;
    let json =
        serde_json::to_vec_pretty(session).map_err(|e| FileError::Io(std::io::Error::other(e)))?;
    atomic_write(&dir.join(MANIFEST), &json)?;
    let keep: HashSet<String> = session
        .tabs
        .iter()
        .filter(|t| t.dirty)
        .map(|t| backup_name(t.id))
        .collect();
    for entry in fs::read_dir(dir)?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(".txt") && !keep.contains(&name) {
            let _ = fs::remove_file(entry.path());
        }
    }
    Ok(())
}

pub fn read_session(dir: &Path) -> Result<Option<Session>, FileError> {
    let bytes = match fs::read(dir.join(MANIFEST)) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    // 壊れたマニフェストは無視して新規起動(バックアップ本文は残す)
    Ok(serde_json::from_slice::<Session>(crate::file::strip_bom(&bytes)).ok())
}

pub fn read_backup(dir: &Path, id: u32) -> Option<Vec<u8>> {
    fs::read(dir.join(backup_name(id))).ok()
}

fn session_dir(app: &crate::compat::App) -> Result<PathBuf, FileError> {
    crate::compat::app_data_dir(app)
        .map(|d| d.join("session"))
        .map_err(|e| FileError::Io(std::io::Error::other(e)))
}

#[derive(Deserialize)]
struct BackupHeader {
    id: u32,
}

/// `save_backup` の本体(UI 非依存)
pub fn save_backup_bytes(app: &crate::compat::App, data: &[u8]) -> Result<(), FileError> {
    let (header, body) = unframe(data)?;
    let h: BackupHeader = serde_json::from_slice(header)
        .map_err(|_| FileError::Io(std::io::Error::other("ヘッダが不正です")))?;
    write_backup(&session_dir(app)?, h.id, body)
}

pub fn save_session(app: crate::compat::App, session: Session) -> Result<(), FileError> {
    write_session(&session_dir(&app)?, &session)
}

pub fn load_session(app: crate::compat::App) -> Result<Option<Session>, FileError> {
    read_session(&session_dir(&app)?)
}

/// 未保存タブの本文。バックアップが無ければ NotFound(フロントはそのタブを復元しない)
pub fn load_backup(app: crate::compat::App, id: u32) -> Result<crate::compat::Bin, FileError> {
    read_backup(&session_dir(&app)?, id)
        .map(crate::compat::bin)
        .ok_or_else(|| FileError::Io(std::io::ErrorKind::NotFound.into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file::LineEnding;

    fn tab(id: u32, dirty: bool) -> SessionTab {
        SessionTab {
            id,
            path: None,
            meta: FileMeta {
                encoding: "UTF-8".into(),
                bom: false,
                line_ending: LineEnding::Lf,
                mixed_line_endings: false,
            },
            dirty,
            cursor: 3,
        }
    }

    #[test]
    fn roundtrip_and_cleanup() {
        let d = tempfile::tempdir().unwrap();
        let s = Session {
            tabs: vec![tab(1, true), tab(2, true)],
            active: 1,
        };
        write_backup(d.path(), 1, "あ".as_bytes()).unwrap();
        write_backup(d.path(), 2, b"b").unwrap();
        write_session(d.path(), &s).unwrap();
        assert_eq!(read_session(d.path()).unwrap().unwrap(), s);
        assert_eq!(read_backup(d.path(), 1).unwrap(), "あ".as_bytes());

        // タブ2が保存済みになったらバックアップが消える。タブ1は書き直さなくても残る
        let s2 = Session {
            tabs: vec![tab(1, true), tab(2, false)],
            active: 0,
        };
        write_session(d.path(), &s2).unwrap();
        assert!(!d.path().join("2.txt").exists());
        assert_eq!(read_backup(d.path(), 1).unwrap(), "あ".as_bytes());
        assert!(read_backup(d.path(), 2).is_none());
    }

    #[test]
    fn missing_or_corrupt_manifest_is_none() {
        let d = tempfile::tempdir().unwrap();
        assert!(read_session(d.path()).unwrap().is_none());
        fs::write(d.path().join(MANIFEST), b"{broken").unwrap();
        assert!(read_session(d.path()).unwrap().is_none());
    }
}
