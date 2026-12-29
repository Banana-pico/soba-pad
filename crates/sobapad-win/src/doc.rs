//! 文書モデル(ウィンドウ非依存)。本文はロープで持ち、選択・Undo/Redo・保存を扱う。
//! 本文中の改行は常に `\n`。保存時にコアの `encode` が `FileMeta::line_ending` へ戻す。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use crate::lang::PLAIN;
use crate::syntax::{Lang, Syntax};
use ropey::Rope;
use sobapad_core::file::{
    FileError, FileMeta, FileStamp, LineEnding, atomic_write, decode_detailed, encode, stamp_of,
};

static NEXT_ID: AtomicU32 = AtomicU32::new(1);

fn next_id() -> u32 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

/// 復元した ID と衝突しないよう、採番を進める
pub fn bump_id(used: u32) {
    NEXT_ID.fetch_max(used + 1, Ordering::Relaxed);
}

/// 1 回の編集(Undo/Redo の単位)。`pos` は文字位置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub pos: usize,
    pub removed: String,
    pub inserted: String,
}

/// 元に戻す操作の 1 単位(複数カーソルの一括編集は、複数の編集を含む)
pub type Group = Vec<Edit>;

/// 1 つの選択(複数カーソルの 1 つ分)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sel {
    pub anchor: usize,
    pub caret: usize,
}

impl Sel {
    pub fn range(&self) -> (usize, usize) {
        (self.anchor.min(self.caret), self.anchor.max(self.caret))
    }
}

pub struct Doc {
    pub rope: Rope,
    pub path: Option<PathBuf>,
    pub meta: FileMeta,
    pub stamp: Option<FileStamp>,
    pub caret: usize,
    pub anchor: usize,
    /// 主選択以外の選択(複数カーソル・矩形選択)
    pub extra: Vec<Sel>,
    /// 折りたたみ範囲(文字位置)と、隠れている行の範囲(行番号・両端を含む)
    pub folds: Vec<(usize, usize)>,
    pub hidden: Vec<(usize, usize)>,
    /// 先頭の表示行 / 横スクロール(桁)。表示状態だが、タブ切替で保つためここに置く
    pub top: usize,
    pub left: usize,
    /// 先頭の論理行の中で、何番目の表示行から出すか(折り返し時)
    pub top_sub: usize,
    pub undo: Vec<Group>,
    /// Undo 履歴の大きさを調べる間隔の目安(書き込んだバイト数の累計)
    undo_check: usize,
    pub redo: Vec<Group>,
    pub dirty: bool,
    /// 文書の識別子(セッションのバックアップ名)と、本文が変わるたびに増える版番号
    pub id: u32,
    pub rev: u64,
    /// シンタックスハイライト(tree-sitter)。言語が判定できない/大きすぎる文書では None
    pub syntax: Option<Syntax>,
    /// ユーザー定義の言語ルール(`<data_dir>/languages/*.json`)
    pub user_lang: Option<std::sync::Arc<crate::user_lang::UserLang>>,
    /// 言語を手動で選んだか(選んだ後は、保存先の拡張子で上書きしない)
    pub lang_manual: bool,
    /// 内容から自動で判定した言語か(ファイル名がない間だけ有効)
    pub lang_auto: bool,
    /// Markdown の閲覧ビュー(切り替え)と、そのスクロール位置(px)・開くときに合わせる行
    pub md_view: bool,
    pub md_scroll: std::cell::Cell<f32>,
    pub md_goto: std::cell::Cell<Option<usize>>,
    /// 簡易 CSV/TSV 表ビューの状態
    pub csv_view: bool,
    pub csv_scroll_y: usize,
    pub csv_scroll_x: usize,
    /// 文字化け警告バーの情報
    pub mojibake: Option<crate::banner::MojibakeInfo>,
    /// 末尾追従(tail)モードの状態
    pub tail: Option<crate::banner::TailState>,
    /// このタブのインデント幅(1〜16)とスペース挿入の有無
    pub tab_size: u8,
    pub insert_spaces: bool,
    /// ブックマークされた論理行番号(0 始まり)
    pub bookmarks: std::collections::BTreeSet<usize>,
}

/// これを超える文書では、言語解析とシンタックスハイライトを無効にする(現行版と同じ 20 MiB)
pub const SYNTAX_MAX_CHARS: usize = 20 * 1024 * 1024;

/// 新規文書の既定(現行版と同じ: UTF-8・BOM なし・CRLF)
pub fn default_meta() -> FileMeta {
    FileMeta {
        encoding: "UTF-8".into(),
        bom: false,
        line_ending: LineEnding::Crlf,
        mixed_line_endings: false,
    }
}

impl Doc {
    pub fn new() -> Doc {
        Doc::with_text("", None, default_meta(), None)
    }

    pub fn with_text(
        text: &str,
        path: Option<PathBuf>,
        meta: FileMeta,
        stamp: Option<FileStamp>,
    ) -> Doc {
        let mut d = Doc {
            rope: Rope::from_str(text),
            path,
            meta,
            stamp,
            caret: 0,
            anchor: 0,
            extra: Vec::new(),
            folds: Vec::new(),
            hidden: Vec::new(),
            top: 0,
            left: 0,
            top_sub: 0,
            undo: Vec::new(),
            undo_check: 0,
            redo: Vec::new(),
            dirty: false,
            id: next_id(),
            rev: 0,
            syntax: None,
            user_lang: None,
            lang_manual: false,
            lang_auto: false,
            md_view: false,
            md_scroll: std::cell::Cell::new(0.0),
            md_goto: std::cell::Cell::new(None),
            csv_view: false,
            csv_scroll_y: 0,
            csv_scroll_x: 0,
            mojibake: None,
            tail: None,
            tab_size: 4,
            insert_spaces: true,
            bookmarks: std::collections::BTreeSet::new(),
        };
        d.detect_language();
        d
    }

    /// ファイルを開く。エンコーディングは自動判定(`encoding` を渡せば指定)。
    pub fn open(path: &Path, encoding: Option<&str>) -> Result<Doc, FileError> {
        let bytes = fs::read(path)?;
        let d = decode_detailed(&bytes, encoding)?;
        let mojibake = crate::banner::MojibakeInfo::detect(
            &bytes,
            &d.meta.encoding,
            sobapad_core::file::count_replacement(&d.text),
            d.confident,
            encoding.is_some(),
        );
        drop(bytes);
        let mut doc = Doc::with_text(&d.text, Some(path.to_path_buf()), d.meta, stamp_of(path));
        doc.mojibake = mojibake;
        Ok(doc)
    }

    /// Undo 履歴が大きくなりすぎたら、古い方から捨てる(巨大文書への置換などを繰り返してもメモリを使い切らない)
    pub fn trim_undo(&mut self) {
        const LIMIT_BYTES: usize = 128 * 1024 * 1024;
        self.undo_check += 1024;
        if self.undo_check < 4 * 1024 * 1024 {
            return;
        }
        self.undo_check = 0;
        let size = |g: &Group| -> usize {
            g.iter()
                .map(|e| e.removed.len() + e.inserted.len())
                .sum::<usize>()
        };
        let mut total: usize = self.undo.iter().map(size).sum();
        let mut drop_n = 0;
        while total > LIMIT_BYTES && drop_n + 1 < self.undo.len() {
            total -= size(&self.undo[drop_n]);
            drop_n += 1;
        }
        if drop_n > 0 {
            self.undo.drain(..drop_n);
        }
    }

    /// ディスクの内容で読み直す(同じエンコーディングで)。編集履歴・選択・折りたたみは捨てる。
    pub fn reload(&mut self) -> Result<(), FileError> {
        let Some(path) = self.path.clone() else {
            return Ok(());
        };
        let n = Doc::open(&path, Some(&self.meta.encoding)).or_else(|_| Doc::open(&path, None))?;
        let caret = self.caret;
        self.rope = n.rope;
        self.meta = n.meta;
        self.stamp = n.stamp;
        self.mojibake = n.mojibake;
        self.undo.clear();
        self.redo.clear();
        self.extra.clear();
        self.folds.clear();
        self.hidden.clear();
        self.bookmarks.clear();
        self.syntax = None;
        self.user_lang = None;
        self.dirty = false;
        self.rev += 1;
        self.caret = caret.min(self.len_chars());
        self.anchor = self.caret;
        self.detect_language();
        Ok(())
    }

    /// `path` へ保存する(アトミック保存)。成功すると path・stamp を更新し、dirty を解除する。
    #[cfg(test)]
    pub fn save_as(&mut self, path: &Path) -> Result<(), FileError> {
        self.save_as_with(path, |_, _| {})
    }

    /// `save_as` の本体。`before` は、上書きする直前に (保存先, 新しい内容) で呼ばれる(旧い版の履歴保存用)。
    pub fn save_as_with(
        &mut self,
        path: &Path,
        before: impl FnOnce(&Path, &[u8]),
    ) -> Result<(), FileError> {
        let text = self.rope.to_string();
        let bytes = encode(&text, &self.meta)?;
        before(path, &bytes);
        atomic_write(path, &bytes)?;
        self.path = Some(path.to_path_buf());
        self.stamp = stamp_of(path);
        self.dirty = false;
        self.detect_language();
        Ok(())
    }

    /// タブの表示名: ファイル名。未保存のメモは先頭行(最大 20 文字)。空なら「無題」。
    pub fn title(&self) -> String {
        if let Some(n) = self.path.as_deref().and_then(Path::file_name) {
            return display_safe(&n.to_string_lossy());
        }
        let first: String = self
            .rope
            .line(0)
            .chars()
            .filter(|c| !matches!(c, '\n' | '\r'))
            .collect();
        let first = first.trim();
        if first.is_empty() {
            "無題".into()
        } else {
            display_safe(&first.chars().take(20).collect::<String>())
        }
    }

    /// 無題の文書を保存するときのファイル名の候補(拡張子なし)。
    pub fn save_stem(&self) -> String {
        let lang = self.lang();
        let head: String = if matches!(lang, Some(Lang::Html | Lang::Xml)) {
            self.rope.chars().take(8000).collect()
        } else {
            String::new()
        };
        save_stem_for(lang, &self.title(), &head)
    }

    // ---- 言語・シンタックスハイライト ----
    /// 拡張子から言語を判定してハイライトを用意する。言語が変わらなければ何もしない。
    pub fn detect_language(&mut self) {
        if self.lang_manual || (self.path.is_none() && self.lang_auto) {
            return;
        }
        if self.len_chars() > SYNTAX_MAX_CHARS {
            self.syntax = None;
            self.user_lang = None;
            return;
        }
        if let Some(ul) = crate::user_lang::find_by_path(self.path.as_deref()) {
            let changed = self
                .user_lang
                .as_ref()
                .is_none_or(|cur| !std::sync::Arc::ptr_eq(cur, &ul));
            if changed {
                self.syntax = ul.base.and_then(Syntax::new);
                self.user_lang = Some(ul);
            }
            return;
        }
        self.user_lang = None;
        let want = Lang::from_path(self.path.as_deref());
        if want != self.syntax.as_ref().map(|s| s.lang) {
            self.syntax = want.and_then(Syntax::new);
        }
    }

    /// 言語を手動で選ぶ(None は「テキスト」)
    pub fn set_language(&mut self, lang: Option<Lang>) {
        self.lang_manual = true;
        self.user_lang = None;
        self.syntax = lang
            .filter(|_| self.len_chars() <= SYNTAX_MAX_CHARS)
            .and_then(Syntax::new);
    }

    /// ユーザー定義言語を手動で選ぶ
    pub fn set_user_language(&mut self, ul: std::sync::Arc<crate::user_lang::UserLang>) {
        self.lang_manual = true;
        self.syntax = ul
            .base
            .filter(|_| self.len_chars() <= SYNTAX_MAX_CHARS)
            .and_then(Syntax::new);
        self.user_lang = Some(ul);
    }

    /// ユーザー言語定義の再読み込み後に、このタブの言語定義を最新へ追従させる
    pub fn refresh_user_language(&mut self) {
        if self.lang_manual {
            if let Some(cur) = self.user_lang.as_ref() {
                if let Some(updated) = crate::user_lang::find_by_name(&cur.name) {
                    self.syntax = updated
                        .base
                        .filter(|_| self.len_chars() <= SYNTAX_MAX_CHARS)
                        .and_then(Syntax::new);
                    self.user_lang = Some(updated);
                } else {
                    self.user_lang = None;
                    self.syntax = None;
                }
            }
            return;
        }
        self.detect_language();
    }

    /// 内容から判定した言語を反映する(手動で選んだ言語・ファイル名のある文書は変えない)。変わったら true
    pub fn set_auto_language(&mut self, lang: Option<Lang>) -> bool {
        if self.lang_manual || self.path.is_some() {
            return false;
        }
        let want = lang.filter(|_| self.len_chars() <= SYNTAX_MAX_CHARS);
        if want == self.syntax.as_ref().map(|s| s.lang) {
            return false;
        }
        self.syntax = want.and_then(Syntax::new);
        self.lang_auto = self.syntax.is_some();
        true
    }

    /// 1 段階のインデントに使う文字列
    pub fn indent_unit(&self) -> String {
        if self.insert_spaces {
            " ".repeat(self.tab_size.clamp(1, 16) as usize)
        } else {
            "\t".to_string()
        }
    }

    /// 設定を反映し、必要なら本文の先頭からタブ幅とスペース/タブを自動判定する
    pub fn apply_indent_settings(&mut self, default_size: u8, default_spaces: bool, detect: bool) {
        self.tab_size = default_size.clamp(1, 16);
        self.insert_spaces = default_spaces;
        if !detect {
            return;
        }
        let (mut tab_lines, mut space_lines) = (0usize, 0usize);
        let mut diff_counts = [0usize; 9]; // 1..=8 の差分の頻度
        let mut prev_spaces = 0usize;
        for line in 0..self.rope.len_lines().min(500) {
            let l = self.rope.line(line);
            let mut chars = l.chars();
            match chars.next() {
                Some('\t') => {
                    tab_lines += 1;
                    prev_spaces = 0;
                }
                Some(' ') => {
                    let mut n = 1usize;
                    for c in chars {
                        if c == ' ' {
                            n += 1;
                        } else if matches!(c, '\n' | '\r' | '\t') {
                            n = 0;
                            break;
                        } else {
                            break;
                        }
                    }
                    if n > 0 {
                        space_lines += 1;
                        let diff = n.abs_diff(prev_spaces);
                        if (2..=8).contains(&diff) {
                            diff_counts[diff] += 1;
                        }
                        prev_spaces = n;
                    }
                }
                _ => prev_spaces = 0,
            }
        }
        if tab_lines == 0 && space_lines == 0 {
            return;
        }
        if tab_lines > space_lines {
            self.insert_spaces = false;
        } else {
            self.insert_spaces = true;
            // 2 / 4 / 8 のうち最も頻度が高い差分を採用(同率なら 4 を優先)
            let best = [4usize, 2, 8]
                .into_iter()
                .max_by_key(|&w| diff_counts[w])
                .filter(|&w| diff_counts[w] > 0);
            if let Some(w) = best {
                self.tab_size = w as u8;
            }
        }
    }

    /// いま使っている言語(プレーンテキストなら None)
    pub fn lang(&self) -> Option<Lang> {
        self.syntax.as_ref().map(|s| s.lang)
    }

    pub fn lang_name(&self) -> &str {
        if let Some(u) = self.user_lang.as_ref() {
            return &u.name;
        }
        self.syntax.as_ref().map(|s| s.lang.name()).unwrap_or(PLAIN)
    }

    /// 文字範囲のハイライト(優先度の低い順)
    pub fn syntax_highlights(
        &mut self,
        start: usize,
        end: usize,
    ) -> Vec<(usize, usize, crate::syntax::Group)> {
        let md = self
            .syntax
            .as_ref()
            .is_some_and(|s| s.lang == crate::syntax::Lang::Markdown);
        let mut v = match self.syntax.as_mut() {
            Some(sy) => sy.highlights(&self.rope, start, end),
            None => Vec::new(),
        };
        if md {
            let end = end.min(self.rope.len_chars());
            let start = start.min(end);
            let text = self.rope.slice(start..end).to_string();
            v.extend(crate::syntax::markdown_inline(&text, start));
        }
        if let Some(ul) = self.user_lang.as_ref() {
            if self.syntax.is_some() {
                v.extend(ul.overlay_words(&self.rope, start, end, &v));
            } else {
                v.extend(ul.scan_highlights(&self.rope, start, end));
            }
        }
        v
    }

    // ---- 保存形式の変更(本文は変えず、保存時の変換だけが変わる) ----
    pub fn set_encoding(&mut self, label: &str) {
        if !self.meta.encoding.eq_ignore_ascii_case(label) {
            self.meta.encoding = label.to_string();
            self.meta.bom = false;
            self.dirty = true;
        }
    }
    pub fn toggle_bom(&mut self) {
        self.meta.bom = !self.meta.bom;
        self.dirty = true;
    }
    pub fn set_line_ending(&mut self, e: LineEnding) {
        if self.meta.line_ending != e || self.meta.mixed_line_endings {
            self.meta.line_ending = e;
            self.meta.mixed_line_endings = false;
            self.dirty = true;
        }
    }

    // ---- 位置 ----
    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }
    pub fn line_count(&self) -> usize {
        self.rope.len_lines()
    }
    /// 改行を除いた行の長さ(文字数)
    pub fn line_len(&self, line: usize) -> usize {
        let l = self.rope.line(line);
        let mut n = l.len_chars();
        while n > 0 && matches!(l.char(n - 1), '\n' | '\r') {
            n -= 1;
        }
        n
    }
    pub fn pos_to_lc(&self, pos: usize) -> (usize, usize) {
        let line = self.rope.char_to_line(pos.min(self.len_chars()));
        (
            line,
            pos.min(self.len_chars()) - self.rope.line_to_char(line),
        )
    }
    pub fn lc_to_pos(&self, line: usize, col: usize) -> usize {
        let line = line.min(self.line_count().saturating_sub(1));
        self.rope.line_to_char(line) + col.min(self.line_len(line))
    }
    pub fn sel(&self) -> (usize, usize) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }
    /// 選択範囲の文字列。複数選択のときは、空でない選択を改行でつないで返す
    pub fn selected_text(&self) -> String {
        if self.has_multi() {
            return self
                .sel_list()
                .iter()
                .map(|(s, _)| s.range())
                .filter(|(a, b)| a != b)
                .map(|(a, b)| self.rope.slice(a..b).to_string())
                .collect::<Vec<_>>()
                .join("\n");
        }
        let (a, b) = self.sel();
        self.rope.slice(a..b).to_string()
    }

    // ---- 編集 ----
    /// `pos` から `remove` 文字を消して `ins` を入れる。`record` なら Undo に積む。
    pub fn apply(&mut self, pos: usize, remove: usize, ins: &str, record: bool) {
        let start_line = self.rope.char_to_line(pos.min(self.rope.len_chars()));
        let removed: String = self.rope.slice(pos..pos + remove).to_string();
        if let Some(sy) = self.syntax.as_mut() {
            sy.record_edit(&self.rope, pos, remove, ins);
        }
        if remove > 0 {
            self.rope.remove(pos..pos + remove);
        }
        if !ins.is_empty() {
            self.rope.insert(pos, ins);
        }
        self.fold_edit(pos, remove, ins.chars().count());
        self.bookmark_edit(start_line, &removed, ins);
        self.caret = pos + ins.chars().count();
        self.anchor = self.caret;
        self.extra.clear();
        self.dirty = true;
        self.rev += 1;
        if !record {
            return;
        }
        self.redo.clear();
        self.trim_undo();
        // 連続した 1 文字入力は 1 回の Undo にまとめる(改行・置換・削除・複数カーソル編集は区切る)
        if remove == 0
            && !ins.contains('\n')
            && let Some(group) = self.undo.last_mut()
            && group.len() == 1
            && group[0].removed.is_empty()
            && !group[0].inserted.contains('\n')
            && group[0].pos + group[0].inserted.chars().count() == pos
            && group[0].inserted.chars().count() < 64
        {
            group[0].inserted.push_str(ins);
            return;
        }
        self.undo.push(vec![Edit {
            pos,
            removed,
            inserted: ins.to_string(),
        }]);
    }

    /// 選択範囲を `s` で置き換える(選択がなければカーソル位置へ挿入)
    pub fn insert(&mut self, s: &str) {
        if self.has_multi() {
            self.insert_each(&[s.to_string()]);
            return;
        }
        let (a, b) = self.sel();
        self.apply(a, b - a, s, true);
    }

    pub fn backspace(&mut self, forward: bool) {
        if self.has_multi() {
            self.backspace_multi(forward);
            return;
        }
        let (a, b) = self.sel();
        if a != b {
            self.apply(a, b - a, "", true);
        } else if !forward && a > 0 {
            // CRLF 相当の「\r\n」は本文に存在しない(常に \n)ので 1 文字でよい
            self.apply(a - 1, 1, "", true);
        } else if forward && a < self.len_chars() {
            self.apply(a, 1, "", true);
        }
    }

    pub fn do_undo(&mut self) -> bool {
        let Some(group) = self.undo.pop() else {
            return false;
        };
        // 適用したのと逆の順に、1 件ずつ戻す
        for e in group.iter().rev() {
            self.apply(e.pos, e.inserted.chars().count(), &e.removed, false);
        }
        self.redo.push(group);
        true
    }

    pub fn do_redo(&mut self) -> bool {
        let Some(group) = self.redo.pop() else {
            return false;
        };
        for e in group.iter() {
            self.apply(e.pos, e.removed.chars().count(), &e.inserted, false);
        }
        self.undo.push(group);
        true
    }

    pub fn move_to(&mut self, pos: usize, extend: bool) {
        self.extra.clear();
        self.caret = pos.min(self.len_chars());
        if !extend {
            self.anchor = self.caret;
        }
    }

    pub fn select_all(&mut self) {
        self.extra.clear();
        self.anchor = 0;
        self.caret = self.len_chars();
    }
}

impl Default for Doc {
    fn default() -> Self {
        Doc::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_is_coalesced_into_one_undo() {
        let mut d = Doc::new();
        for c in "hello".chars() {
            d.insert(&c.to_string());
        }
        assert_eq!(d.rope.to_string(), "hello");
        assert_eq!(d.undo.len(), 1);
        assert!(d.do_undo());
        assert_eq!(d.rope.to_string(), "");
        assert!(d.do_redo());
        assert_eq!(d.rope.to_string(), "hello");
    }

    #[test]
    fn newline_and_delete_break_undo_groups() {
        let mut d = Doc::new();
        d.insert("ab");
        d.insert("\n");
        d.insert("cd");
        assert_eq!(d.undo.len(), 3);
        d.backspace(false);
        assert_eq!(d.rope.to_string(), "ab\nc");
        d.do_undo();
        assert_eq!(d.rope.to_string(), "ab\ncd");
        assert_eq!(d.caret, 5);
    }

    #[test]
    fn replacing_a_selection_undoes_in_one_step() {
        let mut d = Doc::with_text("abcdef", None, default_meta(), None);
        d.anchor = 1;
        d.caret = 4;
        d.insert("X");
        assert_eq!(d.rope.to_string(), "aXef");
        d.do_undo();
        assert_eq!(d.rope.to_string(), "abcdef");
    }

    #[test]
    fn edit_after_undo_clears_redo() {
        let mut d = Doc::new();
        d.insert("a");
        d.do_undo();
        d.insert("b");
        assert!(!d.do_redo());
    }

    #[test]
    fn line_col_conversions_ignore_line_breaks() {
        let d = Doc::with_text("ab\ncde\n", None, default_meta(), None);
        assert_eq!(d.line_len(0), 2);
        assert_eq!(d.pos_to_lc(4), (1, 1));
        assert_eq!(d.lc_to_pos(1, 99), 6); // 行末(改行の手前)へ丸める
        assert_eq!(d.line_count(), 3); // 末尾の空行を含む
    }

    #[test]
    fn changing_save_format_marks_dirty_only_when_it_changes() {
        let mut d = Doc::new();
        d.set_line_ending(LineEnding::Crlf);
        d.set_encoding("utf-8");
        assert!(!d.dirty);
        d.set_line_ending(LineEnding::Lf);
        assert!(d.dirty);
        d.dirty = false;
        d.set_encoding("Shift_JIS");
        assert!(d.dirty && d.meta.encoding == "Shift_JIS" && !d.meta.bom);
    }

    #[test]
    fn title_uses_first_line_for_unsaved_memo() {
        let mut d = Doc::new();
        assert_eq!(d.title(), "無題");
        d.insert("  メモの題名  \nbody");
        assert_eq!(d.title(), "メモの題名");
        d.path = Some(PathBuf::from("C:\\x\\note.txt"));
        assert_eq!(d.title(), "note.txt");
    }

    #[test]
    fn save_and_reopen_keeps_encoding_and_line_endings() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("sjis.txt");
        // Shift_JIS + CRLF のファイルを作る
        let (bytes, _, _) = encoding_rs_shift_jis("日本語のメモ\r\n二行目\r\n");
        fs::write(&p, bytes).unwrap();
        let mut d = Doc::open(&p, None).unwrap();
        assert_eq!(d.meta.encoding, "Shift_JIS");
        assert_eq!(d.meta.line_ending, LineEnding::Crlf);
        assert_eq!(d.rope.to_string(), "日本語のメモ\n二行目\n");
        d.insert("追記");
        assert!(d.dirty);
        d.save_as(&p).unwrap();
        assert!(!d.dirty);
        let again = Doc::open(&p, None).unwrap();
        assert_eq!(again.meta.encoding, "Shift_JIS");
        assert!(again.rope.to_string().starts_with("追記日本語"));
        assert!(fs::read(&p).unwrap().windows(2).any(|w| w == b"\r\n"));
    }

    // テスト用: encoding_rs を直接使わず、コアの encode を通して Shift_JIS 化する
    fn encoding_rs_shift_jis(text: &str) -> (Vec<u8>, (), ()) {
        let meta = FileMeta {
            encoding: "Shift_JIS".into(),
            bom: false,
            line_ending: LineEnding::Crlf,
            mixed_line_endings: false,
        };
        (encode(&text.replace("\r\n", "\n"), &meta).unwrap(), (), ())
    }
}

#[cfg(test)]
mod reload_tests {
    use super::*;

    #[test]
    fn reload_picks_up_external_changes_and_resets_history() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.txt");
        fs::write(&p, "one\n").unwrap();
        let mut d = Doc::open(&p, None).unwrap();
        d.insert("X");
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(&p, "two two\n").unwrap();
        assert_ne!(stamp_of(&p), d.stamp, "外部変更は stamp の違いで検知できる");
        d.reload().unwrap();
        assert_eq!(d.rope.to_string(), "two two\n");
        assert!(!d.dirty && d.undo.is_empty());
        assert_eq!(stamp_of(&p), d.stamp);
    }
}

#[cfg(test)]
mod history_tests {
    use super::*;
    use sobapad_core::history::{Limits, list, snapshot};

    #[test]
    fn saving_keeps_the_previous_version_in_history() {
        let dir = tempfile::tempdir().unwrap();
        let (file, hist) = (dir.path().join("a.txt"), dir.path().join("hist"));
        fs::write(&file, "old\n").unwrap();
        let mut d = Doc::open(&file, None).unwrap();
        d.insert("new ");
        let limits = Limits::from_settings(&sobapad_core::settings::Settings::default());
        d.save_as_with(&file, |p, b| {
            let _ = snapshot(&hist, p, b, 1_000, &limits);
        })
        .unwrap();
        let versions = list(&hist, &file);
        assert_eq!(versions.len(), 1, "上書き前の版が 1 世代残る");
        assert_eq!(
            sobapad_core::history::read(&hist, &file, versions[0].id).unwrap(),
            b"old\n"
        );
    }
}

/// タブの題名・パスの表示用に、制御文字と、表示順を入れ替える・見えない文字(RLO など)を「·」にする
/// (ファイル名の偽装「report\u{202e}fdp.exe」などで本当の拡張子を隠されないため)
pub fn display_safe(s: &str) -> String {
    s.chars()
        .map(|c| {
            let bad = c.is_control()
                || matches!(c as u32, 0x200b..=0x200f | 0x202a..=0x202e | 0x2060 | 0x2066..=0x2069 | 0xfeff);
            if bad { '\u{b7}' } else { c }
        })
        .collect()
}

/// 無題の文書のファイル名の候補。`title` は 1 行目から作った表示名、`head` は本文の先頭(HTML/XML のときだけ使う)。
/// コードの 1 行目は宣言や記号になりがちで名前に向かないため、言語ごとに整える
fn save_stem_for(lang: Option<Lang>, title: &str, head: &str) -> String {
    const UNTITLED: &str = "無題";
    match lang {
        // `<!DOCTYPE html>` などより `<title>` を優先する
        Some(Lang::Html | Lang::Xml) => {
            if let Some(t) = html_title(head) {
                return display_safe(&t.chars().take(40).collect::<String>());
            }
            if title.starts_with('<') {
                return UNTITLED.into();
            }
        }
        // 1 行目は `{` や `[` から始まる中身そのもの
        Some(Lang::Json) => return UNTITLED.into(),
        // `# 見出し` は記号を除いた見出しを名前にする
        Some(Lang::Markdown) => {
            let h = title.trim_start_matches('#').trim();
            if !h.is_empty() {
                return h.into();
            }
        }
        _ => {}
    }
    if title.starts_with("#!") {
        UNTITLED.into() // シバン行(#!/usr/bin/env python など)
    } else {
        title.into()
    }
}

/// HTML の `<title>…</title>` の中身(空白を詰めたもの)。無い・空なら None
fn html_title(s: &str) -> Option<String> {
    // ASCII だけ小文字にするので、バイト位置は元の文字列と同じ
    let lower = s.to_ascii_lowercase();
    let open = lower.find("<title")?;
    let start = open + lower[open..].find('>')? + 1;
    let end = start + lower[start..].find("</title")?;
    let t = s[start..end]
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    (!t.is_empty()).then_some(t)
}

#[cfg(test)]
mod save_name_tests {
    use super::{html_title, save_stem_for};
    use crate::syntax::Lang;

    #[test]
    fn save_stem_avoids_declarations_and_symbols_as_names() {
        let html = "<!DOCTYPE html>\n<title>月報</title>";
        assert_eq!(
            save_stem_for(Some(Lang::Html), "<!DOCTYPE html>", html),
            "月報"
        );
        assert_eq!(
            save_stem_for(Some(Lang::Html), "<!DOCTYPE html>", "<!DOCTYPE html>"),
            "無題"
        );
        assert_eq!(save_stem_for(Some(Lang::Json), "{\"a\": 1}", ""), "無題");
        assert_eq!(
            save_stem_for(Some(Lang::Markdown), "## 議事録", ""),
            "議事録"
        );
        assert_eq!(
            save_stem_for(Some(Lang::Python), "#!/usr/bin/env python3", ""),
            "無題"
        );
        assert_eq!(
            save_stem_for(Some(Lang::Rust), "fn main() {", ""),
            "fn main() {"
        );
        assert_eq!(save_stem_for(None, "買い物メモ", ""), "買い物メモ");
    }

    #[test]
    fn html_title_is_taken_from_the_title_element() {
        assert_eq!(
            html_title("<!DOCTYPE html>\n<HTML><head><Title lang=ja>\n  月報  11月 </title>"),
            Some("月報 11月".into())
        );
        assert_eq!(html_title("<title></title>"), None);
        assert_eq!(html_title("<html><body>x</body></html>"), None);
        assert_eq!(html_title("<title>閉じていない"), None);
    }
}

#[cfg(test)]
mod display_tests {
    use super::display_safe;

    #[test]
    fn display_safe_hides_bidi_and_control_characters_in_titles() {
        assert_eq!(display_safe("report\u{202e}fdp.exe"), "report\u{b7}fdp.exe");
        assert_eq!(display_safe("a\u{7}b\u{200b}c"), "a\u{b7}b\u{b7}c");
        assert_eq!(display_safe("ok 日本語.txt"), "ok 日本語.txt");
    }
}
