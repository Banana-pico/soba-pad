//! コマンドパレット(Ctrl+Shift+P)。全コマンドをあいまい検索して実行する。寸法・配色は現行 CSS(.pal-*)に合わせる。

use sobapad_core::file::LineEnding;
use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::UI::Input::Ime::*;

use crate::app::App;
use crate::field::Field;
use crate::find::Focus;
use crate::gfx::{Pal, rgb};
use crate::menu::{Cmd, ENCODINGS};
use crate::syntax::Lang;
use crate::textconv;

pub struct Item {
    pub kind: &'static str,
    pub title: String,
    /// ショートカットなどの補足(右寄せ)
    pub detail: String,
    pub cmd: Cmd,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum PalMode {
    #[default]
    Commands,
    QuickOpen,
    GotoLine,
    ExtFilter,
}

#[derive(Default)]
pub struct Palette {
    pub open: bool,
    pub mode: PalMode,
    pub field: Field,
    items: Vec<Item>,
    /// 絞り込み後の items の添字(良い順)
    pub shown: Vec<usize>,
    pub sel: usize,
    scroll: usize,
    last_ext_cmd: String,
}

/// 全コマンドの一覧
fn all_items() -> Vec<Item> {
    let mut v: Vec<Item> = Vec::new();
    let mut add = |kind: &'static str, title: &str, detail: &str, cmd: Cmd| {
        v.push(Item {
            kind,
            title: title.to_string(),
            detail: detail.to_string(),
            cmd,
        })
    };
    add("ファイル", "新規", "Ctrl+N", Cmd::New);
    add("ファイル", "開く…", "Ctrl+O", Cmd::Open);
    add("ファイル", "保存", "Ctrl+S", Cmd::Save);
    add("ファイル", "名前を付けて保存…", "Ctrl+Shift+S", Cmd::SaveAs);
    add("ファイル", "印刷…", "", Cmd::Print);
    add("ファイル", "保存履歴…", "", Cmd::History);
    add("ファイル", "タブを閉じる", "Ctrl+W", Cmd::CloseTab);
    add(
        "ファイル",
        "閉じたタブを開く",
        "Ctrl+Shift+T",
        Cmd::ReopenClosed,
    );
    add(
        "ファイル",
        "クイックオープン (タブ・履歴)",
        "Ctrl+P",
        Cmd::QuickOpen,
    );
    add("ファイル", "終了", "", Cmd::Quit);
    for (title, detail, cmd) in [
        ("元に戻す", "Ctrl+Z", Cmd::Undo),
        ("やり直し", "Ctrl+Y", Cmd::Redo),
        ("切り取り", "Ctrl+X", Cmd::Cut),
        ("コピー", "Ctrl+C", Cmd::Copy),
        ("貼り付け", "Ctrl+V", Cmd::Paste),
        ("すべて選択", "Ctrl+A", Cmd::SelectAll),
        ("行を複製(下へ)", "Shift+Alt+\u{2193}", Cmd::DupDown),
        ("行を複製(上へ)", "Shift+Alt+\u{2191}", Cmd::DupUp),
        ("行を削除", "Ctrl+Shift+K", Cmd::DelLine),
        ("行を上へ移動", "Alt+\u{2191}", Cmd::MoveUp),
        ("行を下へ移動", "Alt+\u{2193}", Cmd::MoveDown),
        ("行を結合", "", Cmd::Join),
        ("行を昇順に並べ替え(自然順)", "", Cmd::SortAsc),
        ("行を降順に並べ替え(自然順)", "", Cmd::SortDesc),
        ("行の順序を逆にする", "", Cmd::Reverse),
        ("重複行を削除", "", Cmd::Unique),
        ("空行を削除", "", Cmd::RemoveBlank),
        ("行末の空白を削除", "", Cmd::TrimTrailing),
        ("大文字にする", "", Cmd::Upper),
        ("小文字にする", "", Cmd::Lower),
        ("コメントの切り替え", "Ctrl+/", Cmd::Comment),
        ("インデントを増やす", "Ctrl+]", Cmd::IndentMore),
        ("インデントを減らす", "Ctrl+[", Cmd::IndentLess),
        ("インデントをスペースに変換", "", Cmd::ConvertIndentSpaces),
        ("インデントをタブに変換", "", Cmd::ConvertIndentTabs),
        (
            "スペース/タブのインデントを切り替え",
            "",
            Cmd::ToggleInsertSpaces,
        ),
        ("タブ幅を 2 にする", "", Cmd::SetTabSize(2)),
        ("タブ幅を 4 にする", "", Cmd::SetTabSize(4)),
        ("タブ幅を 8 にする", "", Cmd::SetTabSize(8)),
        ("次の同じ語も選択に追加", "Ctrl+D", Cmd::SelectNext),
        ("同じ語をすべて選択", "Ctrl+Shift+L", Cmd::SelectMatches),
        ("上にカーソルを追加", "Ctrl+Alt+\u{2191}", Cmd::CursorAbove),
        ("下にカーソルを追加", "Ctrl+Alt+\u{2193}", Cmd::CursorBelow),
        ("現在の行を折りたたむ", "Ctrl+Shift+[", Cmd::Fold),
        ("現在の行の折りたたみを解除", "Ctrl+Shift+]", Cmd::Unfold),
        ("すべて折りたたむ", "Ctrl+Alt+[", Cmd::FoldAll),
        ("すべての折りたたみを解除", "Ctrl+Alt+]", Cmd::UnfoldAll),
        ("外部コマンドでフィルター…", "", Cmd::ExtFilter),
    ] {
        add("編集", title, detail, cmd);
    }
    for (i, (title, _)) in textconv::CONVERSIONS.iter().enumerate() {
        add("変換", title, "選択範囲 / なければ全体", Cmd::Conv(i as u8));
    }
    add("整形", "JSON を整形 (Pretty Print)", "", Cmd::FormatJson);
    add("整形", "JSON を圧縮 (Minify)", "", Cmd::MinifyJson);
    add("整形", "XML を整形 (Pretty Print)", "", Cmd::FormatXml);
    add("整形", "XML を圧縮 (Minify)", "", Cmd::MinifyXml);
    add(
        "マクロ",
        "キーマクロの記録を開始 / 終了",
        "Ctrl+Shift+R",
        Cmd::MacroToggleRecord,
    );
    add(
        "マクロ",
        "キーマクロを再生 (1 回)",
        "Ctrl+Shift+E",
        Cmd::MacroPlay,
    );
    add(
        "マクロ",
        "キーマクロを末尾行まで繰り返し再生",
        "",
        Cmd::MacroPlayToEnd,
    );
    add("検索", "検索・置換…", "Ctrl+F", Cmd::FindOpen);
    add("検索", "置換…", "Ctrl+H", Cmd::FindReplace);
    add("検索", "次を検索", "F3", Cmd::FindNext);
    add("検索", "前を検索", "Shift+F3", Cmd::FindPrev);
    add(
        "検索",
        "フォルダ内を検索…",
        "Ctrl+Shift+F",
        Cmd::FindInFiles,
    );
    add("検索", "開いている全タブを検索・置換…", "", Cmd::FindInTabs);
    add(
        "検索",
        "現在のタブ内をすべて検索 (結果一覧)…",
        "",
        Cmd::FindInCurrent,
    );
    add("移動", "指定行へ移動…", "Ctrl+G", Cmd::GotoLine);
    add(
        "移動",
        "カーソル下の URL・ファイルを開く",
        "Alt+Enter",
        Cmd::OpenLinkAtCaret,
    );
    add(
        "ブックマーク",
        "現在行のブックマークを切り替え",
        "Ctrl+F2",
        Cmd::BookmarkToggle,
    );
    add(
        "ブックマーク",
        "次のブックマークへ移動",
        "F2",
        Cmd::BookmarkNext,
    );
    add(
        "ブックマーク",
        "前のブックマークへ移動",
        "Shift+F2",
        Cmd::BookmarkPrev,
    );
    add(
        "ブックマーク",
        "ブックマークをすべて解除",
        "",
        Cmd::BookmarkClear,
    );
    add(
        "ブックマーク",
        "検索に一致する行をすべてブックマーク",
        "",
        Cmd::BookmarkMatches,
    );
    add(
        "ブックマーク",
        "ブックマーク行を新しいタブへ抽出",
        "",
        Cmd::BookmarkExtract,
    );
    add(
        "ブックマーク",
        "ブックマーク行を削除",
        "",
        Cmd::BookmarkDelete,
    );
    add(
        "ブックマーク",
        "ブックマーク以外の行を削除",
        "",
        Cmd::BookmarkDeleteUnmarked,
    );
    add("表示", "拡大 (フォントサイズ +1)", "Ctrl++", Cmd::ZoomIn);
    add("表示", "縮小 (フォントサイズ -1)", "Ctrl+-", Cmd::ZoomOut);
    add("表示", "ズームをリセット", "Ctrl+0", Cmd::ZoomReset);
    add("表示", "折り返さない", "", Cmd::SetWrap("off"));
    add("表示", "ウィンドウ幅で折り返す", "", Cmd::SetWrap("window"));
    add("表示", "指定桁で折り返す", "", Cmd::SetWrap("column"));
    add("表示", "折り返しの切り替え", "Alt+Z", Cmd::ToggleWrap);
    add("表示", "配色テーマ", "Ctrl+Shift+Y", Cmd::ToggleTheme);
    add("表示", "フォント", "", Cmd::FontPanel);
    add(
        "表示",
        "Markdown の編集ビューと閲覧ビューを切り替え",
        "Ctrl+Shift+V",
        Cmd::MdView,
    );
    add("表示", "CSV / TSV 表ビューの切り替え", "", Cmd::CsvView);
    add(
        "表示",
        "末尾追従 (tail) モードの切り替え",
        "",
        Cmd::ToggleTail,
    );
    add("表示", "画面を左右に分割", "", Cmd::SplitRight);
    add("表示", "画面を上下に分割", "", Cmd::SplitBottom);
    add("表示", "画面の分割を解除", "", Cmd::SplitClose);
    add(
        "表示",
        "分割ペインのフォーカスを切り替え",
        "F6",
        Cmd::SplitFocusToggle,
    );
    add(
        "表示",
        "分割ペインの同期スクロールを切り替え",
        "",
        Cmd::SplitSyncScroll,
    );
    add(
        "ファイル",
        "別のファイルと差分比較 (Diff)…",
        "",
        Cmd::CompareFile,
    );
    add("ヘルプ", "SobaPad について", "", Cmd::About);
    add("設定", "保存履歴をすべて削除", "", Cmd::ClearHistory);
    add("設定", "キーボードショートカットの設定", "", Cmd::Shortcuts);
    add(
        "設定",
        "エクスプローラーの右クリックに「SobaPad で開く」を登録",
        "",
        Cmd::ExplorerRegister,
    );
    add(
        "設定",
        "エクスプローラーの右クリックの登録を解除",
        "",
        Cmd::ExplorerUnregister,
    );
    add(
        "設定",
        "既定のアプリに登録して、設定を開く",
        "",
        Cmd::AssocRegister,
    );
    add("設定", "既定のアプリの登録を解除", "", Cmd::AssocUnregister);
    add("表示", "常に手前に表示", "Ctrl+Shift+Q", Cmd::ToggleTop);
    add(
        "表示",
        "アウトラインパネルの表示切り替え",
        "",
        Cmd::ToggleOutline,
    );
    add(
        "表示",
        "見出し・関数へ移動",
        "Ctrl+Shift+O",
        Cmd::OutlineJump,
    );
    add(
        "表示",
        "サイドバー(開いているファイルとフォルダ)の表示切り替え",
        "Ctrl+B",
        Cmd::ToggleSidebar,
    );
    add(
        "表示",
        "空白・タブ・改行の表示の切り替え",
        "Ctrl+Shift+M",
        Cmd::ToggleMarks,
    );
    add("表示", "ミニマップの表示切り替え", "", Cmd::ToggleMinimap);
    add("表示", "設定…", "Ctrl+,", Cmd::OpenSettings);
    for enc in ENCODINGS {
        add(
            "文字コード",
            &format!("{enc} で開き直す"),
            "",
            Cmd::ReopenAs(enc),
        );
        add(
            "文字コード",
            &format!("保存時のエンコーディングを {enc} にする"),
            "",
            Cmd::SaveEncoding(enc),
        );
    }
    add("文字コード", "BOM の付け外し", "", Cmd::ToggleBom);
    for (e, name) in [
        (LineEnding::Crlf, "CRLF"),
        (LineEnding::Lf, "LF"),
        (LineEnding::Cr, "CR"),
    ] {
        add(
            "文字コード",
            &format!("改行コードを {name} にする"),
            "",
            Cmd::SetEol(e),
        );
    }
    add("言語", "言語: テキスト", "", Cmd::SetLang(u8::MAX));
    for (i, l) in Lang::MENU.iter().enumerate() {
        add(
            "言語",
            &format!("言語: {}", l.name()),
            "",
            Cmd::SetLang(i as u8),
        );
    }
    for (i, u) in crate::user_lang::list().iter().enumerate() {
        if i >= u8::MAX as usize {
            break;
        }
        add(
            "言語",
            &format!("言語: {} (ユーザー定義)", u.name),
            "",
            Cmd::SetUserLang(i as u8),
        );
    }
    add(
        "言語",
        "言語ルールを追加 / 編集 (フォルダと使い方を開く)",
        "",
        Cmd::OpenUserLangDir,
    );
    add(
        "言語",
        "ユーザー言語ルールを再読み込み",
        "",
        Cmd::ReloadUserLangs,
    );
    v
}

/// あいまい検索の点数(現行 palette.ts と同じ考え方)。一致しなければ None。
pub fn score(query: &str, text: &str) -> Option<f32> {
    let q: Vec<char> = query
        .to_lowercase()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    if q.is_empty() {
        return Some(0.0);
    }
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let (mut qi, mut prev, mut s) = (0usize, None::<usize>, 0.0f32);
    for (i, c) in t.iter().enumerate() {
        if qi < q.len() && *c == q[qi] {
            s += 1.0;
            if prev == Some(i.wrapping_sub(1)) {
                s += 3.0; // 連続
            }
            if i == 0 || t[i - 1].is_whitespace() || "/\\._-".contains(t[i - 1]) {
                s += 2.0; // 単語頭
            }
            prev = Some(i);
            qi += 1;
        }
    }
    if qi < q.len() {
        return None;
    }
    let joined: String = q.iter().collect();
    let flat: String = t.iter().filter(|c| !c.is_whitespace()).collect();
    match flat.find(&joined) {
        Some(0) => s += 6.0,
        Some(_) => s += 3.0, // そのまま含む
        None => {}
    }
    Some(s - t.len().min(80) as f32 * 0.01) // 短い候補をわずかに優先
}

struct Box4 {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

impl App {
    pub fn open_palette(&mut self) {
        self.palette.open = true;
        self.palette.mode = PalMode::Commands;
        self.palette.items = all_items();
        // ショートカットを変えたコマンドは、今のキーを表示する
        for it in &mut self.palette.items {
            if let Some(k) = crate::shortcut::key_for(&self.settings.shortcuts, it.cmd) {
                it.detail = k;
            }
        }
        self.palette.field = Field::default();
        self.palette.sel = 0;
        self.palette.scroll = 0;
        self.find.focus = Focus::Palette;
        self.refilter_palette();
        self.invalidate();
    }

    /// クイックオープン(Ctrl+P): 開いているタブ・閉じたタブ・最近使ったファイルをあいまい検索
    pub fn open_quick_open(&mut self) {
        self.palette.open = true;
        self.palette.mode = PalMode::QuickOpen;
        let mut items = Vec::new();
        for (i, d) in self.docs.iter().enumerate() {
            let detail = d
                .path
                .as_deref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "未保存".into());
            items.push(Item {
                kind: "タブ",
                title: d.title(),
                detail,
                cmd: Cmd::TabGo(i as u16),
            });
        }
        for (i, t) in self.closed.recent_iter().enumerate() {
            let detail = t
                .path
                .as_deref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "未保存".into());
            items.push(Item {
                kind: "閉じた",
                title: t.title.clone(),
                detail,
                cmd: Cmd::ReopenClosedAt(i as u8),
            });
        }
        for (i, p) in self.recent.iter().enumerate() {
            let name = std::path::Path::new(p)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| p.clone());
            items.push(Item {
                kind: "履歴",
                title: name,
                detail: p.clone(),
                cmd: Cmd::OpenRecent(i as u8),
            });
        }
        self.palette.items = items;
        self.palette.field = Field::default();
        self.palette.sel = 0;
        self.palette.scroll = 0;
        self.find.focus = Focus::Palette;
        self.refilter_palette();
        self.invalidate();
    }

    /// 指定行へ移動(Ctrl+G)
    pub fn open_goto_line(&mut self) {
        self.palette.open = true;
        self.palette.mode = PalMode::GotoLine;
        self.palette.items.clear();
        self.palette.field = Field::default();
        self.palette.sel = 0;
        self.palette.scroll = 0;
        self.find.focus = Focus::Palette;
        self.refilter_palette();
        self.invalidate();
    }

    /// 外部コマンドフィルターの入力欄を開く
    pub fn open_ext_filter(&mut self) {
        if self.reject_if_readonly() {
            return;
        }
        self.palette.open = true;
        self.palette.mode = PalMode::ExtFilter;
        self.palette.items.clear();
        let mut f = Field::default();
        if !self.palette.last_ext_cmd.is_empty() {
            f.text = self.palette.last_ext_cmd.clone();
            let len = f.text.chars().count();
            f.anchor = 0;
            f.caret = len;
        }
        self.palette.field = f;
        self.palette.sel = 0;
        self.palette.scroll = 0;
        self.find.focus = Focus::Palette;
        self.refilter_palette();
        self.invalidate();
    }

    pub fn close_palette(&mut self) {
        self.palette.open = false;
        if self.find.focus == Focus::Palette {
            self.find.focus = Focus::Editor;
        }
        self.invalidate();
    }

    pub fn refilter_palette(&mut self) {
        let q = self.palette.field.text.clone();
        if self.palette.mode == PalMode::GotoLine {
            let total = self.doc().line_count();
            self.palette.items.clear();
            self.palette.shown.clear();
            if let Some((line, col)) = crate::closed::parse_goto(&q, total) {
                self.palette.items.push(Item {
                    kind: "移動",
                    title: format!("行 {}, 桁 {} へ移動", line + 1, col + 1),
                    detail: format!("全 {total} 行"),
                    cmd: Cmd::Noop,
                });
                self.palette.shown.push(0);
            } else {
                self.palette.items.push(Item {
                    kind: "移動",
                    title: format!("1〜{total} の行番号を入力 (例: 42 または 42:10)"),
                    detail: String::new(),
                    cmd: Cmd::Noop,
                });
                self.palette.shown.push(0);
            }
            self.palette.sel = 0;
            self.palette.scroll = 0;
            return;
        }
        if self.palette.mode == PalMode::ExtFilter {
            let (a, b) = self.doc().sel();
            let scope = if b > a {
                format!("選択範囲 ({} 文字)", b - a)
            } else {
                format!("文書全体 ({} 文字)", self.doc().len_chars())
            };
            self.palette.items.clear();
            self.palette.shown.clear();
            let trimmed = q.trim();
            if trimmed.is_empty() {
                self.palette.items.push(Item {
                    kind: "外部",
                    title: "Enter で cmd /C として実行し標準出力で置換します".into(),
                    detail: scope,
                    cmd: Cmd::Noop,
                });
            } else {
                self.palette.items.push(Item {
                    kind: "実行",
                    title: format!("cmd /C {trimmed}"),
                    detail: scope,
                    cmd: Cmd::Noop,
                });
            }
            self.palette.shown.push(0);
            self.palette.sel = 0;
            self.palette.scroll = 0;
            return;
        }
        let mut scored: Vec<(usize, f32)> = self
            .palette
            .items
            .iter()
            .enumerate()
            .filter_map(|(i, it)| {
                let hay = if self.palette.mode == PalMode::QuickOpen {
                    format!("{} {} {}", it.title, it.detail, it.kind)
                } else {
                    format!("{} {}", it.title, it.kind)
                };
                score(&q, &hay).map(|s| (i, s))
            })
            .collect();
        scored.sort_by(|a, b| b.1.total_cmp(&a.1));
        self.palette.shown = scored.into_iter().take(60).map(|(i, _)| i).collect();
        self.palette.sel = 0;
        self.palette.scroll = 0;
    }

    pub fn palette_run(&mut self) {
        if self.palette.mode == PalMode::GotoLine {
            let total = self.doc().line_count();
            let parsed = crate::closed::parse_goto(&self.palette.field.text, total);
            self.close_palette();
            if let Some((line, col)) = parsed {
                self.goto_line_col(line, col);
            }
            return;
        }
        if self.palette.mode == PalMode::ExtFilter {
            let cmd = self.palette.field.text.trim().to_string();
            self.close_palette();
            if !cmd.is_empty() {
                self.palette.last_ext_cmd = cmd.clone();
                self.run_ext_filter(&cmd);
            }
            return;
        }
        let cmd = self
            .palette
            .shown
            .get(self.palette.sel)
            .map(|&i| self.palette.items[i].cmd);
        self.close_palette();
        if let Some(c) = cmd {
            self.exec(c);
        }
    }

    /// パレット表示中のキー(上下・Enter・Esc)。処理したら true。
    pub fn palette_key(&mut self, vk: u16) -> bool {
        use windows::Win32::UI::Input::KeyboardAndMouse::*;
        let n = self.palette.shown.len();
        let rows = self.pal_rows();
        match VIRTUAL_KEY(vk) {
            VK_ESCAPE => self.close_palette(),
            VK_RETURN => self.palette_run(),
            VK_DOWN => self.palette.sel = (self.palette.sel + 1).min(n.saturating_sub(1)),
            VK_UP => self.palette.sel = self.palette.sel.saturating_sub(1),
            VK_NEXT => self.palette.sel = (self.palette.sel + rows).min(n.saturating_sub(1)),
            VK_PRIOR => self.palette.sel = self.palette.sel.saturating_sub(rows),
            _ => return false,
        }
        if self.palette.sel < self.palette.scroll {
            self.palette.scroll = self.palette.sel;
        } else if self.palette.sel >= self.palette.scroll + rows {
            self.palette.scroll = self.palette.sel + 1 - rows;
        }
        self.invalidate();
        true
    }

    // ---- 配置 ----
    fn pal_rows(&self) -> usize {
        let avail = self.client_height() * 0.5; // 現行: max-height 50vh
        ((avail / self.pal_row_h()) as usize).clamp(3, 12)
    }

    fn pal_row_h(&self) -> f32 {
        28.0 * self.g.scale
    }

    fn pal_box(&self) -> Box4 {
        let sc = self.g.scale;
        let w = (620.0 * sc).min(self.client_width() * 0.92);
        let x0 = (self.client_width() - w) / 2.0;
        let y0 = self.client_height() * 0.12;
        let rows = self.palette.shown.len().clamp(1, self.pal_rows());
        Box4 {
            x0,
            y0,
            x1: x0 + w,
            y1: y0 + 42.0 * sc + rows as f32 * self.pal_row_h() + 8.0 * sc,
        }
    }

    /// クリック。パレットが開いていれば必ず処理する(モーダル)。
    pub fn palette_click(&mut self, x: f32, y: f32) -> bool {
        if !self.palette.open {
            return false;
        }
        let (b, sc) = (self.pal_box(), self.g.scale);
        if x < b.x0 || x >= b.x1 || y < b.y0 || y >= b.y1 {
            self.close_palette();
            return true;
        }
        let list_top = b.y0 + 42.0 * sc + 4.0 * sc;
        if y >= list_top {
            let row = self.palette.scroll + ((y - list_top) / self.pal_row_h()) as usize;
            if row < self.palette.shown.len() {
                self.palette.sel = row;
                self.palette_run();
            }
        }
        true
    }

    pub fn palette_wheel(&mut self, rows: isize) -> bool {
        if !self.palette.open {
            return false;
        }
        let max = self.palette.shown.len().saturating_sub(self.pal_rows());
        self.palette.scroll = (self.palette.scroll as isize + rows).clamp(0, max as isize) as usize;
        self.invalidate();
        true
    }

    pub fn place_ime_palette(&self) {
        let (b, sc) = (self.pal_box(), self.g.scale);
        let f = &self.palette.field;
        let x = b.x0 + 14.0 * sc + self.field_x(&f.text, f.caret);
        unsafe {
            let ctx = ImmGetContext(self.hwnd);
            if !ctx.is_invalid() {
                let cf = CANDIDATEFORM {
                    dwIndex: 0,
                    dwStyle: CFS_CANDIDATEPOS,
                    ptCurrentPos: POINT {
                        x: x as i32,
                        y: (b.y0 + 42.0 * sc) as i32,
                    },
                    rcArea: RECT::default(),
                };
                let _ = ImmSetCandidateWindow(ctx, &cf);
                let _ = ImmReleaseContext(self.hwnd, ctx);
            }
        }
    }

    // ---- 描画 ----
    pub fn draw_palette(&self, rt: &ID2D1HwndRenderTarget, p: &Pal) {
        if !self.palette.open {
            return;
        }
        let (sc, b) = (self.g.scale, self.pal_box());
        unsafe {
            let br = |c: u32, a: f32| rt.CreateSolidColorBrush(&rgb(c, a), None).unwrap();
            let (b_text, b_muted, b_border, b_accent, b_surface) = (
                br(p.text, 1.0),
                br(p.muted, 1.0),
                br(p.border, 1.0),
                br(p.accent, 1.0),
                br(p.surface, 1.0),
            );
            // 背景を少し暗くする(現行: rgba(0,0,0,.18))
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: self.client_width(),
                    bottom: self.client_height(),
                },
                &br(0x000000, 0.18),
            );
            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: b.x0,
                    top: b.y0,
                    right: b.x1,
                    bottom: b.y1,
                },
                radiusX: 8.0 * sc,
                radiusY: 8.0 * sc,
            };
            rt.FillRoundedRectangle(&rr, &b_surface);
            rt.DrawRoundedRectangle(&rr, &b_border, 1.0, None);
            // 入力欄
            let (fy0, fy1) = (b.y0, b.y0 + 42.0 * sc);
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: b.x0 + 1.0,
                    top: fy1 - 1.0,
                    right: b.x1 - 1.0,
                    bottom: fy1,
                },
                &b_border,
            );
            let f = &self.palette.field;
            let mut text = f.text.clone();
            if !self.comp.is_empty() {
                let at = text
                    .char_indices()
                    .nth(f.caret)
                    .map(|(i, _)| i)
                    .unwrap_or(text.len());
                text.insert_str(at, &self.comp);
            }
            let yc = (fy0 + fy1) / 2.0;
            let tx = b.x0 + 14.0 * sc;
            if text.is_empty() {
                let placeholder = match self.palette.mode {
                    PalMode::Commands => "コマンドを検索",
                    PalMode::QuickOpen => "タブ・最近使ったファイルを検索",
                    PalMode::GotoLine => "行番号 (または 行:桁) を入力",
                    PalMode::ExtFilter => "外部コマンドを入力 (例: sort / jq .)",
                };
                self.ui_text(rt, placeholder, tx, yc, &b_muted);
            } else {
                self.ui_text(rt, &text, tx, yc, &b_text);
            }
            let cur = self.comp.chars().take(self.comp_cur).count();
            let cx = tx + self.field_x(&text, f.caret + cur);
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: cx,
                    top: yc - 9.0 * sc,
                    right: cx + 1.5 * sc,
                    bottom: yc + 9.0 * sc,
                },
                &b_text,
            );
            // 一覧
            let (top, rh) = (fy1 + 4.0 * sc, self.pal_row_h());
            if self.palette.shown.is_empty() {
                self.ui_text(
                    rt,
                    "一致するコマンドがありません",
                    tx,
                    top + rh / 2.0,
                    &b_muted,
                );
            }
            for i in 0..self.pal_rows() {
                let row = self.palette.scroll + i;
                let Some(&idx) = self.palette.shown.get(row) else {
                    break;
                };
                let it = &self.palette.items[idx];
                let y = top + i as f32 * rh;
                let yc = y + rh / 2.0;
                if row == self.palette.sel {
                    let band = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: b.x0 + 4.0 * sc,
                            top: y,
                            right: b.x1 - 4.0 * sc,
                            bottom: y + rh,
                        },
                        radiusX: 4.0 * sc,
                        radiusY: 4.0 * sc,
                    };
                    rt.FillRoundedRectangle(&band, &b_border);
                    rt.FillRectangle(
                        &D2D_RECT_F {
                            left: b.x0 + 4.0 * sc,
                            top: y + 2.0 * sc,
                            right: b.x0 + 7.0 * sc,
                            bottom: y + rh - 2.0 * sc,
                        },
                        &b_accent,
                    );
                }
                // 種類の札(10px・枠線付き)→ 題名 → 右寄せの補足
                let mut kx = b.x0 + 14.0 * sc;
                let kw = self.small_width(it.kind);
                let badge = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: kx,
                        top: yc - 8.0 * sc,
                        right: kx + kw + 10.0 * sc,
                        bottom: yc + 8.0 * sc,
                    },
                    radiusX: 3.0 * sc,
                    radiusY: 3.0 * sc,
                };
                rt.DrawRoundedRectangle(&badge, &b_border, 1.0, None);
                self.small_text(rt, it.kind, kx + 5.0 * sc, yc, &b_muted);
                kx += kw + 10.0 * sc + 8.0 * sc;
                let dw = self.ui_width(&it.detail);
                let tw = self.ui_text(rt, &it.title, kx, yc, &b_text);
                if !it.detail.is_empty() && kx + tw + 12.0 * sc < b.x1 - 14.0 * sc - dw {
                    self.ui_text(rt, &it.detail, b.x1 - 14.0 * sc - dw, yc, &b_muted);
                }
            }
        }
    }
}

impl App {
    /// コマンドパレットの一覧のスクロールバー用の情報
    pub(crate) fn palette_bar(&self) -> Option<crate::vscroll::Bar> {
        if !self.palette.open {
            return None;
        }
        let (b, sc, rows) = (self.pal_box(), self.g.scale, self.pal_rows());
        let total = self.palette.shown.len();
        (total > rows).then_some(crate::vscroll::Bar {
            right: b.x1,
            top: b.y0 + 46.0 * sc,
            bottom: b.y1 - 4.0 * sc,
            total: total as f32,
            view: rows as f32,
            off: self.palette.scroll as f32,
        })
    }

    pub(crate) fn palette_bar_set(&mut self, off: f32) {
        let max = self.palette.shown.len().saturating_sub(self.pal_rows());
        self.palette.scroll = (off.round().max(0.0) as usize).min(max);
        self.invalidate();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_score_matches_subsequences_and_prefers_tight_prefix_matches() {
        assert!(score("zzz", "行を削除").is_none());
        assert!(score("", "なんでも").is_some());
        let tight = score("行を削", "行を削除").unwrap();
        let loose = score("行除", "行を削除").unwrap();
        assert!(tight > loose);
        // 短い候補が(わずかに)優先される
        assert!(score("保存", "保存").unwrap() > score("保存", "名前を付けて保存…").unwrap());
        // 空白は無視する
        assert!(score("行 を 削", "行を削除").is_some());
    }

    #[test]
    fn every_command_is_listed_once_with_a_title() {
        let items = all_items();
        assert!(items.len() > 80);
        assert!(
            items
                .iter()
                .all(|i| !i.title.is_empty() && !i.kind.is_empty())
        );
        let mut titles: Vec<&str> = items.iter().map(|i| i.title.as_str()).collect();
        titles.sort_unstable();
        titles.dedup();
        assert_eq!(titles.len(), items.len(), "題名が重複している");
    }
}
