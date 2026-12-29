//! フォルダ内検索(画面下部にドッキングするパネル)。検索はバックグラウンドのスレッドで行い、画面は止めない。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use sobapad_core::search::{Hit, MAX_HITS, SearchOptions, SearchResult, search_dir};
use windows::Win32::Foundation::{LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::UI::Input::Ime::*;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::app::App;
use crate::dialogs;
use crate::field::Field;
use crate::find::Focus;
use crate::gfx::{Pal, rgb};

/// 検索が終わったときにスレッドから送るメッセージ
pub const WM_FIF_DONE: u32 = WM_APP + 1;

type Shared = Arc<Mutex<Option<Result<SearchResult, String>>>>;

struct Group {
    rel: String,
    path: String,
    /// 全タブ検索のときの文書 ID(ファイルパスがない未保存タブでもジャンプできる)
    doc_id: Option<u32>,
    hits: Vec<Hit>,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum FifScope {
    #[default]
    Folder,
    OpenTabs,
    CurrentTab,
}

#[derive(Clone, Copy)]
enum FRow {
    File(usize),
    Hit(usize, usize),
}

#[derive(Default)]
pub struct Fif {
    pub open: bool,
    pub scope: FifScope,
    pub folder: Option<PathBuf>,
    pub query: Field,
    pub replace: Field,
    pub include: Field,
    pub case: bool,
    pub word: bool,
    pub regex: bool,
    running: bool,
    status: String,
    groups: Vec<Group>,
    rows: Vec<FRow>,
    scroll: usize,
    shared: Shared,
    cancel: Arc<AtomicBool>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Hot {
    Query,
    Replace,
    Include,
    Case,
    Word,
    Regex,
    Scope,
    Go,
    Stop,
    ReplaceAll,
    Close,
    Folder,
    Row(usize),
}

struct C(f32, f32, f32, f32);

impl C {
    fn has(&self, x: f32, y: f32) -> bool {
        x >= self.0 && x < self.2 && y >= self.1 && y < self.3
    }
    fn d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.0,
            top: self.1,
            right: self.2,
            bottom: self.3,
        }
    }
}

/// UTF-16 のオフセット → 文字数
fn chars_before(s: &str, utf16: usize) -> usize {
    let mut n = 0;
    for (count, c) in s.chars().enumerate() {
        if n >= utf16 {
            return count;
        }
        n += c.len_utf16();
    }
    s.chars().count()
}

impl App {
    /// ドッキングしたパネルの高さ(閉じていれば 0)
    pub fn fif_h(&self) -> f32 {
        if self.fif.open {
            (self.client_height() * 0.34).max(170.0 * self.g.scale)
        } else {
            0.0
        }
    }

    /// 画面下部のドッキングパネル合計高さ(フォルダ内検索または差分比較)
    pub fn bottom_panel_h(&self) -> f32 {
        self.fif_h() + self.compare_h()
    }

    /// エディタ主ペインの下端(下部パネル・上下分割の副ペインの上)
    pub fn work_bottom(&self) -> f32 {
        self.client_height() - self.g.bot_px - self.bottom_panel_h() - self.split_bottom_h()
    }

    fn fif_y0(&self) -> f32 {
        self.client_height() - self.g.bot_px - self.fif_h()
    }

    pub fn open_fif(&mut self) {
        self.open_fif_with(FifScope::Folder);
    }

    pub fn open_fif_tabs(&mut self) {
        self.open_fif_with(FifScope::OpenTabs);
    }

    pub fn open_fif_current(&mut self) {
        self.open_fif_with(FifScope::CurrentTab);
    }

    fn open_fif_with(&mut self, scope: FifScope) {
        self.compare.open = false;
        self.fif.scope = scope;
        if self.fif.folder.is_none() {
            self.fif.folder = self.sidebar.root.clone().or_else(|| {
                self.doc()
                    .path
                    .as_deref()
                    .and_then(Path::parent)
                    .map(Path::to_path_buf)
            });
        }
        let sel = self.doc().selected_text();
        if !sel.is_empty() && !sel.contains('\n') && sel.chars().count() < 200 {
            self.fif.query.set(&sel);
        }
        self.fif.open = true;
        self.find.focus = Focus::FifQuery;
        self.fif.query.select_all();
        self.reveal();
    }

    pub fn close_fif(&mut self) {
        self.fif.cancel.store(true, Ordering::Relaxed);
        self.fif.open = false;
        if matches!(
            self.find.focus,
            Focus::FifQuery | Focus::FifReplace | Focus::FifInclude
        ) {
            self.find.focus = Focus::Editor;
        }
        self.reveal();
    }

    pub fn run_fif(&mut self) {
        if self.fif.query.text.is_empty() || self.fif.running {
            return;
        }
        if matches!(self.fif.scope, FifScope::OpenTabs | FifScope::CurrentTab) {
            self.run_fif_tabs(self.fif.scope == FifScope::CurrentTab);
            return;
        }
        let Some(root) = self.fif.folder.clone() else {
            self.fif.status = "フォルダを選択してください".into();
            self.invalidate();
            return;
        };
        let opts = SearchOptions {
            query: self.fif.query.text.clone(),
            regex: self.fif.regex,
            case_sensitive: self.fif.case,
            whole_word: self.fif.word,
            include: self.fif.include.text.clone(),
        };
        self.fif.running = true;
        self.fif.status = "検索中…".into();
        self.fif.groups.clear();
        self.fif.rows.clear();
        self.fif.scroll = 0;
        self.fif.cancel = Arc::new(AtomicBool::new(false));
        self.fif.shared = Arc::new(Mutex::new(None));
        let (shared, cancel, hwnd) = (
            self.fif.shared.clone(),
            self.fif.cancel.clone(),
            self.hwnd.0 as isize,
        );
        std::thread::spawn(move || {
            let r = search_dir(&root, &opts, &cancel, MAX_HITS).map_err(|e| e.to_string());
            *shared.lock().unwrap() = Some(r);
            unsafe {
                let _ = PostMessageW(
                    Some(windows::Win32::Foundation::HWND(hwnd as *mut _)),
                    WM_FIF_DONE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        });
        self.invalidate();
    }

    /// 開いている全タブまたは現在のタブを対象に検索する
    fn run_fif_tabs(&mut self, current_only: bool) {
        let re = match crate::search::build(
            &self.fif.query.text,
            self.fif.case,
            self.fif.word,
            self.fif.regex,
        ) {
            Ok(re) => re,
            Err(e) => {
                self.fif.status = format!("\u{26a0} {e}");
                self.invalidate();
                return;
            }
        };
        let mut groups = Vec::new();
        let mut total_hits = 0usize;
        let indices: Vec<usize> = if current_only {
            vec![self.active]
        } else {
            (0..self.docs.len()).collect()
        };
        for idx in indices {
            let d = &self.docs[idx];
            let mut hits = Vec::new();
            for line_idx in 0..d.line_count() {
                if total_hits >= MAX_HITS {
                    break;
                }
                let text = crate::search::line_text(&d.rope, line_idx);
                for (ca, cb) in crate::search::line_matches(&re, &text) {
                    if total_hits >= MAX_HITS {
                        break;
                    }
                    let u16_start: usize = text.chars().take(ca).map(char::len_utf16).sum();
                    let u16_end: usize = text.chars().take(cb).map(char::len_utf16).sum();
                    hits.push(Hit {
                        path: d
                            .path
                            .as_deref()
                            .map(|p| p.display().to_string())
                            .unwrap_or_default(),
                        line: line_idx + 1,
                        col: u16_start,
                        text: text.chars().take(240).collect(),
                        start: u16_start.min(240),
                        end: u16_end.min(240),
                    });
                    total_hits += 1;
                }
            }
            if !hits.is_empty() {
                groups.push(Group {
                    rel: d.title(),
                    path: d
                        .path
                        .as_deref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default(),
                    doc_id: Some(d.id),
                    hits,
                });
            }
        }
        self.fif.rows = groups
            .iter()
            .enumerate()
            .flat_map(|(gi, g)| {
                std::iter::once(FRow::File(gi))
                    .chain((0..g.hits.len()).map(move |hi| FRow::Hit(gi, hi)))
            })
            .collect();
        self.fif.status = if current_only {
            format!("{total_hits} 件 (現在のタブ)")
        } else {
            format!(
                "{} 件 / {} タブ (開いている {} タブを検索)",
                total_hits,
                groups.len(),
                self.docs.len()
            )
        };
        self.fif.groups = groups;
        self.fif.scroll = 0;
        self.invalidate();
    }

    /// 一括置換(全タブまたはフォルダ内検索結果のファイル群)
    pub fn run_fif_replace(&mut self) {
        if self.fif.query.text.is_empty() || self.fif.running {
            return;
        }
        let re = match crate::search::build(
            &self.fif.query.text,
            self.fif.case,
            self.fif.word,
            self.fif.regex,
        ) {
            Ok(re) => re,
            Err(e) => {
                self.fif.status = format!("\u{26a0} {e}");
                self.invalidate();
                return;
            }
        };
        let repl = self.fif.replace.text.clone();
        let literal = !self.fif.regex;
        if matches!(self.fif.scope, FifScope::OpenTabs | FifScope::CurrentTab) {
            let current_only = self.fif.scope == FifScope::CurrentTab;
            let scope_desc = if current_only {
                "現在のタブ".to_string()
            } else {
                format!("開いている全タブ({} 件)", self.docs.len())
            };
            if !dialogs::confirm(
                self.hwnd,
                &format!(
                    "{scope_desc}で「{}」を「{}」へ一括置換しますか？\n(Ctrl+Z で元に戻せます)",
                    self.fif.query.text, repl
                ),
            ) {
                return;
            }
            let (mut total, mut tabs) = (0usize, 0usize);
            let indices: Vec<usize> = if current_only {
                vec![self.active]
            } else {
                (0..self.docs.len()).collect()
            };
            for idx in indices {
                let d = &mut self.docs[idx];
                if d.tail.is_some() {
                    continue;
                }
                if let Some((s, e, new_text, n)) =
                    crate::search::replace_all(&d.rope, &re, &repl, literal)
                {
                    d.apply(s, e - s, &new_text, true);
                    total += n;
                    tabs += 1;
                }
            }
            self.run_fif_tabs(current_only);
            self.fif.status = format!("{total} 件を置換しました ({tabs} タブ)");
            self.reveal();
            return;
        }
        // フォルダ内一括置換: 直前の検索で一致したファイルを対象にする
        let paths: Vec<PathBuf> = self
            .fif
            .groups
            .iter()
            .filter(|g| !g.path.is_empty())
            .map(|g| PathBuf::from(&g.path))
            .collect();
        if paths.is_empty() {
            self.fif.status = "先に「検索」を実行して対象ファイルを絞り込んでください".into();
            self.invalidate();
            return;
        }
        if !dialogs::confirm(
            self.hwnd,
            &format!(
                "検索結果の {} ファイルで「{}」を「{}」へ一括置換しますか？\n(保存履歴が有効な場合、上書き前の版は履歴に残ります)",
                paths.len(),
                self.fif.query.text,
                repl
            ),
        ) {
            return;
        }
        let hist_dir = self.data_dir.join("history");
        let limits = sobapad_core::history::Limits::from_settings(&self.settings);
        let keep_hist = self.settings.history_enabled;
        let (mut total, mut files_done, mut failed) = (0usize, 0usize, 0usize);
        for p in &paths {
            let Ok(bytes) = std::fs::read(p) else {
                failed += 1;
                continue;
            };
            let Ok(dec) = sobapad_core::file::decode_detailed(&bytes, None) else {
                failed += 1;
                continue;
            };
            let rope = ropey::Rope::from_str(&dec.text);
            let Some((s, e, new_part, n)) = crate::search::replace_all(&rope, &re, &repl, literal)
            else {
                continue;
            };
            let mut updated = rope;
            updated.remove(s..e);
            updated.insert(s, &new_part);
            let full = updated.to_string();
            let Ok(encoded) = sobapad_core::file::encode(&full, &dec.meta) else {
                failed += 1;
                continue;
            };
            if keep_hist {
                let ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0);
                let _ = sobapad_core::history::snapshot(&hist_dir, p, &encoded, ms, &limits);
            }
            if sobapad_core::file::atomic_write(p, &encoded).is_ok() {
                total += n;
                files_done += 1;
                // 既にタブで開いているファイルも再読込して同期する
                let canon = std::fs::canonicalize(p).ok();
                for d in &mut self.docs {
                    if !d.dirty
                        && d.path
                            .as_deref()
                            .and_then(|q| std::fs::canonicalize(q).ok())
                            == canon
                    {
                        let _ = d.reload();
                    }
                }
            } else {
                failed += 1;
            }
        }
        self.fif.status = if failed > 0 {
            format!("{total} 件を置換 ({files_done} ファイル完了 / {failed} 件失敗)")
        } else {
            format!("{total} 件を置換しました ({files_done} ファイル)")
        };
        self.invalidate();
    }

    /// 検索スレッドの完了(WM_FIF_DONE)
    pub fn fif_done(&mut self) {
        let res = self.fif.shared.lock().unwrap().take();
        self.fif.running = false;
        let Some(res) = res else { return };
        match res {
            Err(e) => self.fif.status = format!("\u{26a0} {e}"),
            Ok(r) => {
                let root = self.fif.folder.clone().unwrap_or_default();
                let mut groups: Vec<Group> = Vec::new();
                for h in &r.hits {
                    if groups.last().map(|g| g.path != h.path).unwrap_or(true) {
                        let rel = Path::new(&h.path)
                            .strip_prefix(&root)
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|_| h.path.clone());
                        groups.push(Group {
                            rel,
                            path: h.path.clone(),
                            doc_id: None,
                            hits: Vec::new(),
                        });
                    }
                    groups.last_mut().unwrap().hits.push(h.clone());
                }
                self.fif.rows = groups
                    .iter()
                    .enumerate()
                    .flat_map(|(gi, g)| {
                        std::iter::once(FRow::File(gi))
                            .chain((0..g.hits.len()).map(move |hi| FRow::Hit(gi, hi)))
                    })
                    .collect();
                let mut parts = vec![
                    format!("{} 件 / {} ファイル", r.hits.len(), groups.len()),
                    format!("{} ファイルを検索", r.files_scanned),
                ];
                if r.files_skipped > 0 {
                    parts.push(format!(
                        "{} ファイルは対象外(バイナリ・巨大)",
                        r.files_skipped
                    ));
                }
                if r.truncated {
                    parts.push("上限に達したため打ち切りました".into());
                }
                if r.cancelled {
                    parts.push("中止しました".into());
                }
                self.fif.status = parts.join(" / ");
                self.fif.groups = groups;
            }
        }
        self.invalidate();
    }

    // ---- 配置 ----
    fn fif_cells(&self) -> Vec<(C, Hot)> {
        let (sc, y0, w) = (self.g.scale, self.fif_y0(), self.client_width());
        let r1 = (y0 + 6.0 * sc, y0 + 32.0 * sc);
        let r2 = (y0 + 38.0 * sc, y0 + 64.0 * sc);
        let mut v = vec![(C(12.0 * sc, r1.0, 290.0 * sc, r1.1), Hot::Query)];
        let mut x = 298.0 * sc;
        let scope_label = match self.fif.scope {
            FifScope::Folder => "対象: フォルダ",
            FifScope::OpenTabs => "対象: 全タブ",
            FifScope::CurrentTab => "対象: 現在タブ",
        };
        for (h, label) in [
            (Hot::Case, "Aa"),
            (Hot::Word, "単語"),
            (Hot::Regex, ".*"),
            (Hot::Scope, scope_label),
            (Hot::Go, "検索"),
            (Hot::Stop, "中止"),
        ] {
            let bw = self.ui_width(label) + 16.0 * sc;
            v.push((C(x, r1.0, x + bw, r1.1), h));
            x += bw + 4.0 * sc;
        }
        v.push((C(w - 36.0 * sc, r1.0, w - 8.0 * sc, r1.1), Hot::Close));
        // 2 行目: 置換欄 + 一括置換 + (フォルダモード時はフォルダ・対象フィルタ)
        v.push((C(12.0 * sc, r2.0, 290.0 * sc, r2.1), Hot::Replace));
        let mut x2 = 298.0 * sc;
        let rw = self.ui_width("一括置換") + 16.0 * sc;
        v.push((C(x2, r2.0, x2 + rw, r2.1), Hot::ReplaceAll));
        x2 += rw + 8.0 * sc;
        if self.fif.scope == FifScope::Folder {
            let rem = (w - x2 - 12.0 * sc).max(160.0 * sc);
            let folder_w = (rem * 0.58).min(340.0 * sc);
            v.push((C(x2, r2.0, x2 + folder_w, r2.1), Hot::Folder));
            let inc_x = x2 + folder_w + 6.0 * sc;
            let inc_w = (w - inc_x - 12.0 * sc).clamp(100.0 * sc, 240.0 * sc);
            v.push((C(inc_x, r2.0, inc_x + inc_w, r2.1), Hot::Include));
        }
        v
    }

    fn fif_list(&self) -> C {
        let (sc, y0) = (self.g.scale, self.fif_y0());
        C(
            0.0,
            y0 + 88.0 * sc,
            self.client_width(),
            self.client_height() - self.g.bot_px,
        )
    }

    fn fif_rows_visible(&self) -> usize {
        let l = self.fif_list();
        (((l.3 - l.1) / (20.0 * self.g.scale)) as usize).max(1)
    }

    fn fif_hot(&self, x: f32, y: f32) -> Option<Hot> {
        if !self.fif.open || y < self.fif_y0() || y >= self.client_height() - self.g.bot_px {
            return None;
        }
        if let Some((_, h)) = self.fif_cells().into_iter().find(|(c, _)| c.has(x, y)) {
            return Some(h);
        }
        let l = self.fif_list();
        if l.has(x, y) {
            let row = self.fif.scroll + ((y - l.1) / (20.0 * self.g.scale)) as usize;
            if row < self.fif.rows.len() {
                return Some(Hot::Row(row));
            }
        }
        None
    }

    /// クリック。パネル内なら true。
    pub fn fif_click(&mut self, x: f32, y: f32) -> bool {
        if !self.fif.open || y < self.fif_y0() || y >= self.client_height() - self.g.bot_px {
            return false;
        }
        match self.fif_hot(x, y) {
            Some(hot @ (Hot::Query | Hot::Replace | Hot::Include)) => {
                let cells = self.fif_cells();
                let left = cells
                    .iter()
                    .find(|(_, h)| *h == hot)
                    .map(|(c, _)| c.0)
                    .unwrap_or(0.0);
                let text = match hot {
                    Hot::Query => self.fif.query.text.clone(),
                    Hot::Replace => self.fif.replace.text.clone(),
                    _ => self.fif.include.text.clone(),
                };
                let pos = self.field_hit(&text, x - left - 6.0 * self.g.scale);
                self.find.focus = match hot {
                    Hot::Query => Focus::FifQuery,
                    Hot::Replace => Focus::FifReplace,
                    _ => Focus::FifInclude,
                };
                let f = match hot {
                    Hot::Query => &mut self.fif.query,
                    Hot::Replace => &mut self.fif.replace,
                    _ => &mut self.fif.include,
                };
                f.move_to(pos, false);
            }
            Some(Hot::Case) => self.fif.case = !self.fif.case,
            Some(Hot::Word) => self.fif.word = !self.fif.word,
            Some(Hot::Regex) => self.fif.regex = !self.fif.regex,
            Some(Hot::Scope) => {
                self.fif.scope = match self.fif.scope {
                    FifScope::Folder => FifScope::OpenTabs,
                    FifScope::OpenTabs => FifScope::CurrentTab,
                    FifScope::CurrentTab => FifScope::Folder,
                };
            }
            Some(Hot::Go) => self.run_fif(),
            Some(Hot::Stop) => self.fif.cancel.store(true, Ordering::Relaxed),
            Some(Hot::ReplaceAll) => self.run_fif_replace(),
            Some(Hot::Close) => self.close_fif(),
            Some(Hot::Folder) => {
                if let Some(d) = dialogs::pick_folder(self.hwnd) {
                    self.fif.folder = Some(d);
                }
            }
            Some(Hot::Row(i)) => self.fif_open_row(i),
            None => {}
        }
        self.invalidate();
        true
    }

    /// 結果の行を開く(ファイルを開き、一致箇所を選択する)
    fn fif_open_row(&mut self, i: usize) {
        let Some(FRow::Hit(gi, hi)) = self.fif.rows.get(i).copied() else {
            return;
        };
        let (doc_id, path, hit) = (
            self.fif.groups[gi].doc_id,
            self.fif.groups[gi].path.clone(),
            self.fif.groups[gi].hits[hi].clone(),
        );
        if let Some(id) = doc_id {
            if let Some(idx) = self.docs.iter().position(|d| d.id == id) {
                self.switch(idx);
            } else {
                return;
            }
        } else {
            self.open_path(Path::new(&path));
        }
        self.find.focus = Focus::Editor;
        let d = self.doc();
        let line = hit
            .line
            .saturating_sub(1)
            .min(d.line_count().saturating_sub(1));
        let text: String = d.rope.line(line).chars().take(d.line_len(line)).collect();
        let from = chars_before(&text, hit.col);
        let matched = &hit.text.encode_utf16().collect::<Vec<u16>>()[hit
            .start
            .min(hit.text.encode_utf16().count())
            ..hit.end.min(hit.text.encode_utf16().count())];
        let len = String::from_utf16_lossy(matched).chars().count();
        let (a, b) = (d.lc_to_pos(line, from), d.lc_to_pos(line, from + len));
        let d = self.doc_mut();
        d.anchor = a;
        d.caret = b;
        self.reveal();
    }

    pub fn fif_wheel(&mut self, rows: isize) -> bool {
        if !self.fif.open || self.mouse.1 < self.fif_y0() {
            return false;
        }
        let max = self.fif.rows.len().saturating_sub(self.fif_rows_visible());
        self.fif.scroll = (self.fif.scroll as isize + rows).clamp(0, max as isize) as usize;
        self.invalidate();
        true
    }

    pub fn place_ime_fif(&self) {
        let sc = self.g.scale;
        let (hot, f) = match self.find.focus {
            Focus::FifQuery => (Hot::Query, &self.fif.query),
            Focus::FifReplace => (Hot::Replace, &self.fif.replace),
            _ => (Hot::Include, &self.fif.include),
        };
        let Some((c, _)) = self.fif_cells().into_iter().find(|(_, h)| *h == hot) else {
            return;
        };
        let x = c.0 + 6.0 * sc + self.field_x(&f.text, f.caret);
        unsafe {
            let ctx = ImmGetContext(self.hwnd);
            if !ctx.is_invalid() {
                let cf = CANDIDATEFORM {
                    dwIndex: 0,
                    dwStyle: CFS_CANDIDATEPOS,
                    ptCurrentPos: POINT {
                        x: x as i32,
                        y: c.3 as i32,
                    },
                    rcArea: RECT::default(),
                };
                let _ = ImmSetCandidateWindow(ctx, &cf);
                let _ = ImmReleaseContext(self.hwnd, ctx);
            }
        }
    }

    // ---- 描画 ----
    pub fn draw_fif(&self, rt: &ID2D1HwndRenderTarget, p: &Pal) {
        if !self.fif.open {
            return;
        }
        let (sc, y0, w) = (self.g.scale, self.fif_y0(), self.client_width());
        let bottom = self.client_height() - self.g.bot_px;
        unsafe {
            let br = |c: u32, a: f32| rt.CreateSolidColorBrush(&rgb(c, a), None).unwrap();
            let (b_bg, b_surface, b_text, b_muted, b_border, b_accent) = (
                br(p.bg, 1.0),
                br(p.surface, 1.0),
                br(p.text, 1.0),
                br(p.muted, 1.0),
                br(p.border, 1.0),
                br(p.accent, 1.0),
            );
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: 0.0,
                    top: y0,
                    right: w,
                    bottom,
                },
                &b_bg,
            );
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: 0.0,
                    top: y0,
                    right: w,
                    bottom: y0 + 1.0,
                },
                &b_border,
            );
            for (c, hot) in self.fif_cells() {
                let rr = D2D1_ROUNDED_RECT {
                    rect: c.d2d(),
                    radiusX: 4.0 * sc,
                    radiusY: 4.0 * sc,
                };
                let yc = (c.1 + c.3) / 2.0;
                match hot {
                    Hot::Query | Hot::Replace | Hot::Include => {
                        let (f, focused, ph) = match hot {
                            Hot::Query => (
                                &self.fif.query,
                                self.find.focus == Focus::FifQuery,
                                match self.fif.scope {
                                    FifScope::OpenTabs => "開いている全タブを検索",
                                    FifScope::CurrentTab => "現在のタブ内を一覧検索",
                                    FifScope::Folder => "フォルダ内を検索する文字列",
                                },
                            ),
                            Hot::Replace => (
                                &self.fif.replace,
                                self.find.focus == Focus::FifReplace,
                                "置換後の文字列",
                            ),
                            _ => (
                                &self.fif.include,
                                self.find.focus == Focus::FifInclude,
                                "対象: *.ts, *.md(空なら全て)",
                            ),
                        };
                        rt.FillRoundedRectangle(&rr, &b_surface);
                        rt.DrawRoundedRectangle(
                            &rr,
                            if focused { &b_accent } else { &b_border },
                            1.0,
                            None,
                        );
                        rt.PushAxisAlignedClip(
                            &D2D_RECT_F {
                                left: c.0 + 2.0,
                                top: c.1 + 2.0,
                                right: c.2 - 2.0,
                                bottom: c.3 - 2.0,
                            },
                            D2D1_ANTIALIAS_MODE_ALIASED,
                        );
                        let mut text = f.text.clone();
                        if focused && !self.comp.is_empty() {
                            let at = text
                                .char_indices()
                                .nth(f.caret)
                                .map(|(i, _)| i)
                                .unwrap_or(text.len());
                            text.insert_str(at, &self.comp);
                        }
                        if text.is_empty() {
                            self.ui_text(rt, ph, c.0 + 6.0 * sc, yc, &b_muted);
                        } else {
                            let cur = if focused {
                                self.comp.chars().take(self.comp_cur).count()
                            } else {
                                0
                            };
                            let cx = self.field_x(&text, f.caret + cur);
                            let shift = (cx - (c.2 - c.0 - 16.0 * sc)).max(0.0);
                            let tx = c.0 + 6.0 * sc - shift;
                            if f.sel().0 != f.sel().1 {
                                let (a, b) = (
                                    self.field_x(&text, f.sel().0),
                                    self.field_x(&text, f.sel().1),
                                );
                                rt.FillRectangle(
                                    &D2D_RECT_F {
                                        left: tx + a,
                                        top: c.1 + 3.0 * sc,
                                        right: tx + b,
                                        bottom: c.3 - 3.0 * sc,
                                    },
                                    &br(p.sel, 0.5),
                                );
                            }
                            self.ui_text(rt, &text, tx, yc, &b_text);
                            if focused {
                                rt.FillRectangle(
                                    &D2D_RECT_F {
                                        left: tx + cx,
                                        top: c.1 + 4.0 * sc,
                                        right: tx + cx + 1.5 * sc,
                                        bottom: c.3 - 4.0 * sc,
                                    },
                                    &b_text,
                                );
                            }
                        }
                        rt.PopAxisAlignedClip();
                    }
                    Hot::Folder => {
                        rt.DrawRoundedRectangle(&rr, &b_border, 1.0, None);
                        let label = self
                            .fif
                            .folder
                            .as_ref()
                            .map(|d| format!("フォルダ: {}", d.display()))
                            .unwrap_or_else(|| "フォルダを選択…".into());
                        rt.PushAxisAlignedClip(
                            &D2D_RECT_F {
                                left: c.0 + 2.0,
                                top: c.1,
                                right: c.2 - 2.0,
                                bottom: c.3,
                            },
                            D2D1_ANTIALIAS_MODE_ALIASED,
                        );
                        self.ui_text(rt, &label, c.0 + 8.0 * sc, yc, &b_text);
                        rt.PopAxisAlignedClip();
                    }
                    _ => {
                        let on = (hot == Hot::Case && self.fif.case)
                            || (hot == Hot::Word && self.fif.word)
                            || (hot == Hot::Regex && self.fif.regex);
                        if on {
                            rt.FillRoundedRectangle(&rr, &br(p.accent, 1.0));
                        } else if hot != Hot::Close {
                            rt.DrawRoundedRectangle(&rr, &b_border, 1.0, None);
                        }
                        let label = match hot {
                            Hot::Case => "Aa",
                            Hot::Word => "単語",
                            Hot::Regex => ".*",
                            Hot::Scope => match self.fif.scope {
                                FifScope::Folder => "対象: フォルダ",
                                FifScope::OpenTabs => "対象: 全タブ",
                                FifScope::CurrentTab => "対象: 現在タブ",
                            },
                            Hot::Go => "検索",
                            Hot::Stop => "中止",
                            Hot::ReplaceAll => "一括置換",
                            _ => "\u{00d7}",
                        };
                        let lw = self.ui_width(label);
                        let dim = (hot == Hot::Stop && !self.fif.running)
                            || (hot == Hot::Go && self.fif.running);
                        self.ui_text(
                            rt,
                            label,
                            (c.0 + c.2) / 2.0 - lw / 2.0,
                            yc,
                            if on {
                                &b_surface
                            } else if dim || hot == Hot::Close {
                                &b_muted
                            } else {
                                &b_text
                            },
                        );
                    }
                }
            }
            // 状態表示(2 行目と結果一覧の間)
            self.ui_text(rt, &self.fif.status, 12.0 * sc, y0 + 76.0 * sc, &b_muted);
            // 結果(ファイルごと)
            let l = self.fif_list();
            let fmt = self.g.fmt.clone().unwrap();
            rt.PushAxisAlignedClip(&l.d2d(), D2D1_ANTIALIAS_MODE_ALIASED);
            let rh = 20.0 * sc;
            for i in 0..self.fif_rows_visible() {
                let Some(row) = self.fif.rows.get(self.fif.scroll + i).copied() else {
                    break;
                };
                let y = l.1 + i as f32 * rh;
                let yc = y + rh / 2.0;
                match row {
                    FRow::File(gi) => {
                        let g = &self.fif.groups[gi];
                        self.ui_text(
                            rt,
                            &format!("{}  ({})", g.rel, g.hits.len()),
                            12.0 * sc,
                            yc,
                            &b_text,
                        );
                    }
                    FRow::Hit(gi, hi) => {
                        let h = &self.fif.groups[gi].hits[hi];
                        let hovered = self.hover == crate::hover::Hover::Fif(self.fif.scroll + i);
                        if hovered {
                            rt.FillRectangle(
                                &D2D_RECT_F {
                                    left: 0.0,
                                    top: y,
                                    right: w,
                                    bottom: y + rh,
                                },
                                &b_border,
                            );
                        }
                        let num = h.line.to_string();
                        let nw = self.ui_width(&num);
                        self.ui_text(rt, &num, 56.0 * sc - nw, yc, &b_muted);
                        let u: Vec<u16> = h.text.encode_utf16().collect();
                        let layout = self.layout(&h.text);
                        let tx = 70.0 * sc;
                        let x_at = |i: usize| {
                            let (mut x, mut yy) = (0f32, 0f32);
                            let mut m = DWRITE_HIT_TEST_METRICS::default();
                            let _ = layout.HitTestTextPosition(
                                i.min(u.len()) as u32,
                                false,
                                &mut x,
                                &mut yy,
                                &mut m,
                            );
                            x
                        };
                        rt.FillRectangle(
                            &D2D_RECT_F {
                                left: tx + x_at(h.start),
                                top: y + 1.0,
                                right: tx + x_at(h.end),
                                bottom: y + rh - 1.0,
                            },
                            &br(p.match_bg, 1.0),
                        );
                        rt.DrawText(
                            &u,
                            &fmt,
                            &D2D_RECT_F {
                                left: tx,
                                top: y + (rh - self.g.lh) / 2.0 + self.g.ty,
                                right: w,
                                bottom: y + rh,
                            },
                            &b_text,
                            D2D1_DRAW_TEXT_OPTIONS_NONE,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                }
            }
            rt.PopAxisAlignedClip();
        }
    }
}

impl App {
    /// パネル内のホバー(結果の行ならその位置、それ以外のパネル内は None 扱いの Hover::None)
    pub fn fif_hover(&self, x: f32, y: f32) -> Option<crate::hover::Hover> {
        use crate::hover::Hover;
        if !self.fif.open || y < self.fif_y0() || y >= self.client_height() - self.g.bot_px {
            return None;
        }
        Some(match self.fif_hot(x, y) {
            Some(Hot::Row(i)) if matches!(self.fif.rows.get(i), Some(FRow::Hit(..))) => {
                Hover::Fif(i)
            }
            Some(Hot::Query | Hot::Replace | Hot::Include) => Hover::FifField,
            Some(Hot::Row(_)) | None => Hover::None,
            Some(_) => Hover::FifButton,
        })
    }
}

impl App {
    /// フォルダ内検索の結果一覧のスクロールバー用の情報
    pub(crate) fn fif_bar(&self) -> Option<crate::vscroll::Bar> {
        if !self.fif.open {
            return None;
        }
        let (l, rows) = (self.fif_list(), self.fif_rows_visible());
        let total = self.fif.rows.len();
        (total > rows).then_some(crate::vscroll::Bar {
            right: l.2,
            top: l.1,
            bottom: l.3,
            total: total as f32,
            view: rows as f32,
            off: self.fif.scroll as f32,
        })
    }

    pub(crate) fn fif_bar_set(&mut self, off: f32) {
        let max = self.fif.rows.len().saturating_sub(self.fif_rows_visible());
        self.fif.scroll = (off.round().max(0.0) as usize).min(max);
        self.invalidate();
    }
}
