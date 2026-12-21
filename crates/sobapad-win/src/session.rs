//! セッション(開いていたタブと未保存の本文)の保存・復元。形式は Tauri 版と同じ(sobapad_core::session)。
//! 保存・復元の中核はウィンドウ非依存の関数にしてあり、一時フォルダでテストできる。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use sobapad_core::file::{FileError, stamp_of};
use sobapad_core::session::{
    Session, SessionTab, read_backup, read_session, write_backup, write_session,
};

use crate::app::App;
use crate::doc::{Doc, bump_id};

/// 自動保存の状態
pub struct SessionState {
    /// 最後に保存した時点の指紋 / 直前のタイマーで見た指紋(編集が止まったかの判定用)
    pub saved_fp: u64,
    pub tick_fp: u64,
    pub saved_at: Instant,
    /// 文書 ID → バックアップへ書き出した時点の版番号(変わっていない本文は書き直さない)
    pub backed: HashMap<u32, u64>,
}

impl Default for SessionState {
    fn default() -> Self {
        SessionState {
            saved_fp: 0,
            tick_fp: 0,
            saved_at: Instant::now(),
            backed: HashMap::new(),
        }
    }
}

/// 未保存の本文を先に書き、そのあとでタブ一覧を書く(途中で落ちても整合が取れる)
pub fn snapshot(
    dir: &Path,
    docs: &[Doc],
    active: usize,
    backed: &mut HashMap<u32, u64>,
) -> Result<(), FileError> {
    for d in docs.iter().filter(|d| d.dirty) {
        if backed.get(&d.id) != Some(&d.rev) {
            write_backup(dir, d.id, d.rope.to_string().as_bytes())?;
            backed.insert(d.id, d.rev);
        }
    }
    let tabs = docs
        .iter()
        .map(|d| SessionTab {
            id: d.id,
            path: d.path.as_ref().map(|p| p.to_string_lossy().into_owned()),
            meta: d.meta.clone(),
            dirty: d.dirty,
            cursor: d.caret,
        })
        .collect();
    write_session(dir, &Session { tabs, active })
}

/// 保存済みのセッションから文書を作る。(文書, アクティブなタブ番号)。復元できるものがなければ None。
/// 本文のバックアップが無い未保存タブや、消えたファイルのタブは飛ばす。
pub fn restore(dir: &Path) -> Option<(Vec<Doc>, usize)> {
    let session = read_session(dir).ok().flatten()?;
    let mut docs = Vec::new();
    let mut active = 0;
    for (i, t) in session.tabs.iter().enumerate() {
        let path = t.path.as_ref().map(PathBuf::from);
        let doc = if t.dirty {
            read_backup(dir, t.id).map(|b| {
                let stamp = path.as_deref().and_then(stamp_of);
                let mut d = Doc::with_text(
                    &String::from_utf8_lossy(&b),
                    path.clone(),
                    t.meta.clone(),
                    stamp,
                );
                d.dirty = true;
                d
            })
        } else if let Some(p) = &path {
            Doc::open(p, Some(&t.meta.encoding))
                .or_else(|_| Doc::open(p, None))
                .ok()
        } else {
            Some(Doc::new())
        };
        let Some(mut d) = doc else { continue };
        d.id = t.id;
        bump_id(t.id);
        d.caret = t.cursor.min(d.len_chars());
        d.anchor = d.caret;
        if i == session.active {
            active = docs.len();
        }
        docs.push(d);
    }
    (!docs.is_empty()).then_some((docs, active))
}

impl App {
    fn session_dir(&self) -> PathBuf {
        self.data_dir.join("session")
    }

    /// 変化の検出用の指紋(本文の版・タブ構成・カーソル位置)
    fn fingerprint(&self) -> u64 {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut h = DefaultHasher::new();
        self.active.hash(&mut h);
        for d in &self.docs {
            (
                d.id,
                d.rev,
                d.dirty,
                &d.path,
                &d.meta.encoding,
                d.meta.bom,
                d.caret,
            )
                .hash(&mut h);
        }
        h.finish()
    }

    pub fn save_session(&mut self) -> Result<(), FileError> {
        if self.secondary {
            return Ok(());
        }
        snapshot(
            &self.session_dir(),
            &self.docs,
            self.active,
            &mut self.sess.backed,
        )?;
        self.sess.saved_fp = self.fingerprint();
        self.sess.saved_at = Instant::now();
        Ok(())
    }

    /// タイマーから定期的に呼ぶ。編集が止まった(2 回連続で同じ指紋)か、前回の保存から 10 秒たったら保存する。
    /// ファイル名のない新規文書で、入力が止まったら内容から言語を判定する(タイマーから呼ぶ)
    pub fn auto_language_tick(&mut self) {
        if !self.settings.auto_language {
            return;
        }
        let d = self.doc();
        if d.path.is_some() || d.lang_manual {
            return;
        }
        let key = (d.id, d.rev);
        if key != self.sniff_seen {
            self.sniff_seen = key; // まだ入力中(次のタイマーで変わっていなければ判定する)
            return;
        }
        if key == self.sniff_done {
            return;
        }
        let sample: String = d.rope.chars().take(8000).collect();
        self.sniff_done = key;
        let lang = crate::sniff::sniff(&sample);
        if self.doc_mut().set_auto_language(lang) {
            self.invalidate();
        }
    }

    pub fn session_tick(&mut self) {
        let fp = self.fingerprint();
        let stable = fp == self.sess.tick_fp;
        self.sess.tick_fp = fp;
        if fp == self.sess.saved_fp {
            return;
        }
        if stable || self.sess.saved_at.elapsed().as_secs() >= 10 {
            let _ = self.save_session();
        }
    }

    pub fn restore_session(&mut self) {
        if self.secondary {
            return;
        }
        // 前回、起動直後(復元から 3 秒以内)に異常終了していたら、同じ状態を開き直して落ち続けないよう、
        // セッションを退避して復元を見送る(未保存の内容は退避先に残る)
        let lock = self.data_dir.join("restore.lock");
        if lock.exists() {
            let secs = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            let aside = self.data_dir.join(format!("session.crashed-{secs}"));
            let moved = std::fs::rename(self.session_dir(), &aside).is_ok();
            let _ = std::fs::remove_file(&lock);
            let msg = if moved {
                format!(
                    "前回、起動直後に異常終了したため、セッションの復元を見送りました(退避先: {})",
                    aside.display()
                )
            } else {
                "前回、起動直後に異常終了したため、セッションの復元を見送りました".to_string()
            };
            self.flash(&msg);
        } else {
            let _ = std::fs::write(&lock, b"1");
            if let Some((docs, active)) = restore(&self.session_dir()) {
                for d in docs.iter().filter(|d| d.dirty) {
                    self.sess.backed.insert(d.id, d.rev); // ディスク上のバックアップと一致している
                }
                self.docs = docs;
                self.active = active;
            }
        }
        self.sess.saved_fp = self.fingerprint();
        self.sess.tick_fp = self.sess.saved_fp;
    }

    /// 起動が落ち着いた(または正常に終了する)ので、復元の目印を消す
    pub fn restore_settled(&self) {
        if self.secondary {
            return;
        }
        let _ = std::fs::remove_file(self.data_dir.join("restore.lock"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::default_meta;

    #[test]
    fn dirty_untitled_and_dirty_file_tabs_roundtrip_with_cursor() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("note.txt");
        std::fs::write(&file, "disk version\r\n").unwrap();

        let mut untitled = Doc::new();
        untitled.insert("未保存のメモ\nline2");
        let mut edited = Doc::open(&file, None).unwrap();
        edited.insert("EDIT ");
        let clean = Doc::open(&file, None).unwrap();

        let sdir = dir.path().join("session");
        let mut backed = HashMap::new();
        snapshot(&sdir, &[untitled, edited, clean], 1, &mut backed).unwrap();

        let (docs, active) = restore(&sdir).unwrap();
        assert_eq!(active, 1);
        assert_eq!(docs.len(), 3);
        assert_eq!(docs[0].rope.to_string(), "未保存のメモ\nline2");
        assert!(docs[0].dirty && docs[0].path.is_none());
        assert_eq!(docs[1].rope.to_string(), "EDIT disk version\n"); // 未保存の編集が戻る
        assert!(docs[1].dirty);
        assert_eq!(docs[1].caret, 5);
        assert!(!docs[2].dirty);
        assert_eq!(docs[2].rope.to_string(), "disk version\n");
    }

    #[test]
    fn unchanged_backups_are_not_rewritten() {
        let dir = tempfile::tempdir().unwrap();
        let sdir = dir.path().join("s");
        let mut d = Doc::new();
        d.insert("abc");
        let mut backed = HashMap::new();
        snapshot(&sdir, std::slice::from_ref(&d), 0, &mut backed).unwrap();
        let p = sdir.join(format!("{}.txt", d.id));
        std::fs::write(&p, "SENTINEL").unwrap(); // 版が同じなら上書きされない
        snapshot(&sdir, std::slice::from_ref(&d), 0, &mut backed).unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "SENTINEL");
        d.insert("d"); // 版が進めば書き直す
        snapshot(&sdir, std::slice::from_ref(&d), 0, &mut backed).unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "abcd");
    }

    #[test]
    fn missing_files_and_missing_backups_are_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let sdir = dir.path().join("s");
        let gone = dir.path().join("gone.txt");
        std::fs::write(&gone, "x").unwrap();
        let a = Doc::open(&gone, None).unwrap();
        let mut b = Doc::new();
        b.insert("keep me");
        let mut backed = HashMap::new();
        snapshot(&sdir, &[a, b], 1, &mut backed).unwrap();
        std::fs::remove_file(&gone).unwrap();
        let (docs, active) = restore(&sdir).unwrap();
        assert_eq!(docs.len(), 1);
        assert_eq!(docs[0].rope.to_string(), "keep me");
        assert_eq!(active, 0);
    }

    #[test]
    fn no_session_means_nothing_to_restore() {
        let dir = tempfile::tempdir().unwrap();
        assert!(restore(dir.path()).is_none());
        let _ = default_meta();
    }
}
