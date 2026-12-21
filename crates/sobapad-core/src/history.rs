//! 保存履歴(世代保存)。ファイルを上書き保存する直前に、ディスク上にある旧い内容を退避する。
//!
//! `<app_data>/history/<パスのキー>/<unix ミリ秒>.bak` にバイト列のまま保存するので、エンコーディングも改行も
//! 完全に元のまま復元できる。世代数・サイズに上限があり、超えたら古いものから消す。

use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::file::{FileError, atomic_write};

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// 1 ファイルあたりに残す世代数
    pub versions: usize,
    /// 1 ファイルあたりの合計サイズ
    pub per_file_bytes: u64,
    /// 履歴全体の合計サイズ
    pub total_bytes: u64,
    /// 1 回に退避できる最大サイズ(これを超えるファイルは退避せず警告する)
    pub max_snapshot_bytes: u64,
}

const MB: u64 = 1024 * 1024;
pub const DEFAULT_LIMITS: Limits = Limits {
    versions: 30,
    per_file_bytes: 200 * MB,
    total_bytes: 2048 * MB,
    max_snapshot_bytes: 50 * MB,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Version {
    /// 退避した時刻(unix ミリ秒)。同時にバージョンの識別子
    pub id: u64,
    pub size: u64,
}

fn invalid(msg: &str) -> FileError {
    FileError::Io(std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        msg.to_string(),
    ))
}

/// パスから履歴フォルダ名を作る(Windows は大文字小文字・区切り文字を区別しないので正規化する)。FNV-1a 64bit。
pub fn key_of(path: &str) -> String {
    let norm: String = path.to_lowercase().replace('/', "\\");
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in norm.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

fn file_dir(root: &Path, path: &Path) -> PathBuf {
    root.join(key_of(&path.to_string_lossy()))
}

fn version_name(id: u64) -> String {
    format!("{id}.bak")
}

/// フォルダ内の版を新しい順に返す
fn versions_in(dir: &Path) -> Vec<Version> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut v: Vec<Version> = rd
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let id: u64 = name.strip_suffix(".bak")?.parse().ok()?;
            Some(Version {
                id,
                size: e.metadata().ok()?.len(),
            })
        })
        .collect();
    v.sort_by_key(|a| std::cmp::Reverse(a.id));
    v
}

pub fn list(root: &Path, path: &Path) -> Vec<Version> {
    versions_in(&file_dir(root, path))
}

pub fn read(root: &Path, path: &Path, id: u64) -> Result<Vec<u8>, FileError> {
    Ok(fs::read(file_dir(root, path).join(version_name(id)))?)
}

fn prune_file(dir: &Path, lim: &Limits) {
    let vs = versions_in(dir); // 新しい順
    let mut total: u64 = 0;
    for (i, v) in vs.iter().enumerate() {
        total += v.size;
        // 最新の 1 版は、サイズ上限に引っかかっても必ず残す
        if i >= lim.versions || (i > 0 && total > lim.per_file_bytes) {
            let _ = fs::remove_file(dir.join(version_name(v.id)));
        }
    }
}

fn prune_total(root: &Path, lim: &Limits) {
    let Ok(rd) = fs::read_dir(root) else { return };
    let mut all: Vec<(u64, u64, PathBuf)> = Vec::new(); // (id, size, フォルダ)
    for d in rd.flatten().filter(|e| e.path().is_dir()) {
        for v in versions_in(&d.path()) {
            all.push((v.id, v.size, d.path()));
        }
    }
    let mut total: u64 = all.iter().map(|x| x.1).sum();
    all.sort_by_key(|x| x.0); // 古い順
    for (id, size, dir) in all {
        if total <= lim.total_bytes {
            break;
        }
        if fs::remove_file(dir.join(version_name(id))).is_ok() {
            total = total.saturating_sub(size);
        }
    }
}

/// `path` を `new_bytes` で上書きする前に、現在のディスク上の内容を退避する。
/// 退避したときはその版の id を返す。新規ファイル・空ファイル・内容が変わらない・直近の版と同一のときは何もしない。
pub fn snapshot(
    root: &Path,
    path: &Path,
    new_bytes: &[u8],
    now_ms: u64,
    lim: &Limits,
) -> Result<Option<u64>, FileError> {
    let Ok(meta) = fs::metadata(path) else {
        return Ok(None); // 新規保存: 退避するものがない
    };
    if meta.len() == 0 {
        return Ok(None);
    }
    if meta.len() > lim.max_snapshot_bytes {
        return Err(invalid(
            "ファイルが大きいため、旧い版を履歴に残しませんでした",
        ));
    }
    let old = fs::read(path)?;
    if old == new_bytes {
        return Ok(None);
    }
    let dir = file_dir(root, path);
    fs::create_dir_all(&dir)?;
    if let Some(latest) = versions_in(&dir).first()
        && fs::read(dir.join(version_name(latest.id))).is_ok_and(|b| b == old)
    {
        return Ok(None);
    }
    let mut id = now_ms;
    while dir.join(version_name(id)).exists() {
        id += 1;
    }
    atomic_write(&dir.join(version_name(id)), &old)?;
    // どのファイルの履歴かを後から辿れるように元のパスを書いておく
    atomic_write(&dir.join("path.txt"), path.to_string_lossy().as_bytes())?;
    prune_file(&dir, lim);
    prune_total(root, lim);
    Ok(Some(id))
}

impl Limits {
    /// 設定(世代数・MB 単位の上限)から作る。1 回の退避の上限は 50MB(1 ファイルの上限が小さければそれ以下)
    pub fn from_settings(s: &crate::settings::Settings) -> Self {
        let per_file = u64::from(s.history_per_file_mb) * MB;
        Limits {
            versions: s.history_versions as usize,
            per_file_bytes: per_file,
            total_bytes: u64::from(s.history_total_mb) * MB,
            max_snapshot_bytes: per_file.min(DEFAULT_LIMITS.max_snapshot_bytes),
        }
    }
}

pub fn history_dir(app: &crate::compat::App) -> Result<PathBuf, FileError> {
    crate::compat::app_data_dir(app)
        .map(|d| d.join("history"))
        .map_err(|e| FileError::Io(std::io::Error::other(e)))
}

pub fn list_history(app: crate::compat::App, path: String) -> Result<Vec<Version>, FileError> {
    Ok(list(&history_dir(&app)?, Path::new(&path)))
}

/// 過去の版の本文(`open_file` と同じバイナリ形式。エンコーディングは自動判定)
pub fn read_history(
    app: crate::compat::App,
    path: String,
    id: u64,
) -> Result<crate::compat::Bin, FileError> {
    let bytes = read(&history_dir(&app)?, Path::new(&path), id)?;
    crate::file::opened_response(&path, &bytes, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SMALL: Limits = Limits {
        versions: 3,
        per_file_bytes: 1000,
        total_bytes: 10_000,
        max_snapshot_bytes: 100,
    };

    fn setup() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("hist");
        let file = d.path().join("doc.txt");
        (d, root, file)
    }

    #[test]
    fn snapshots_the_old_content_not_the_new() {
        let (_d, root, file) = setup();
        fs::write(&file, b"old").unwrap();
        let id = snapshot(&root, &file, b"new", 1000, &SMALL)
            .unwrap()
            .unwrap();
        assert_eq!(read(&root, &file, id).unwrap(), b"old");
        assert_eq!(list(&root, &file), [Version { id: 1000, size: 3 }]);
    }

    #[test]
    fn nothing_to_snapshot_for_new_empty_or_unchanged_files() {
        let (_d, root, file) = setup();
        assert_eq!(snapshot(&root, &file, b"x", 1, &SMALL).unwrap(), None); // 新規
        fs::write(&file, b"").unwrap();
        assert_eq!(snapshot(&root, &file, b"x", 2, &SMALL).unwrap(), None); // 空
        fs::write(&file, b"same").unwrap();
        assert_eq!(snapshot(&root, &file, b"same", 3, &SMALL).unwrap(), None); // 変化なし
        assert!(list(&root, &file).is_empty());
    }

    #[test]
    fn identical_to_latest_version_is_not_duplicated() {
        let (_d, root, file) = setup();
        fs::write(&file, b"v1").unwrap();
        snapshot(&root, &file, b"v2", 10, &SMALL).unwrap();
        // 保存に失敗して同じ内容のまま再保存したような場合
        assert_eq!(snapshot(&root, &file, b"v3", 20, &SMALL).unwrap(), None);
        assert_eq!(list(&root, &file).len(), 1);
    }

    #[test]
    fn keeps_only_the_newest_versions() {
        let (_d, root, file) = setup();
        for i in 0..6u64 {
            fs::write(&file, format!("content {i}")).unwrap();
            snapshot(&root, &file, b"next", 100 + i, &SMALL).unwrap();
        }
        let ids: Vec<u64> = list(&root, &file).iter().map(|v| v.id).collect();
        assert_eq!(ids, [105, 104, 103]); // 新しい順に 3 世代だけ
    }

    #[test]
    fn per_file_size_cap_keeps_at_least_the_latest() {
        let (_d, root, file) = setup();
        let big = Limits {
            versions: 10,
            per_file_bytes: 50,
            total_bytes: 10_000,
            max_snapshot_bytes: 100,
        };
        for i in 0..3u64 {
            fs::write(&file, vec![b'a' + u8::try_from(i).unwrap(); 40]).unwrap();
            snapshot(&root, &file, b"next", 1 + i, &big).unwrap();
        }
        assert_eq!(
            list(&root, &file).len(),
            1,
            "40B を 2 つ持つと 50B を超える"
        );
        assert_eq!(list(&root, &file)[0].id, 3);
    }

    #[test]
    fn total_cap_removes_oldest_across_files() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("hist");
        let lim = Limits {
            versions: 10,
            per_file_bytes: 1000,
            total_bytes: 100,
            max_snapshot_bytes: 100,
        };
        let (a, b) = (d.path().join("a.txt"), d.path().join("b.txt"));
        fs::write(&a, vec![b'a'; 60]).unwrap();
        snapshot(&root, &a, b"x", 1, &lim).unwrap();
        fs::write(&b, vec![b'b'; 60]).unwrap();
        snapshot(&root, &b, b"x", 2, &lim).unwrap(); // 合計 120B > 100B → 古い a の版が消える
        assert!(list(&root, &a).is_empty());
        assert_eq!(list(&root, &b).len(), 1);
    }

    #[test]
    fn oversized_file_warns_instead_of_silently_skipping() {
        let (_d, root, file) = setup();
        fs::write(&file, vec![b'z'; 101]).unwrap();
        assert!(snapshot(&root, &file, b"x", 1, &SMALL).is_err());
        assert!(list(&root, &file).is_empty());
    }

    #[test]
    fn key_ignores_case_and_separators() {
        assert_eq!(key_of("D:/Work/Memo.TXT"), key_of("d:\\work\\memo.txt"));
        assert_ne!(key_of("d:\\a.txt"), key_of("d:\\b.txt"));
    }

    #[test]
    fn limits_follow_the_settings() {
        let s = crate::settings::Settings {
            history_versions: 7,
            history_per_file_mb: 20,
            history_total_mb: 300,
            ..crate::settings::Settings::default()
        };
        let l = Limits::from_settings(&s);
        assert_eq!(
            (l.versions, l.per_file_bytes, l.total_bytes),
            (7, 20 * MB, 300 * MB)
        );
        assert_eq!(l.max_snapshot_bytes, 20 * MB); // 1 ファイルの上限より大きくならない
        assert_eq!(
            Limits::from_settings(&crate::settings::Settings::default()).max_snapshot_bytes,
            50 * MB
        );
    }

    #[test]
    fn same_millisecond_gets_a_distinct_id() {
        let (_d, root, file) = setup();
        fs::write(&file, b"one").unwrap();
        let a = snapshot(&root, &file, b"x", 500, &SMALL).unwrap().unwrap();
        fs::write(&file, b"two").unwrap();
        let b = snapshot(&root, &file, b"y", 500, &SMALL).unwrap().unwrap();
        assert_ne!(a, b);
    }
}
