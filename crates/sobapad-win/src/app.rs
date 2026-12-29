//! アプリの状態(タブ群・表示状態)とコマンド。ウィンドウメッセージの解釈は main.rs、描画は render.rs。

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND, RECT};
use windows::Win32::Graphics::Gdi::InvalidateRect;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;

use sobapad_core::file::stamp_of;
use sobapad_core::recent::{read_recent, sanitize, write_recent};
use sobapad_core::settings::{Settings, read_settings, write_settings};

use crate::dialogs::{self, Answer};
use crate::doc::Doc;
use crate::fif::Fif;
use crate::find::{FindState, Focus};
use crate::gfx::{Gfx, Pal};
use crate::history_ui::HistoryUi;
use crate::hover::Hover;
use crate::palette::Palette;
use crate::panel::OutlinePanel;
use crate::session::SessionState;
use crate::settings_ui::SettingsUi;
use crate::sidebar::Sidebar;

const CF_UNICODETEXT: u32 = 13;
/// 長大行は表示窓の分だけ描画・計測する(横スクロール)
pub const MAX_DRAW_COLS: usize = 400;

pub struct App {
    pub hwnd: HWND,
    pub docs: Vec<Doc>,
    pub active: usize,
    pub g: Gfx,
    /// IME の未確定文字(自前で同じフォントで描く)と、その中のカーソル位置(UTF-16)
    pub comp: String,
    pub comp_cur: usize,
    pub dragging: bool,
    /// WM_CHAR のサロゲート前半
    pub high: Option<u16>,
    /// UI(パレット・検索欄等)で Enter を処理した直後の WM_CHAR(13) を無視する
    pub skip_next_cr: bool,
    pub dark: bool,
    /// 読み込んだテーマ(組み込み + ユーザー)と、専用パレット(ライト/ダーク以外のテーマのとき)
    pub themes: Vec<crate::theme::ThemeDef>,
    pub custom_pal: Option<Pal>,
    pub assist: Option<crate::complete::Assist>,
    pub hover: Hover,
    /// タブ列の横スクロール量(px)
    pub tab_scroll: f32,
    /// 折りたたみのクリック領域 (x0, y0, x1, y1, 行)。描画のたびに更新する
    pub fold_hits: Vec<(f32, f32, f32, f32, usize)>,
    /// 矩形選択中: (起点の行, 起点の x 座標[本文の左端が 0])
    pub rect: Option<(usize, f32)>,
    /// マウス位置(ツールチップの表示位置)・ツールチップ表示中か・☰ のホバー背景の濃さ(0〜1)
    pub mouse: (f32, f32),
    /// 別のウィンドウから移されたタブで開いたウィンドウ(セッションの保存・復元をしない)
    pub secondary: bool,
    /// 新しいウィンドウへ移している途中のタブ
    pub detach: Option<crate::detach::Pending>,
    /// 別のウィンドウへ移し終えたら、このウィンドウを閉じる(移したタブが最後の 1 つだったとき)
    pub detach_close: bool,
    /// 言語の自動判定: 直前のタイマーで見た (文書 ID, 版) と、判定済みの (文書 ID, 版)
    pub sniff_seen: (u32, u64),
    pub sniff_done: (u32, u64),
    /// タブのドラッグ中: (文書 ID, 押した位置の x, 動かしたか)
    pub tab_drag: Option<(u32, f32, bool)>,
    /// Cache of wrapped rows per logical line (layout of long lines is expensive)
    pub rows_cache: std::cell::RefCell<crate::layout::RowsCache>,
    pub tip: bool,
    pub menu_fade: f32,
    /// WM_MOUSELEAVE を要求済みか
    pub tracking: bool,
    pub find: FindState,
    pub outline: OutlinePanel,
    pub fif: Fif,
    pub sidebar: Sidebar,
    pub sui: SettingsUi,
    pub tui: crate::theme_ui::ThemePanel,
    pub fnt: crate::font_ui::FontPanel,
    pub scut: crate::shortcut_ui::ShortcutPanel,
    pub md: crate::mdview::MdState,
    pub csv: std::cell::RefCell<crate::csvview::CsvCache>,
    /// 右クリックしたリンクのアドレス(閲覧ビュー)
    pub md_ctx_link: Option<String>,
    /// 縦スクロールバーのドラッグ状態
    pub vbar: crate::vscroll::VBar,
    /// ミニマップのドラッグ状態
    pub minimap: crate::minimap::MinimapState,
    /// 支援技術へ最後に通知した (タブ, カーソル, 選択の起点)
    pub uia_last: Option<(u32, usize, usize)>,
    pub hist: HistoryUi,
    pub split: crate::split::SplitState,
    pub compare: crate::compare_ui::CompareUi,
    /// 空白・タブ・改行の可視化(現行は既定でオン)
    pub show_marks: bool,
    /// 最近使ったファイル(新しい順。現行版と同じ recent.json)
    pub recent: Vec<String>,
    /// 閉じたタブの履歴(Ctrl+Shift+T)
    pub closed: crate::closed::ClosedStack,
    pub palette: Palette,
    pub sess: SessionState,
    /// 設定(settings.json)と、その置き場
    pub settings: Settings,
    pub data_dir: PathBuf,
    /// ステータスバーのクリック領域 (x0, x1, 種類)。描画のたびに更新する
    pub status_hits: Vec<(f32, f32, StatusHit)>,
    /// 畳んだ項目(表示名, 種類)と、「⋯」ボタンの左端
    pub status_hidden: Vec<(String, StatusHit)>,
    pub status_more_x: f32,
    /// 一時メッセージ(ステータスバーに 4 秒出す)
    pub msg: String,
    /// 文字数メニューの「クリックでコピー」の値
    pub stat_copy: Vec<String>,
    /// 簡易キーマクロ(記録・再生)
    pub keymacro: crate::keymacro::KeyMacro,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StatusHit {
    Theme,
    Encoding,
    Eol,
    Wrap,
    Top,
    Count,
    Lang,
    // 設定画面を開く項目
    Assist,
    Font,
    Marks,
    Sidebar,
    Outline,
    Settings,
    /// 幅が足りないときに畳んだ項目のメニュー
    More,
    /// 末尾追従(tail)モードの表示・解除
    Tail,
    /// インデント(スペース/タブ・タブ幅)
    Indent,
    /// キーマクロ記録中バッジ(クリックで記録終了)
    MacroRec,
    /// 画面分割(左右・上下・解除・同期スクロール)
    Split,
}

impl StatusHit {
    /// クリックで動く項目か(手のひらカーソル・ホバー色の対象)
    pub fn is_active(self) -> bool {
        matches!(
            self,
            StatusHit::Theme
                | StatusHit::Encoding
                | StatusHit::Eol
                | StatusHit::Wrap
                | StatusHit::Top
                | StatusHit::Count
                | StatusHit::Lang
                | StatusHit::Outline
                | StatusHit::Sidebar
                | StatusHit::Marks
                | StatusHit::Settings
                | StatusHit::More
                | StatusHit::Tail
                | StatusHit::Indent
                | StatusHit::MacroRec
                | StatusHit::Assist
                | StatusHit::Font
                | StatusHit::Split
        )
    }
}

impl App {
    pub fn new(hwnd: HWND) -> App {
        let data_dir = data_dir();
        let _ = crate::user_lang::reload(&data_dir);
        let settings = read_settings(&data_dir);
        let recent = read_recent(&data_dir);
        let themes = crate::theme::load_all(&data_dir);
        let (dark, custom_pal) = crate::theme::initial(&themes, &settings.theme, system_dark());
        let g = Gfx {
            cfg: crate::gfx::FontCfg {
                family: settings.font_family.clone(),
                fallback: settings.fallback_family.clone(),
                size: settings.font_size,
                line_height: settings.line_height,
            },
            ..Gfx::default()
        };
        App {
            hwnd,
            docs: vec![new_doc(&settings)],
            active: 0,
            g,
            comp: String::new(),
            comp_cur: 0,
            dragging: false,
            high: None,
            skip_next_cr: false,
            dark,
            custom_pal,
            assist: None,
            themes,
            hover: Hover::None,
            tab_scroll: 0.0,
            fold_hits: Vec::new(),
            rect: None,
            mouse: (0.0, 0.0),
            secondary: false,
            detach: None,
            detach_close: false,
            sniff_seen: (0, 0),
            sniff_done: (0, 0),
            tab_drag: None,
            rows_cache: Default::default(),
            tip: false,
            menu_fade: 0.0,
            tracking: false,
            find: FindState::default(),
            outline: OutlinePanel::default(),
            fif: Fif::default(),
            sidebar: Sidebar::default(),
            sui: SettingsUi::default(),
            tui: Default::default(),
            fnt: Default::default(),
            scut: Default::default(),
            md: Default::default(),
            csv: Default::default(),
            md_ctx_link: None,
            vbar: Default::default(),
            minimap: Default::default(),
            uia_last: None,
            hist: HistoryUi::default(),
            split: Default::default(),
            compare: Default::default(),
            show_marks: true,
            recent,
            closed: Default::default(),
            palette: Palette::default(),
            sess: SessionState::default(),
            settings,
            data_dir,
            status_hits: Vec::new(),
            status_hidden: Vec::new(),
            status_more_x: 0.0,
            msg: String::new(),
            stat_copy: Vec::new(),
            keymacro: Default::default(),
        }
    }

    pub fn doc(&self) -> &Doc {
        &self.docs[self.active]
    }
    pub fn doc_mut(&mut self) -> &mut Doc {
        &mut self.docs[self.active]
    }

    pub fn client_width(&self) -> f32 {
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut rc);
        }
        rc.right as f32
    }

    /// 折り返しの設定を変えて保存する(`mode` は "off" / "window" / "column")
    pub fn set_wrap(&mut self, mode: &str, column: Option<u32>) {
        self.settings.wrap_mode = mode.to_string();
        if let Some(c) = column {
            self.settings.column = c.clamp(20, 400);
        }
        let _ = write_settings(&self.data_dir, &self.settings);
        let d = self.doc_mut();
        d.top_sub = 0;
        d.left = 0;
    }

    pub fn client_height(&self) -> f32 {
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut rc);
        }
        rc.bottom as f32
    }

    /// ステータスバーのクリック
    pub fn status_click(&mut self, x: f32) {
        let hit = self
            .status_hits
            .iter()
            .find(|(a, b, _)| x >= *a && x < *b)
            .map(|h| (h.0, h.2));
        if let Some((x0, h)) = hit {
            self.status_action(h, x0);
        }
    }

    /// ステータスバーの項目の動作(畳んだ項目のメニューからも使う)
    pub fn status_action(&mut self, h: StatusHit, x0: f32) {
        match h {
            StatusHit::Theme => self.toggle_theme_panel(),
            StatusHit::Encoding => self.open_encoding_menu(x0),
            StatusHit::Eol => self.open_eol_menu(x0),
            StatusHit::Wrap => self.open_wrap_menu(x0),
            StatusHit::Top => self.open_top_menu(x0),
            StatusHit::Count => self.open_stats_menu(x0),
            StatusHit::Lang => self.open_lang_menu(x0),
            StatusHit::Outline => self.toggle_outline(),
            StatusHit::Sidebar => self.toggle_sidebar(),
            StatusHit::Marks => self.exec(crate::menu::Cmd::ToggleMarks),
            StatusHit::Assist => self.open_assist_menu(x0),
            StatusHit::Font => self.toggle_font_panel(),
            StatusHit::Settings => self.open_settings(),
            StatusHit::More => self.open_more_menu(x0),
            StatusHit::Tail => self.toggle_tail(),
            StatusHit::Indent => self.open_indent_menu(x0),
            StatusHit::MacroRec => self.macro_toggle_record(),
            StatusHit::Split => self.open_split_menu(x0),
        }
    }

    pub fn invalidate(&self) {
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    // ---- タブ ----
    pub fn switch(&mut self, i: usize) {
        if i < self.docs.len() {
            self.active = i;
            self.comp.clear();
            self.split_on_tab_switch();
            self.tab_into_view();
            self.reveal();
        }
    }

    pub fn next_tab(&mut self, delta: isize) {
        let n = self.docs.len() as isize;
        self.switch((self.active as isize + delta).rem_euclid(n) as usize);
    }

    pub fn new_tab(&mut self) {
        self.docs.push(new_doc(&self.settings));
        self.switch(self.docs.len() - 1);
    }

    /// 閉じたタブを復元する(直近または指定番号)
    pub fn reopen_closed_tab(&mut self, rev_idx: Option<usize>) {
        let popped = match rev_idx {
            Some(i) => self.closed.take_rev(i),
            None => self.closed.pop(),
        };
        let Some(tab) = popped else {
            self.flash("復元できる閉じたタブがありません");
            return;
        };
        let d = tab.into_doc();
        let replace = self.docs.len() == 1
            && self.docs[0].path.is_none()
            && !self.docs[0].dirty
            && self.docs[0].len_chars() == 0;
        if replace {
            self.docs[0] = d;
            self.switch(0);
        } else {
            self.docs.push(d);
            self.switch(self.docs.len() - 1);
        }
    }

    /// 指定の行・桁(0 始まり)へカーソルを移動する
    pub fn goto_line_col(&mut self, line: usize, col: usize) {
        let d = self.doc_mut();
        let pos = d.lc_to_pos(line, col);
        d.unfold_containing(line);
        d.move_to(pos, false);
        self.reveal();
    }

    /// フォントサイズを増減する(Ctrl+ホイール / Ctrl++ / Ctrl+-)
    pub fn zoom_by(&mut self, delta: f32) {
        let next = (self.settings.font_size + delta).clamp(8.0, 48.0);
        if (next - self.settings.font_size).abs() > 1e-3 {
            self.settings.font_size = next;
            self.settings_changed();
            self.flash(&format!("フォントサイズ: {:.0}pt", self.settings.font_size));
        }
    }

    /// フォントサイズを既定(14pt)に戻す(Ctrl+0)
    pub fn zoom_reset(&mut self) {
        let def = Settings::default().font_size;
        if (self.settings.font_size - def).abs() > 1e-3 {
            self.settings.font_size = def;
            self.settings_changed();
        }
        self.flash(&format!("フォントサイズ: {:.0}pt", self.settings.font_size));
    }

    /// 横スクロール(折り返しオフ時)
    pub fn hscroll_by(&mut self, delta_cols: isize) {
        if self.settings.wrap_mode != "off" {
            return;
        }
        let d = self.doc_mut();
        d.left = (d.left as isize + delta_cols).max(0) as usize;
        self.invalidate();
    }

    /// タブを閉じる。未保存なら確認し、キャンセルされたら false。最後の 1 つを閉じたら空の文書に置き換える。
    pub fn close_tab(&mut self, i: usize) -> bool {
        if i >= self.docs.len() {
            return false;
        }
        if self.docs[i].dirty {
            self.switch(i);
            match dialogs::ask_save(self.hwnd, &self.docs[i].title()) {
                Answer::Cancel => return false,
                Answer::Save => {
                    if !self.save(false) {
                        return false;
                    }
                }
                Answer::Discard => {}
            }
        }
        self.closed.push(&self.docs[i]);
        self.docs.remove(i);
        if self.docs.is_empty() {
            self.docs.push(new_doc(&self.settings));
        }
        if i < self.active {
            self.active -= 1;
        }
        self.active = self.active.min(self.docs.len() - 1);
        // タブが減ったら、右端の空きを詰めて現在のタブを見える位置に置く
        self.tab_into_view();
        self.reveal();
        true
    }

    /// 終了前の確認。すべての未保存タブを順に確認し、1 つでもキャンセルされたら false。
    pub fn confirm_exit(&mut self) -> bool {
        for i in 0..self.docs.len() {
            if self.docs[i].dirty {
                self.switch(i);
                match dialogs::ask_save(self.hwnd, &self.docs[i].title()) {
                    Answer::Cancel => return false,
                    Answer::Save => {
                        if !self.save(false) {
                            return false;
                        }
                    }
                    Answer::Discard => {}
                }
            }
        }
        true
    }

    // ---- ファイル ----
    pub fn open_paths(&mut self, paths: &[PathBuf]) {
        for p in paths {
            self.open_path(p);
        }
    }

    pub fn open_path(&mut self, p: &Path) {
        let canon = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let clean = clean_path(&canon);
        if let Some(i) = self.docs.iter().position(|d| {
            d.path
                .as_deref()
                .and_then(|q| std::fs::canonicalize(q).ok())
                .as_deref()
                == Some(canon.as_path())
        }) {
            self.switch(i);
            return;
        }
        if !self.open_guard(&clean) {
            return;
        }
        match Doc::open(&clean, None) {
            Ok(mut d) => {
                d.apply_indent_settings(
                    self.settings.tab_size,
                    self.settings.insert_spaces,
                    self.settings.auto_indent_detect,
                );
                // 何も入力していない無題の 1 枚目だけなら、置き換える
                let replace = self.docs.len() == 1
                    && self.docs[0].path.is_none()
                    && !self.docs[0].dirty
                    && self.docs[0].len_chars() == 0;
                self.push_recent(&clean);
                if replace {
                    self.docs[0] = d;
                    self.switch(0);
                } else {
                    self.docs.push(d);
                    self.switch(self.docs.len() - 1);
                }
            }
            Err(e) => dialogs::error(
                self.hwnd,
                &format!("開けませんでした: {}\n{e}", p.display()),
            ),
        }
    }

    /// ファイルを開く前の確認。ファイルでないもの・2GB を超えるものは開かず、
    /// 大きいもの・バイナリ・極端に長い 1 行を持つものは、確認してから開く(固まったりメモリを使い切ったりしないため)
    fn open_guard(&self, p: &Path) -> bool {
        use std::io::Read;
        const BIG: u64 = 256 * 1024 * 1024;
        const HARD: u64 = 2 * 1024 * 1024 * 1024;
        const LONG_LINE: u64 = 2_000_000;
        let Ok(meta) = std::fs::metadata(p) else {
            return true; // 読めない理由は、開く側がエラーとして知らせる
        };
        if !meta.is_file() {
            dialogs::error(
                self.hwnd,
                &format!("ファイルではないため開けません: {}", p.display()),
            );
            return false;
        }
        if meta.len() > HARD {
            dialogs::error(
                self.hwnd,
                &format!("2GB を超えるファイルは開けません: {}", p.display()),
            );
            return false;
        }
        let mut why: Vec<String> = Vec::new();
        if meta.len() > BIG {
            why.push(format!("サイズが大きい({} MB)", meta.len() / 1_000_000));
        }
        let mut head = [0u8; 8000];
        if let Ok(mut f) = std::fs::File::open(p) {
            let n = f.read(&mut head).unwrap_or(0);
            if sobapad_core::file::looks_binary(&head[..n]) {
                why.push("バイナリファイルのようです".to_string());
            }
        }
        if meta.len() <= BIG
            && let Ok(r) = sobapad_core::file::risk_of(p)
            && r.longest_line_bytes > LONG_LINE
        {
            why.push(format!(
                "1 行が非常に長い({:.1} MB)",
                r.longest_line_bytes as f64 / 1e6
            ));
        }
        if why.is_empty() {
            return true;
        }
        dialogs::confirm(
            self.hwnd,
            &format!(
                "{}\n\n{}ため、開くと動作が重くなったり、メモリを多く使ったりします。開きますか?",
                p.display(),
                why.join("・")
            ),
        )
    }

    /// 最近使ったファイルの先頭に加える(重複は除き、30 件まで)
    pub fn push_recent(&mut self, path: &Path) {
        let mut list = vec![path.to_string_lossy().into_owned()];
        list.extend(self.recent.iter().filter(|p| Path::new(p) != path).cloned());
        self.recent = sanitize(list);
        let _ = write_recent(&self.data_dir, self.recent.clone());
    }

    pub fn clear_recent(&mut self) {
        self.recent.clear();
        let _ = write_recent(&self.data_dir, Vec::new());
    }

    /// ウィンドウがアクティブになったとき: 外部で変更されたファイルを検知する。
    /// 未保存の変更がなければそのまま読み直し、あれば確認する。
    pub fn check_external(&mut self) {
        let mut changed = false;
        for i in 0..self.docs.len() {
            if self.docs[i].tail.is_some() {
                continue; // 末尾追従中は tail_tick 側で差分取り込みを行うため、ここで全読込しない
            }
            let Some(path) = self.docs[i].path.clone() else {
                continue;
            };
            let now = stamp_of(&path);
            if now.is_none() || now == self.docs[i].stamp {
                continue; // 変更なし(消えたファイルは、そのまま編集を続けられるようにする)
            }
            let name = self.docs[i].title();
            if self.docs[i].dirty
                && !dialogs::confirm(
                    self.hwnd,
                    &format!(
                        "「{name}」が外部で変更されました。\n未保存の変更を捨てて読み込み直しますか?"
                    ),
                )
            {
                self.docs[i].stamp = now; // 同じ変更で何度も聞かない
                continue;
            }
            if let Err(e) = self.docs[i].reload() {
                self.docs[i].stamp = now;
                dialogs::error(self.hwnd, &format!("読み込み直せませんでした: {name}\n{e}"));
            }
            changed = true;
        }
        if changed {
            self.reveal();
        }
    }

    pub fn open_dialog(&mut self) {
        if let Some(p) = dialogs::open_dialog(self.hwnd) {
            self.open_path(&p);
        }
    }

    /// 保存する。`as_new` か保存先が未定ならダイアログを出す。成功したら true。
    pub fn save(&mut self, as_new: bool) -> bool {
        let target = match (&self.doc().path, as_new) {
            (Some(p), false) => p.clone(),
            _ => {
                // 保存済みならその場所を初期表示にし、無題なら 1 行目からファイル名に使える名前を作る。
                // 拡張子と「ファイルの種類」の既定は、判別した言語に合わせる(言語なしは .txt)
                let lang = self.doc().lang();
                let u_ext = self
                    .doc()
                    .user_lang
                    .as_ref()
                    .and_then(|u| u.extension().map(str::to_string));
                let ext = u_ext
                    .as_deref()
                    .or_else(|| lang.map(|l| l.extension()))
                    .unwrap_or("txt");
                let name = self
                    .doc()
                    .path
                    .as_deref()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_else(|| {
                        dialogs::safe_file_name(&format!("{}.{ext}", self.doc().save_stem()))
                    });
                let kind = lang.map(|l| (l.name(), l.extension()));
                match dialogs::save_dialog(self.hwnd, &name, kind) {
                    Some(p) => p,
                    None => return false,
                }
            }
        };
        // 上書きする前に、旧い内容を履歴へ(失敗しても保存は止めない)
        let hist = self.data_dir.join("history");
        let limits = sobapad_core::history::Limits::from_settings(&self.settings);
        let keep_history = self.settings.history_enabled;
        let snap = move |p: &Path, bytes: &[u8]| {
            if !keep_history {
                return;
            }
            let ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            let _ = sobapad_core::history::snapshot(&hist, p, bytes, ms, &limits);
        };
        match self.doc_mut().save_as_with(&target, snap) {
            Ok(()) => {
                self.push_recent(&target);
                if crate::user_lang::is_user_lang_file(&self.data_dir, &target) {
                    self.reload_user_langs(true);
                } else {
                    self.flash("保存しました");
                }
                true
            }
            Err(e) => {
                dialogs::error(
                    self.hwnd,
                    &format!("保存できませんでした: {}\n{e}", target.display()),
                );
                false
            }
        }
    }

    /// ユーザー言語ルールフォルダと使い方ガイドを開く(初回はガイドとサンプル雛形を自動作成)
    pub fn open_user_lang_dir(&mut self) {
        match crate::user_lang::ensure_guide_and_samples(&self.data_dir) {
            Ok(guide) => {
                self.open_path(&guide);
                let dir = crate::user_lang::languages_dir(&self.data_dir);
                let wide: Vec<u16> = dir
                    .as_os_str()
                    .to_string_lossy()
                    .encode_utf16()
                    .chain(std::iter::once(0))
                    .collect();
                unsafe {
                    windows::Win32::UI::Shell::ShellExecuteW(
                        Some(self.hwnd),
                        windows::core::w!("open"),
                        windows::core::PCWSTR(wide.as_ptr()),
                        None,
                        None,
                        windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
                    );
                }
                self.flash("languages フォルダに .json を保存すると即座に反映されます");
            }
            Err(e) => {
                self.flash(&format!("言語ルールフォルダを開けませんでした: {e}"));
            }
        }
    }

    /// `<data_dir>/languages/*.json` を再読み込みして全タブへ反映する
    pub fn reload_user_langs(&mut self, notify: bool) {
        let (count, errors) = crate::user_lang::reload(&self.data_dir);
        for d in &mut self.docs {
            d.refresh_user_language();
        }
        if notify {
            if let Some(first) = errors.first() {
                self.flash(&format!("言語定義エラー: {first}"));
            } else {
                self.flash(&format!("ユーザー言語ルールを読み込みました ({count} 件)"));
            }
        }
        self.invalidate();
    }

    // ---- 表示位置 ----
    pub fn page_lines(&self) -> usize {
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut rc);
        }
        (((rc.bottom as f32 - self.ed_top() - self.g.bot_px - self.bottom_panel_h())
            / self.g.lh.max(1.0)) as usize)
            .max(1)
    }

    // ---- 入力 ----
    pub fn char_input(&mut self, c: u16) {
        if c == 13 && self.skip_next_cr {
            self.skip_next_cr = false;
            return;
        }
        self.skip_next_cr = false;
        // モーダルな画面が開いている間は、文字を本文へ入れない
        if self.hist.open
            || (self.sui.open && !matches!(self.find.focus, Focus::FontMain | Focus::FontJa))
            || self.scut.open
            || (self.md_active() && !self.split_active_focus())
            || self.csv_active()
        {
            return;
        }
        if (0xD800..0xDC00).contains(&c) {
            self.high = Some(c);
            return;
        }
        let s = if (0xDC00..0xE000).contains(&c) {
            self.high.take().map(|h| String::from_utf16_lossy(&[h, c]))
        } else if c == 13 {
            Some("\n".to_string())
        } else if c == 9 {
            if self.find.focus == Focus::Editor {
                // Tab キーは key_down 側で処理する(スペース挿入・複数行インデント対応)
                return;
            }
            Some("\t".to_string())
        } else if c >= 32 {
            char::from_u32(c as u32).map(|ch| ch.to_string())
        } else {
            None
        };
        if let Some(s) = s {
            self.insert_text(&s);
        }
    }

    pub fn key_down(&mut self, vk: u16) {
        // タブのドラッグ中: Esc で取り消し。ほかのキーは受け付けない
        if self.tab_drag.is_some() {
            if VIRTUAL_KEY(vk) == VK_ESCAPE {
                self.tab_drag_cancel();
            }
            return;
        }
        // ショートカットの設定画面はモーダル(押したキーをコマンドとして実行しない)
        if self.scut.open {
            self.shortcut_key(vk);
            return;
        }
        let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
        let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
        // 保存履歴の画面もモーダル(Esc で閉じる・↑↓で版を選ぶ)
        if self.hist.open {
            self.hist_key(vk);
            return;
        }
        // 差分パネル表示中: F7 / Shift+F7 で次/前の変更箇所へ移動(非モーダルなので他キーは通常通りエディタへ)
        if self.compare.open && VIRTUAL_KEY(vk) == VK_F7 {
            self.compare_jump_hunk(!shift);
            return;
        }
        // 設定画面はモーダル: Esc で閉じ、ほかのキーは受け付けない
        if self.sui.open {
            // 重ねて開いたフォントパネルの検索欄への入力
            if matches!(self.find.focus, Focus::FontMain | Focus::FontJa) && self.find_key(vk) {
                return;
            }
            // Esc: 配色・フォントのパネルが重なっていればそれだけを閉じ、なければ設定画面を閉じる
            if VIRTUAL_KEY(vk) == VK_ESCAPE {
                if self.tui.open || self.fnt.open {
                    self.close_theme_panel();
                    self.close_font_panel();
                } else {
                    self.close_settings();
                }
            }
            return;
        }
        if (self.tui.open || self.fnt.open) && VIRTUAL_KEY(vk) == VK_ESCAPE {
            self.close_theme_panel();
            self.close_font_panel();
            return;
        }
        // 検索バーの入力欄にフォーカスがあるときは、欄が処理しなかった一部の全体操作だけを通す
        if self.find.focus != Focus::Editor {
            if self.find_key(vk) {
                if VIRTUAL_KEY(vk) == VK_RETURN {
                    self.skip_next_cr = true;
                }
                return;
            }
            let allow = (ctrl
                && matches!(
                    VIRTUAL_KEY(vk),
                    VK_N | VK_O | VK_S | VK_W | VK_TAB | VK_F | VK_H
                ))
                || matches!(VIRTUAL_KEY(vk), VK_F3 | VK_F10);
            if !allow {
                return;
            }
        }
        if self.find.focus == Focus::Editor && self.assist_key(vk) {
            if VIRTUAL_KEY(vk) == VK_RETURN {
                self.skip_next_cr = true;
            }
            return;
        }
        if self.find.focus == Focus::Editor && !self.settings.shortcuts.is_empty() {
            let alt = unsafe { GetKeyState(VK_MENU.0 as i32) } < 0;
            if let Some(c) = crate::shortcut::chord(vk, ctrl, alt, shift) {
                match crate::shortcut::lookup(&self.settings.shortcuts, &c) {
                    Some(crate::shortcut::Hit::Run(cmd)) => {
                        self.exec(cmd);
                        return;
                    }
                    Some(crate::shortcut::Hit::Swallow) => return,
                    None => {}
                }
            }
        }
        match VIRTUAL_KEY(vk) {
            VK_B if ctrl && !shift => {
                self.toggle_sidebar();
                return;
            }
            VK_OEM_COMMA if ctrl && !shift => {
                self.open_settings();
                return;
            }
            VK_V if ctrl && shift => {
                self.toggle_md_view();
                return;
            }
            VK_M if ctrl && shift => {
                self.exec(crate::menu::Cmd::ToggleMarks);
                return;
            }
            VK_P if ctrl && shift => {
                self.open_palette();
                return;
            }
            VK_O if ctrl && shift => {
                self.outline_jump_open();
                return;
            }
            VK_F if ctrl && shift => {
                self.open_fif();
                return;
            }
            VK_F if ctrl => {
                self.open_find(false);
                return;
            }
            VK_H if ctrl => {
                self.open_find(true);
                return;
            }
            VK_F3 => {
                self.find_or_open(!shift);
                return;
            }
            VK_F2 if ctrl => {
                self.toggle_bookmark();
                return;
            }
            VK_F2 => {
                self.jump_bookmark(!shift);
                return;
            }
            VK_F6 => {
                self.split_toggle_focus();
                return;
            }
            VK_G if ctrl && !shift => {
                self.open_goto_line();
                return;
            }
            VK_P if ctrl && !shift => {
                self.open_quick_open();
                return;
            }
            VK_T if ctrl && shift => {
                self.reopen_closed_tab(None);
                return;
            }
            VK_OEM_PLUS | VK_ADD if ctrl => {
                self.zoom_by(1.0);
                return;
            }
            VK_OEM_MINUS | VK_SUBTRACT if ctrl => {
                self.zoom_by(-1.0);
                return;
            }
            VK_0 | VK_NUMPAD0 if ctrl && !shift => {
                self.zoom_reset();
                return;
            }
            VK_Q if ctrl && shift => {
                self.exec(crate::menu::Cmd::ToggleTop);
                return;
            }
            VK_R if ctrl && shift => {
                self.macro_toggle_record();
                return;
            }
            VK_E if ctrl && shift => {
                self.macro_play(1);
                return;
            }
            VK_ESCAPE if self.find.open => {
                self.close_find();
                return;
            }
            _ => {}
        }
        // 分割の副ペインにフォーカスがあるときは、副ペインで直接編集・移動する
        if self.find.focus == Focus::Editor && self.split_key(vk, ctrl, shift) {
            return;
        }
        // Markdown / CSV の閲覧ビュー: スクロール・コピーだけを受け付ける
        if self.find.focus == Focus::Editor
            && (self.md_key(vk, ctrl, shift) || self.csv_key(vk, ctrl))
        {
            return;
        }
        let page = self.page_lines();
        let alt = unsafe { GetKeyState(VK_MENU.0 as i32) } < 0;
        match VIRTUAL_KEY(vk) {
            VK_OEM_4 if ctrl && shift => {
                self.doc_mut().fold_caret();
                self.reveal();
                return;
            }
            VK_OEM_6 if ctrl && shift => {
                self.doc_mut().unfold_caret();
                self.reveal();
                return;
            }
            VK_OEM_4 if ctrl && alt => {
                self.doc_mut().fold_all();
                self.reveal();
                return;
            }
            VK_OEM_6 if ctrl && alt => {
                self.doc_mut().unfold_all();
                self.reveal();
                return;
            }
            VK_UP if alt && !ctrl => {
                if self.reject_if_readonly() {
                    return;
                }
                self.doc_mut().move_or_dup(true, shift);
                self.reveal();
                return;
            }
            VK_DOWN if alt && !ctrl => {
                if self.reject_if_readonly() {
                    return;
                }
                self.doc_mut().move_or_dup(false, shift);
                self.reveal();
                return;
            }
            VK_K if ctrl && shift => {
                if self.reject_if_readonly() {
                    return;
                }
                self.doc_mut().delete_lines();
                self.reveal();
                return;
            }
            VK_OEM_2 if ctrl && !shift && !alt => {
                if self.reject_if_readonly() {
                    return;
                }
                self.doc_mut().toggle_comment();
                self.reveal();
                return;
            }
            VK_OEM_6 if ctrl && !shift && !alt => {
                if self.reject_if_readonly() {
                    return;
                }
                self.doc_mut().indent(true);
                self.reveal();
                return;
            }
            VK_OEM_4 if ctrl && !shift && !alt => {
                if self.reject_if_readonly() {
                    return;
                }
                self.doc_mut().indent(false);
                self.reveal();
                return;
            }
            VK_D if ctrl && !shift && !alt => {
                self.doc_mut().select_next_occurrence();
                self.reveal();
                return;
            }
            VK_L if ctrl && shift => {
                self.doc_mut().select_all_occurrences();
                self.reveal();
                return;
            }
            VK_UP if ctrl && alt => {
                self.doc_mut().add_cursors_vertical(true);
                self.reveal();
                return;
            }
            VK_DOWN if ctrl && alt => {
                self.doc_mut().add_cursors_vertical(false);
                self.reveal();
                return;
            }
            VK_ESCAPE if self.doc().has_multi() => {
                self.doc_mut().collapse_to_primary();
                self.reveal();
                return;
            }
            _ => {}
        }
        // 複数選択中の移動は、すべての選択を同じだけ動かす(縦方向は論理行単位)
        if self.doc().has_multi() && self.multi_move(vk, shift) {
            self.reveal();
            return;
        }
        if matches!(VIRTUAL_KEY(vk), VK_UP | VK_DOWN | VK_PRIOR | VK_NEXT) {
            if matches!(VIRTUAL_KEY(vk), VK_UP | VK_DOWN) {
                self.keymacro.record(crate::keymacro::MacroStep::Move {
                    key: if VIRTUAL_KEY(vk) == VK_UP {
                        crate::keymacro::MoveKey::Up
                    } else {
                        crate::keymacro::MoveKey::Down
                    },
                    shift,
                    ctrl,
                });
            }
            let n = match VIRTUAL_KEY(vk) {
                VK_UP => -1,
                VK_DOWN => 1,
                VK_PRIOR => -(page as isize),
                _ => page as isize,
            };
            self.move_visual(n, shift);
            self.reveal();
            return;
        }
        let d = self.doc_mut();
        let (line, _) = d.pos_to_lc(d.caret);
        match VIRTUAL_KEY(vk) {
            VK_LEFT => {
                self.keymacro.record(crate::keymacro::MacroStep::Move {
                    key: crate::keymacro::MoveKey::Left,
                    shift,
                    ctrl,
                });
                let p = self.doc().caret.saturating_sub(1);
                self.doc_mut().move_to(p, shift);
            }
            VK_RIGHT => {
                self.keymacro.record(crate::keymacro::MacroStep::Move {
                    key: crate::keymacro::MoveKey::Right,
                    shift,
                    ctrl,
                });
                let p = self.doc().caret + 1;
                self.doc_mut().move_to(p, shift);
            }
            VK_HOME => {
                self.keymacro.record(crate::keymacro::MacroStep::Move {
                    key: crate::keymacro::MoveKey::Home,
                    shift,
                    ctrl,
                });
                let p = if ctrl {
                    0
                } else {
                    self.doc().lc_to_pos(line, 0)
                };
                self.doc_mut().move_to(p, shift);
            }
            VK_END => {
                self.keymacro.record(crate::keymacro::MacroStep::Move {
                    key: crate::keymacro::MoveKey::End,
                    shift,
                    ctrl,
                });
                let p = if ctrl {
                    self.doc().len_chars()
                } else {
                    self.doc().lc_to_pos(line, usize::MAX / 2)
                };
                self.doc_mut().move_to(p, shift);
            }
            VK_F10 => {
                self.open_main_menu();
                return;
            }
            VK_BACK => {
                if self.reject_if_readonly() {
                    return;
                }
                self.keymacro
                    .record(crate::keymacro::MacroStep::Backspace(false));
                self.doc_mut().backspace(false);
            }
            VK_DELETE => {
                if self.reject_if_readonly() {
                    return;
                }
                self.keymacro
                    .record(crate::keymacro::MacroStep::Backspace(true));
                self.doc_mut().backspace(true);
            }
            VK_TAB if ctrl => {
                self.next_tab(if shift { -1 } else { 1 });
                return;
            }
            VK_TAB => {
                if self.reject_if_readonly() {
                    return;
                }
                if shift {
                    self.doc_mut().indent(false);
                } else {
                    let (a, b) = self.doc().sel();
                    let multiline = b > a && self.doc().pos_to_lc(a).0 != self.doc().pos_to_lc(b).0;
                    if multiline {
                        self.doc_mut().indent(true);
                    } else if self.doc().insert_spaces {
                        let w = self.doc().tab_size.clamp(1, 16) as usize;
                        let col = self.doc().pos_to_lc(a).1;
                        let spaces = w - (col % w);
                        let s = " ".repeat(spaces);
                        self.insert_text(&s);
                        return;
                    } else {
                        self.insert_text("\t");
                        return;
                    }
                }
            }
            VK_N if ctrl => {
                self.new_tab();
                return;
            }
            VK_O if ctrl => {
                self.open_dialog();
                return;
            }
            VK_S if ctrl => {
                self.save(shift);
                return;
            }
            VK_W if ctrl => {
                self.close_tab(self.active);
                return;
            }
            VK_Y if ctrl && shift => self.toggle_theme_panel(),
            VK_Z if ctrl => {
                if self.reject_if_readonly() {
                    return;
                }
                self.doc_mut().do_undo();
            }
            VK_Y if ctrl => {
                if self.reject_if_readonly() {
                    return;
                }
                self.doc_mut().do_redo();
            }
            VK_A if ctrl => d.select_all(),
            VK_C if ctrl => {
                self.copy();
                return;
            }
            VK_X if ctrl => {
                if self.reject_if_readonly() {
                    return;
                }
                self.cut();
            }
            VK_V if ctrl => {
                if self.reject_if_readonly() {
                    return;
                }
                self.paste();
            }
            _ => return,
        }
        self.reveal();
    }

    /// 折りたたみの印(行番号の右)や「…」のクリック。処理したら true
    pub fn fold_click(&mut self, x: f32, y: f32) -> bool {
        let Some(line) = self
            .fold_hits
            .iter()
            .find(|h| x >= h.0 && x < h.2 && y >= h.1 && y < h.3)
            .map(|h| h.4)
        else {
            return false;
        };
        self.doc_mut().toggle_fold(line);
        self.reveal();
        true
    }

    fn multi_move(&mut self, vk: u16, shift: bool) -> bool {
        let d = self.doc_mut();
        match VIRTUAL_KEY(vk) {
            VK_LEFT => d.move_all(|_, p| p.saturating_sub(1), shift),
            VK_RIGHT => d.move_all(|d, p| (p + 1).min(d.len_chars()), shift),
            VK_HOME => d.move_all(|d, p| d.lc_to_pos(d.pos_to_lc(p).0, 0), shift),
            VK_END => d.move_all(|d, p| d.lc_to_pos(d.pos_to_lc(p).0, usize::MAX / 2), shift),
            VK_UP => d.move_all(
                |d, p| {
                    let (l, c) = d.pos_to_lc(p);
                    d.lc_to_pos(l.saturating_sub(1), c)
                },
                shift,
            ),
            VK_DOWN => d.move_all(
                |d, p| {
                    let (l, c) = d.pos_to_lc(p);
                    d.lc_to_pos((l + 1).min(d.line_count() - 1), c)
                },
                shift,
            ),
            _ => return false,
        }
        true
    }

    /// 矩形選択の開始(Alt+ドラッグ)
    pub fn rect_begin(&mut self, x: i32, y: i32) {
        let (line, _) = self.doc().pos_to_lc(self.hit(x, y));
        self.rect = Some((line, (x as f32 - self.gutter().1).max(0.0)));
        self.rect_update(x, y);
    }

    /// 矩形選択の更新: 起点の行からマウスのある行までの、各行の同じ x 範囲を選択する
    pub fn rect_update(&mut self, x: i32, y: i32) {
        let Some((l1, x1)) = self.rect else { return };
        let (l2, _) = self.doc().pos_to_lc(self.hit(x, y));
        let x2 = (x as f32 - self.gutter().1).max(0.0);
        let (lo, hi) = (l1.min(l2), l1.max(l2));
        let mut rows: Vec<(usize, usize, usize)> = (lo..=hi)
            .map(|line| (line, self.col_at_x(line, x1), self.col_at_x(line, x2)))
            .collect();
        if l2 < l1 {
            rows.reverse(); // 主選択はマウスのある行(最後に並べた行)
        }
        self.doc_mut().set_rect(&rows);
    }

    /// 切り取り。選択がなければ現在の行を行ごと(現行版と同じ)
    pub fn cut(&mut self) {
        let whole_line = self.doc().selected_text().is_empty();
        self.copy();
        if whole_line {
            self.doc_mut().delete_lines();
        } else {
            self.doc_mut().backspace(false);
        }
    }

    pub fn copy(&self) {
        let mut t = self.doc().selected_text();
        if t.is_empty() {
            // 選択がなければ現在の行を、行ごとコピーする(現行版と同じ)
            let d = self.doc();
            let l = d.pos_to_lc(d.caret).0;
            t = format!(
                "{}\n",
                d.rope
                    .line(l)
                    .chars()
                    .take(d.line_len(l))
                    .collect::<String>()
            );
        }
        self.set_clipboard(&t);
    }

    pub fn set_clipboard(&self, t: &str) {
        if t.is_empty() {
            return;
        }
        let mut u: Vec<u16> = t.encode_utf16().collect();
        u.push(0);
        unsafe {
            if OpenClipboard(Some(self.hwnd)).is_err() {
                return;
            }
            let _ = EmptyClipboard();
            if let Ok(h) = GlobalAlloc(GMEM_MOVEABLE, u.len() * 2) {
                let p = GlobalLock(h) as *mut u16;
                if p.is_null() {
                    let _ = windows::Win32::Foundation::GlobalFree(Some(h));
                } else {
                    std::ptr::copy_nonoverlapping(u.as_ptr(), p, u.len());
                    let _ = GlobalUnlock(h);
                    // 渡せなかったときは自分で解放する(成功すれば所有権はクリップボードへ移る)
                    if SetClipboardData(CF_UNICODETEXT, Some(HANDLE(h.0))).is_err() {
                        let _ = windows::Win32::Foundation::GlobalFree(Some(h));
                    }
                }
            }
            let _ = CloseClipboard();
        }
    }

    pub fn paste(&mut self) {
        // 本文の改行は常に \n(保存時に元の改行コードへ戻す)
        let text = self
            .get_clipboard()
            .replace("\r\n", "\n")
            .replace('\r', "\n");
        if !text.is_empty() {
            // 複数選択で、行数が選択数と一致するときは 1 行ずつ配る
            if self.find.focus == Focus::Editor && self.doc().has_multi() {
                let lines: Vec<String> = text.split('\n').map(str::to_string).collect();
                if lines.len() == self.doc().sel_list().len() {
                    self.doc_mut().insert_each(&lines);
                    self.reveal();
                    return;
                }
            }
            self.insert_text(&text);
        }
    }

    pub fn get_clipboard(&self) -> String {
        unsafe {
            if OpenClipboard(Some(self.hwnd)).is_err() {
                return String::new();
            }
            let mut out = String::new();
            if let Ok(h) = GetClipboardData(CF_UNICODETEXT) {
                let g = HGLOBAL(h.0);
                let p = GlobalLock(g) as *const u16;
                if !p.is_null() {
                    // 確保された大きさを超えて読まない(NUL 終端のないデータ・巨大データへの備え)
                    let max = (GlobalSize(g) / 2).min(64 * 1024 * 1024);
                    let mut n = 0;
                    while n < max && *p.add(n) != 0 {
                        n += 1;
                    }
                    out = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
                    let _ = GlobalUnlock(g);
                }
            }
            let _ = CloseClipboard();
            out
        }
    }
}

/// 実行ファイルと同じフォルダに `portable` ファイル/フォルダ、または `data` フォルダがあれば
/// ポータブルモード用のデータ置き場を返す。
pub fn resolve_portable_dir(exe_dir: &Path) -> Option<PathBuf> {
    let portable = exe_dir.join("portable");
    if portable.is_dir() {
        return Some(portable);
    }
    if portable.is_file() {
        return Some(exe_dir.join("data"));
    }
    let data = exe_dir.join("data");
    if data.is_dir() {
        return Some(data);
    }
    None
}

/// 設定・セッションの置き場(環境変数 SOBAPAD_DATA_DIR > ポータブルモード > %APPDATA%\SobaPad)
pub fn data_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("SOBAPAD_DATA_DIR") {
        return PathBuf::from(p);
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
        && let Some(portable) = resolve_portable_dir(dir)
    {
        return portable;
    }
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_default();
    base.join("SobaPad")
}

/// 新規文書(エンコーディング・BOM・改行コードは設定の既定に従う)
fn new_doc(settings: &Settings) -> Doc {
    let mut d = Doc::new();
    d.meta = sobapad_core::file::FileMeta {
        encoding: settings.new_encoding.clone(),
        bom: settings.new_bom,
        line_ending: settings.new_line_ending,
        mixed_line_endings: false,
    };
    d.tab_size = settings.tab_size.clamp(1, 16);
    d.insert_spaces = settings.insert_spaces;
    d
}

/// `canonicalize` が付ける `\?\` 接頭辞を外す(表示・履歴・サイドバー用)。UNC は `\server\share` に戻す。
pub fn clean_path(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        p.to_path_buf()
    }
}

/// Windows の「アプリの既定のモード」がダークか
pub fn system_dark() -> bool {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    let (mut v, mut n) = (1u32, 4u32);
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            windows::core::w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            windows::core::w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut u32 as *mut _),
            Some(&mut n),
        )
    };
    r.is_ok() && v == 0
}

#[cfg(test)]
mod path_tests {
    use super::*;

    #[test]
    fn portable_dir_is_detected_from_marker_file_or_folder() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(resolve_portable_dir(tmp.path()), None);

        std::fs::write(tmp.path().join("portable"), b"").unwrap();
        assert_eq!(
            resolve_portable_dir(tmp.path()),
            Some(tmp.path().join("data"))
        );

        let tmp2 = tempfile::tempdir().unwrap();
        std::fs::create_dir(tmp2.path().join("portable")).unwrap();
        assert_eq!(
            resolve_portable_dir(tmp2.path()),
            Some(tmp2.path().join("portable"))
        );

        let tmp3 = tempfile::tempdir().unwrap();
        std::fs::create_dir(tmp3.path().join("data")).unwrap();
        assert_eq!(
            resolve_portable_dir(tmp3.path()),
            Some(tmp3.path().join("data"))
        );
    }

    #[test]
    fn verbatim_prefixes_are_removed() {
        assert_eq!(
            clean_path(Path::new(r"\\?\C:\a\b.txt")),
            Path::new(r"C:\a\b.txt")
        );
        assert_eq!(
            clean_path(Path::new(r"\\?\UNC\srv\share\f")),
            Path::new(r"\\srv\share\f")
        );
        assert_eq!(clean_path(Path::new(r"C:\x")), Path::new(r"C:\x"));
    }
}
