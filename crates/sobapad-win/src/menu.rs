//! コマンドとネイティブのポップアップメニュー。☰ メニューとステータスバーの項目が共有する。
//! メニューは項目の木(`Item`)で表し、Win32 の HMENU へ変換する。選ばれたコマンドは `App::exec` が実行する。

use sobapad_core::file::LineEnding;
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::PCWSTR;

use crate::app::App;
use crate::stats;
use crate::syntax::Lang;
use crate::textconv;
use crate::winlook::OPACITIES;
use sobapad_core::file::encode;

pub const ENCODINGS: [&str; 10] = [
    "UTF-8",
    "UTF-16LE",
    "UTF-16BE",
    "Shift_JIS",
    "EUC-JP",
    "ISO-2022-JP",
    "GBK",
    "Big5",
    "EUC-KR",
    "windows-1252",
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cmd {
    New,
    Open,
    Save,
    SaveAs,
    CloseTab,
    ReopenClosed,
    ReopenClosedAt(u8),
    QuickOpen,
    GotoLine,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    Quit,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
    ToggleTheme,
    ReopenAs(&'static str),
    SaveEncoding(&'static str),
    ToggleBom,
    SetEol(LineEnding),
    SetWrap(&'static str),
    SetColumn(u32),
    ToggleWrap,
    ToggleRuler,
    ToggleMinimap,
    FontPanel,
    About,
    ClearHistory,
    TabClose(u8),
    TabCloseOthers(u8),
    TabCloseRight(u8),
    TabCopyPath(u8),
    TabReveal(u8),
    TabDetach(u8),
    /// タブ一覧から選んだタブへ切り替える
    TabGo(u16),
    MdCopy,
    MdSelectAll,
    MdLinkOpen,
    MdLinkCopy,
    MdView,
    CsvView,
    ToggleTail,
    SplitRight,
    SplitBottom,
    SplitClose,
    SplitFocusToggle,
    SplitSyncScroll,
    CompareFile,
    CompareTab(u8),
    Shortcuts,
    ExplorerRegister,
    ExplorerUnregister,
    AssocRegister,
    AssocUnregister,
    /// このタブの文字コード・BOM・改行を新規ファイルの既定にする
    SetNewDefault,
    /// 文字数メニューの値をコピーする(`App::stat_copy` の番号)
    CopyStat(u8),
    /// 入力補助の設定("auto" / "on" / "off")
    SetComplete(&'static str),
    SetBrackets(&'static str),
    /// 畳んだステータス項目を実行する
    Status(crate::app::StatusHit),
    Noop,
    ToggleTop,
    SetOpacity(u8),
    FindOpen,
    SelectNext,
    FindInFiles,
    FindInTabs,
    FindInCurrent,
    History,
    /// 設定画面の選択肢(項目の番号, 選択肢の番号)
    SetOpt(u8, u16),
    OpenSettings,
    OpenSettingsFile,
    ToggleMarks,
    ToggleSidebar,
    /// 最近使ったファイルを開く(`App::recent` の番号)
    OpenRecent(u8),
    ClearRecent,
    Palette,
    DupDown,
    DupUp,
    DelLine,
    MoveUp,
    MoveDown,
    Join,
    SortAsc,
    SortDesc,
    Reverse,
    Unique,
    RemoveBlank,
    TrimTrailing,
    Upper,
    Lower,
    /// 文字種の変換(`textconv::CONVERSIONS` の番号)
    Conv(u8),
    Comment,
    IndentMore,
    IndentLess,
    SetTabSize(u8),
    ToggleInsertSpaces,
    ConvertIndentSpaces,
    ConvertIndentTabs,
    ToggleOutline,
    OutlineJump,
    /// 言語を手動で選ぶ(`Lang::MENU` の番号。範囲外は「テキスト」)
    SetLang(u8),
    /// ユーザー定義言語を手動で選ぶ(`user_lang::list()` の番号)
    SetUserLang(u8),
    /// ユーザー言語ルールフォルダと使い方ガイドを開く
    OpenUserLangDir,
    /// ユーザー言語定義を再読み込みする
    ReloadUserLangs,
    Fold,
    Unfold,
    FoldAll,
    UnfoldAll,
    SelectMatches,
    CursorAbove,
    CursorBelow,
    FindReplace,
    FindNext,
    FindPrev,
    BookmarkToggle,
    BookmarkNext,
    BookmarkPrev,
    BookmarkClear,
    BookmarkMatches,
    BookmarkExtract,
    BookmarkDelete,
    BookmarkDeleteUnmarked,
    FormatJson,
    MinifyJson,
    FormatXml,
    MinifyXml,
    MacroToggleRecord,
    MacroPlay,
    MacroPlayToEnd,
    OpenLinkAtCaret,
    Print,
    ExtFilter,
}

pub enum Item {
    Cmd {
        label: String,
        cmd: Cmd,
        checked: bool,
        enabled: bool,
    },
    Sep,
    Sub(String, Vec<Item>),
}

fn cmd(label: &str, c: Cmd) -> Item {
    Item::Cmd {
        label: label.into(),
        cmd: c,
        checked: false,
        enabled: true,
    }
}

/// 「UTF-8 (BOM) / CRLF」のような文字コードと改行の説明
pub(crate) fn describe_meta(enc: &str, bom: bool, eol: LineEnding) -> String {
    let e = match eol {
        LineEnding::Crlf => "CRLF",
        LineEnding::Lf => "LF",
        LineEnding::Cr => "CR",
    };
    format!("{enc}{} / {e}", if bom { " (BOM)" } else { "" })
}

/// メニュー項目の右端のキー表示を、今の割り当て(設定の shortcuts)に合わせる
fn relabel(items: &mut [Item], shortcuts: &std::collections::BTreeMap<String, String>) {
    for it in items {
        match it {
            Item::Cmd { label, cmd, .. } => {
                if let Some(k) = crate::shortcut::key_for(shortcuts, *cmd) {
                    let base = label.split('\t').next().unwrap_or("").to_string();
                    *label = if k.is_empty() {
                        base
                    } else {
                        format!("{base}\t{k}")
                    };
                }
            }
            Item::Sub(_, v) => relabel(v, shortcuts),
            Item::Sep => {}
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 項目の木を HMENU にする。選択結果を引くため、コマンドを `table` に積み、その番号 + 1 を ID にする。
fn build(items: &[Item], table: &mut Vec<Cmd>) -> HMENU {
    unsafe {
        let h = CreatePopupMenu().unwrap();
        for it in items {
            match it {
                Item::Sep => {
                    let _ = AppendMenuW(h, MF_SEPARATOR, 0, PCWSTR::null());
                }
                Item::Cmd {
                    label,
                    cmd,
                    checked,
                    enabled,
                } => {
                    table.push(*cmd);
                    let mut flags = MF_STRING;
                    if *checked {
                        flags |= MF_CHECKED;
                    }
                    if !*enabled {
                        flags |= MF_GRAYED;
                    }
                    let w = wide(label);
                    let _ = AppendMenuW(h, flags, table.len(), PCWSTR(w.as_ptr()));
                }
                Item::Sub(label, children) => {
                    let sub = build(children, table);
                    let w = wide(label);
                    let _ =
                        AppendMenuW(h, MF_POPUP | MF_STRING, sub.0 as usize, PCWSTR(w.as_ptr()));
                }
            }
        }
        h
    }
}

impl App {
    /// クライアント座標 (x, y) にメニューを出し、選ばれたコマンドを返す。`above` なら点の上側に開く(ステータスバー用)。
    pub(crate) fn popup(&self, x: f32, y: f32, items: Vec<Item>, above: bool) -> Option<Cmd> {
        let mut items = items;
        relabel(&mut items, &self.settings.shortcuts);
        let mut table = Vec::new();
        let menu = build(&items, &mut table);
        let mut pt = POINT {
            x: x as i32,
            y: y as i32,
        };
        let id = unsafe {
            let _ = ClientToScreen(self.hwnd, &mut pt);
            let _ = SetForegroundWindow(self.hwnd);
            let align = if above { TPM_BOTTOMALIGN } else { TPM_TOPALIGN };
            let r = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_LEFTALIGN | align,
                pt.x,
                pt.y,
                Some(0),
                self.hwnd,
                None,
            );
            let _ = DestroyMenu(menu);
            r.0 as usize
        };
        id.checked_sub(1).and_then(|i| table.get(i).copied())
    }

    pub fn open_main_menu(&mut self) {
        let (x, y) = (6.0 * self.g.scale, self.g.top_px);
        let items = self.main_menu();
        if let Some(c) = self.popup(x, y, items, false) {
            self.exec(c);
        }
    }

    pub fn open_encoding_menu(&mut self, x: f32) {
        let y = self.client_height() - self.g.bot_px;
        let items = self.status_encoding_menu();
        if let Some(c) = self.popup(x, y, items, true) {
            self.exec(c);
        }
    }

    pub fn open_top_menu(&mut self, x: f32) {
        let y = self.client_height() - self.g.bot_px;
        let mut items = vec![
            Item::Cmd {
                label: "常に手前に表示\tCtrl+Shift+Q".into(),
                cmd: Cmd::ToggleTop,
                checked: self.settings.always_on_top,
                enabled: true,
            },
            Item::Sep,
            Item::Cmd {
                label: "ウィンドウの透明度".into(),
                cmd: Cmd::Noop,
                checked: false,
                enabled: false,
            },
        ];
        for p in OPACITIES {
            let label = if p == 100 {
                "不透明 (100%)".to_string()
            } else {
                format!("{p}%")
            };
            items.push(Item::Cmd {
                label,
                cmd: Cmd::SetOpacity(p),
                checked: self.settings.opacity == p,
                enabled: true,
            });
        }
        if let Some(c) = self.popup(x, y, items, true) {
            self.exec(c);
        }
    }

    /// 文字数の集計(選択範囲があればその範囲、なければ文書全体)
    pub fn open_stats_menu(&mut self, x: f32) {
        const LIMIT: usize = 2_000_000;
        let y = self.client_height() - self.g.bot_px;
        let info = |label: String| Item::Cmd {
            label,
            cmd: Cmd::Noop,
            checked: false,
            enabled: false,
        };
        let d = self.doc();
        let sel = d.selected_text();
        let mut copy: Vec<String> = Vec::new();
        let items = if sel.is_empty() && d.len_chars() > LIMIT {
            vec![info(
                "文書が大きいため集計できません(範囲を選択してください)".into(),
            )]
        } else {
            let (text, head) = if sel.is_empty() {
                (d.rope.to_string(), "文書全体の集計")
            } else {
                (sel, "選択範囲の集計")
            };
            let s = stats::compute(&text);
            let bytes = encode(&text, &d.meta).map(|b| b.len()).unwrap_or(0);
            let rows: Vec<(String, String)> = vec![
                (
                    format!("文字数(改行を含む): {}", group(s.chars)),
                    s.chars.to_string(),
                ),
                (
                    format!("文字数(改行を除く): {}", group(s.chars_no_newline)),
                    s.chars_no_newline.to_string(),
                ),
                (format!("行数: {}", group(s.lines)), s.lines.to_string()),
                (
                    format!("全角: {} 文字", group(s.full_width)),
                    s.full_width.to_string(),
                ),
                (
                    format!("半角: {} 文字", group(s.half_width)),
                    s.half_width.to_string(),
                ),
                (
                    format!("バイト数 ({}): {}", d.meta.encoding, group(bytes)),
                    bytes.to_string(),
                ),
                (
                    format!("原稿用紙(400 字詰め): {:.1} 枚", s.manuscript_pages),
                    format!("{:.1}", s.manuscript_pages),
                ),
            ];
            let mut v = vec![info(head.into()), Item::Sep];
            for (i, (label, raw)) in rows.into_iter().enumerate() {
                v.push(Item::Cmd {
                    label,
                    cmd: Cmd::CopyStat(i as u8),
                    checked: false,
                    enabled: true,
                });
                copy.push(raw);
            }
            v.push(Item::Sep);
            v.push(info("項目をクリックすると値をコピーします".into()));
            v
        };
        self.stat_copy = copy;
        if let Some(c) = self.popup(x, y, items, true) {
            self.exec(c);
        }
    }

    /// 幅が足りず畳まれたステータス項目のメニュー
    pub fn open_more_menu(&mut self, x: f32) {
        self.status_more_x = x;
        let y = self.client_height() - self.g.bot_px;
        let items: Vec<Item> = self
            .status_hidden
            .iter()
            .map(|(label, h)| Item::Cmd {
                label: label.clone(),
                cmd: Cmd::Status(*h),
                checked: false,
                enabled: true,
            })
            .collect();
        if let Some(c) = self.popup(x, y, items, true) {
            self.exec(c);
        }
    }

    pub fn open_wrap_menu(&mut self, x: f32) {
        let y = self.client_height() - self.g.bot_px;
        let items = self.wrap_menu();
        if let Some(c) = self.popup(x, y, items, true) {
            self.exec(c);
        }
    }

    fn wrap_menu(&self) -> Vec<Item> {
        let (mode, col) = (self.settings.wrap_mode.as_str(), self.settings.column);
        let head = |t: &str| Item::Cmd {
            label: t.into(),
            cmd: Cmd::Noop,
            checked: false,
            enabled: false,
        };
        let pick = |label: String, m: &'static str| Item::Cmd {
            label,
            cmd: Cmd::SetWrap(m),
            checked: mode == m,
            enabled: true,
        };
        let mut v = vec![
            head("折り返し"),
            pick("折り返さない".into(), "off"),
            pick("ウィンドウ幅で折り返す\tAlt+Z".into(), "window"),
            pick(format!("指定桁({col} 桁)で折り返す"), "column"),
            Item::Sep,
            head("桁数(折り返し・桁ガイド共通。全角は 2 桁)"),
        ];
        for c in [40u32, 60, 72, 80, 100, 120] {
            v.push(Item::Cmd {
                label: format!("{c} 桁"),
                cmd: Cmd::SetColumn(c),
                checked: col == c,
                enabled: true,
            });
        }
        v.push(Item::Sep);
        v.push(Item::Cmd {
            label: format!("桁ガイドを表示({col} 桁)"),
            cmd: Cmd::ToggleRuler,
            checked: self.settings.ruler,
            enabled: true,
        });
        v
    }

    /// 入力補助(補完ポップアップ・括弧の自動補完)のメニュー
    pub fn open_assist_menu(&mut self, x: f32) {
        self.status_more_x = x;
        let y = self.client_height() - self.g.bot_px;
        let head = |t: &str| Item::Cmd {
            label: t.into(),
            cmd: Cmd::Noop,
            checked: false,
            enabled: false,
        };
        let modes = [
            ("auto", "自動(コード言語のみ)"),
            ("on", "常にオン"),
            ("off", "常にオフ"),
        ];
        let mut items = vec![head("入力補完のポップアップ")];
        for (m, label) in modes {
            items.push(Item::Cmd {
                label: label.into(),
                cmd: Cmd::SetComplete(m),
                checked: self.settings.complete_mode == m,
                enabled: true,
            });
        }
        items.push(Item::Sep);
        items.push(head("括弧・引用符の自動補完"));
        for (m, label) in modes {
            items.push(Item::Cmd {
                label: label.into(),
                cmd: Cmd::SetBrackets(m),
                checked: self.settings.brackets_mode == m,
                enabled: true,
            });
        }
        items.push(Item::Sep);
        items.push(head(
            "「自動」は、プレーンテキストでは切り、コードの言語では入れます",
        ));
        if let Some(c) = self.popup(x, y, items, true) {
            self.exec(c);
        }
    }

    pub fn open_lang_menu(&mut self, x: f32) {
        let y = self.client_height() - self.g.bot_px;
        let cur = self.doc().lang_name().to_string();
        let mut items = vec![Item::Cmd {
            label: crate::lang::PLAIN.into(),
            cmd: Cmd::SetLang(u8::MAX),
            checked: cur == crate::lang::PLAIN,
            enabled: true,
        }];
        for (i, l) in Lang::MENU.iter().enumerate() {
            items.push(Item::Cmd {
                label: l.name().into(),
                cmd: Cmd::SetLang(i as u8),
                checked: cur == l.name(),
                enabled: true,
            });
        }
        let user_langs = crate::user_lang::list();
        if !user_langs.is_empty() {
            items.push(Item::Sep);
            for (i, u) in user_langs.iter().enumerate() {
                if i >= u8::MAX as usize {
                    break;
                }
                items.push(Item::Cmd {
                    label: u.name.clone(),
                    cmd: Cmd::SetUserLang(i as u8),
                    checked: cur == u.name,
                    enabled: true,
                });
            }
        }
        items.push(Item::Sep);
        items.push(Item::Cmd {
            label: "+ 言語ルールを追加 / 編集...".into(),
            cmd: Cmd::OpenUserLangDir,
            checked: false,
            enabled: true,
        });
        if let Some(c) = self.popup(x, y, items, true) {
            self.exec(c);
        }
    }

    pub fn open_eol_menu(&mut self, x: f32) {
        let y = self.client_height() - self.g.bot_px;
        let mut items = self.eol_menu();
        items.extend(self.new_default_items());
        if let Some(c) = self.popup(x, y, items, true) {
            self.exec(c);
        }
    }

    /// 画面分割メニューの共通項目(ステータスバー・☰メニュー・右クリックで共有)
    pub(crate) fn split_menu_items(&self) -> Vec<Item> {
        let split_on = self.split.mode != crate::split::SplitMode::Off;
        vec![
            Item::Cmd {
                label: "左右に分割".into(),
                cmd: Cmd::SplitRight,
                checked: self.split.mode == crate::split::SplitMode::Right,
                enabled: true,
            },
            Item::Cmd {
                label: "上下に分割".into(),
                cmd: Cmd::SplitBottom,
                checked: self.split.mode == crate::split::SplitMode::Bottom,
                enabled: true,
            },
            Item::Cmd {
                label: "分割を解除".into(),
                cmd: Cmd::SplitClose,
                checked: false,
                enabled: split_on,
            },
            Item::Sep,
            Item::Cmd {
                label: "同期スクロール".into(),
                cmd: Cmd::SplitSyncScroll,
                checked: self.split.sync_scroll,
                enabled: split_on,
            },
            Item::Cmd {
                label: "分割ペインのフォーカスを切り替え\tF6".into(),
                cmd: Cmd::SplitFocusToggle,
                checked: false,
                enabled: split_on && !self.md_split_active(),
            },
        ]
    }

    /// ステータスバー「分割」のポップアップメニュー
    pub fn open_split_menu(&mut self, x: f32) {
        let y = self.client_height() - self.g.bot_px;
        let items = self.split_menu_items();
        if let Some(c) = self.popup(x, y, items, true) {
            self.exec(c);
        }
    }

    pub fn open_indent_menu(&mut self, x: f32) {
        let y = self.client_height() - self.g.bot_px;
        let d = self.doc();
        let mut items = vec![
            Item::Cmd {
                label: "スペースでインデント".into(),
                cmd: Cmd::ToggleInsertSpaces,
                checked: d.insert_spaces,
                enabled: true,
            },
            Item::Sep,
        ];
        for n in [2u8, 4, 8] {
            items.push(Item::Cmd {
                label: format!("タブ幅: {n}"),
                cmd: Cmd::SetTabSize(n),
                checked: d.tab_size == n,
                enabled: true,
            });
        }
        items.push(Item::Sep);
        items.push(cmd("インデントをスペースに変換", Cmd::ConvertIndentSpaces));
        items.push(cmd("インデントをタブに変換", Cmd::ConvertIndentTabs));
        if let Some(c) = self.popup(x, y, items, true) {
            self.exec(c);
        }
    }

    /// 「最近使ったファイル」(15 件まで)
    fn recent_menu(&self) -> Item {
        let mut v: Vec<Item> = self
            .recent
            .iter()
            .take(15)
            .enumerate()
            .map(|(i, p)| {
                let name = std::path::Path::new(p)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| p.clone());
                // メニューの & はアクセラレータ記号になるので、二重にして文字として出す
                cmd(&name.replace('&', "&&"), Cmd::OpenRecent(i as u8))
            })
            .collect();
        if v.is_empty() {
            v.push(Item::Cmd {
                label: "(履歴はありません)".into(),
                cmd: Cmd::Noop,
                checked: false,
                enabled: false,
            });
        } else {
            v.push(Item::Sep);
            v.push(cmd("履歴を消去", Cmd::ClearRecent));
        }
        Item::Sub("最近使ったファイル".into(), v)
    }

    fn eol_menu(&self) -> Vec<Item> {
        let cur = self.doc().meta.line_ending;
        [
            (LineEnding::Crlf, "CRLF"),
            (LineEnding::Lf, "LF"),
            (LineEnding::Cr, "CR"),
        ]
        .into_iter()
        .map(|(e, l)| Item::Cmd {
            label: l.into(),
            cmd: Cmd::SetEol(e),
            checked: cur == e,
            enabled: true,
        })
        .collect()
    }

    fn encoding_menu(&self) -> Vec<Item> {
        let d = self.doc();
        let cur = d.meta.encoding.to_lowercase();
        let reopen = ENCODINGS
            .iter()
            .map(|n| Item::Cmd {
                label: (*n).into(),
                cmd: Cmd::ReopenAs(n),
                checked: n.to_lowercase() == cur,
                enabled: d.path.is_some(),
            })
            .collect();
        let convert = ENCODINGS
            .iter()
            .map(|n| Item::Cmd {
                label: (*n).into(),
                cmd: Cmd::SaveEncoding(n),
                checked: n.to_lowercase() == cur,
                enabled: true,
            })
            .collect();
        vec![
            Item::Sub("エンコーディングを指定して開き直す".into(), reopen),
            Item::Sub("保存時のエンコーディングを変換".into(), convert),
            Item::Sep,
            Item::Cmd {
                label: "BOM を付ける".into(),
                cmd: Cmd::ToggleBom,
                checked: d.meta.bom,
                enabled: true,
            },
        ]
    }

    /// ステータスバーの文字コードメニュー(見出し付きの平らな一覧)
    fn status_encoding_menu(&self) -> Vec<Item> {
        let d = self.doc();
        let cur = d.meta.encoding.to_lowercase();
        let head = |t: &str| Item::Cmd {
            label: t.into(),
            cmd: Cmd::Noop,
            checked: false,
            enabled: false,
        };
        let mut v = vec![head("エンコーディングを指定して開き直す")];
        for n in ENCODINGS.iter() {
            v.push(Item::Cmd {
                label: (*n).into(),
                cmd: Cmd::ReopenAs(n),
                checked: n.to_lowercase() == cur,
                enabled: d.path.is_some(),
            });
        }
        v.push(Item::Sep);
        v.push(head("保存時のエンコーディングを変換"));
        for n in ENCODINGS.iter() {
            v.push(Item::Cmd {
                label: (*n).into(),
                cmd: Cmd::SaveEncoding(n),
                checked: n.to_lowercase() == cur,
                enabled: true,
            });
        }
        v.push(Item::Sep);
        v.push(Item::Cmd {
            label: "BOM を付ける".into(),
            cmd: Cmd::ToggleBom,
            checked: d.meta.bom,
            enabled: true,
        });
        v.extend(self.new_default_items());
        v
    }

    /// 文字コード・改行メニューの末尾: 新規ファイルの既定
    fn new_default_items(&self) -> Vec<Item> {
        let (s, m) = (&self.settings, &self.doc().meta);
        vec![
            Item::Sep,
            Item::Cmd {
                label: format!(
                    "新規ファイルの既定: {}",
                    describe_meta(&s.new_encoding, s.new_bom, s.new_line_ending)
                ),
                cmd: Cmd::Noop,
                checked: false,
                enabled: false,
            },
            cmd(
                &format!(
                    "このタブの設定({})を既定にする",
                    describe_meta(&m.encoding, m.bom, m.line_ending)
                ),
                Cmd::SetNewDefault,
            ),
        ]
    }

    fn main_menu(&self) -> Vec<Item> {
        let d = self.doc();
        let ro = d.tail.is_some();
        let has_bm = !d.bookmarks.is_empty();
        let has_macro = !self.keymacro.steps.is_empty();
        let toggle = |label: &str, c: Cmd, enabled: bool| Item::Cmd {
            label: label.into(),
            cmd: c,
            checked: false,
            enabled,
        };
        vec![
            Item::Sub(
                "ファイル".into(),
                vec![
                    cmd("新規\tCtrl+N", Cmd::New),
                    cmd("開く…\tCtrl+O", Cmd::Open),
                    self.recent_menu(),
                    cmd("クイックオープン\tCtrl+P", Cmd::QuickOpen),
                    cmd("閉じたタブを開く\tCtrl+Shift+T", Cmd::ReopenClosed),
                    Item::Sep,
                    cmd("保存\tCtrl+S", Cmd::Save),
                    cmd("名前を付けて保存…\tCtrl+Shift+S", Cmd::SaveAs),
                    cmd("印刷…", Cmd::Print),
                    cmd("保存履歴…", Cmd::History),
                    Item::Sep,
                    cmd("タブを閉じる\tCtrl+W", Cmd::CloseTab),
                    Item::Sep,
                    cmd("終了", Cmd::Quit),
                ],
            ),
            Item::Sub(
                "編集".into(),
                vec![
                    toggle("元に戻す\tCtrl+Z", Cmd::Undo, !d.undo.is_empty() && !ro),
                    toggle("やり直し\tCtrl+Y", Cmd::Redo, !d.redo.is_empty() && !ro),
                    Item::Sep,
                    toggle("切り取り\tCtrl+X", Cmd::Cut, !ro),
                    cmd("コピー\tCtrl+C", Cmd::Copy),
                    toggle("貼り付け\tCtrl+V", Cmd::Paste, !ro),
                    cmd("すべて選択\tCtrl+A", Cmd::SelectAll),
                    Item::Sep,
                    Item::Sub(
                        "行の操作".into(),
                        vec![
                            cmd("行を複製(下へ)\tShift+Alt+\u{2193}", Cmd::DupDown),
                            cmd("行を複製(上へ)\tShift+Alt+\u{2191}", Cmd::DupUp),
                            cmd("行を削除\tCtrl+Shift+K", Cmd::DelLine),
                            cmd("行を上へ移動\tAlt+\u{2191}", Cmd::MoveUp),
                            cmd("行を下へ移動\tAlt+\u{2193}", Cmd::MoveDown),
                            cmd("行を結合", Cmd::Join),
                            Item::Sep,
                            cmd("行を昇順に並べ替え(自然順)", Cmd::SortAsc),
                            cmd("行を降順に並べ替え(自然順)", Cmd::SortDesc),
                            cmd("行の順序を逆にする", Cmd::Reverse),
                            Item::Sep,
                            cmd("重複行を削除", Cmd::Unique),
                            cmd("空行を削除", Cmd::RemoveBlank),
                            cmd("行末の空白を削除", Cmd::TrimTrailing),
                        ],
                    ),
                    Item::Sub(
                        "文字種の変換".into(),
                        textconv::CONVERSIONS
                            .iter()
                            .enumerate()
                            .map(|(i, (label, _))| cmd(label, Cmd::Conv(i as u8)))
                            .collect(),
                    ),
                    Item::Sub(
                        "大文字・小文字".into(),
                        vec![
                            cmd("大文字にする", Cmd::Upper),
                            cmd("小文字にする", Cmd::Lower),
                        ],
                    ),
                    Item::Sub(
                        "整形・フィルター".into(),
                        vec![
                            toggle("JSON を整形", Cmd::FormatJson, !ro),
                            toggle("JSON を圧縮", Cmd::MinifyJson, !ro),
                            Item::Sep,
                            toggle("XML を整形", Cmd::FormatXml, !ro),
                            toggle("XML を圧縮", Cmd::MinifyXml, !ro),
                            Item::Sep,
                            toggle("外部コマンドでフィルター…", Cmd::ExtFilter, !ro),
                        ],
                    ),
                    Item::Sep,
                    cmd("コメントの切り替え\tCtrl+/", Cmd::Comment),
                    cmd("インデントを増やす\tCtrl+]", Cmd::IndentMore),
                    cmd("インデントを減らす\tCtrl+[", Cmd::IndentLess),
                    Item::Sep,
                    Item::Sub(
                        "折りたたみ".into(),
                        vec![
                            cmd("現在の行を折りたたむ\tCtrl+Shift+[", Cmd::Fold),
                            cmd("現在の行の折りたたみを解除\tCtrl+Shift+]", Cmd::Unfold),
                            cmd("すべて折りたたむ\tCtrl+Alt+[", Cmd::FoldAll),
                            cmd("すべての折りたたみを解除\tCtrl+Alt+]", Cmd::UnfoldAll),
                        ],
                    ),
                    Item::Sub(
                        "複数カーソル・選択".into(),
                        vec![
                            cmd("次の同じ語も選択に追加\tCtrl+D", Cmd::SelectNext),
                            cmd("同じ語をすべて選択\tCtrl+Shift+L", Cmd::SelectMatches),
                            cmd("上にカーソルを追加\tCtrl+Alt+\u{2191}", Cmd::CursorAbove),
                            cmd("下にカーソルを追加\tCtrl+Alt+\u{2193}", Cmd::CursorBelow),
                            Item::Sep,
                            toggle("矩形選択: Alt を押しながらドラッグ", Cmd::Noop, false),
                            toggle("複数カーソル: Ctrl+クリック", Cmd::Noop, false),
                        ],
                    ),
                ],
            ),
            Item::Sub(
                "検索".into(),
                vec![
                    cmd("検索・置換…\tCtrl+F", Cmd::FindOpen),
                    cmd("置換…\tCtrl+H", Cmd::FindReplace),
                    Item::Sep,
                    cmd("次を検索\tF3", Cmd::FindNext),
                    cmd("前を検索\tShift+F3", Cmd::FindPrev),
                    Item::Sep,
                    cmd("現在のタブ内を一覧検索…", Cmd::FindInCurrent),
                    cmd("開いている全タブを検索…", Cmd::FindInTabs),
                    cmd("フォルダ内を検索…\tCtrl+Shift+H", Cmd::FindInFiles),
                    Item::Sep,
                    cmd("指定行へ移動…\tCtrl+G", Cmd::GotoLine),
                    cmd("見出し・関数へ移動\tCtrl+Shift+O", Cmd::OutlineJump),
                    cmd("カーソル下の URL・ファイルを開く", Cmd::OpenLinkAtCaret),
                    Item::Sep,
                    Item::Sub(
                        "ブックマーク".into(),
                        vec![
                            cmd("ブックマークの切り替え\tCtrl+F2", Cmd::BookmarkToggle),
                            toggle("次のブックマークへ移動\tF2", Cmd::BookmarkNext, has_bm),
                            toggle(
                                "前のブックマークへ移動\tShift+F2",
                                Cmd::BookmarkPrev,
                                has_bm,
                            ),
                            Item::Sep,
                            cmd("検索一致行をすべてブックマーク", Cmd::BookmarkMatches),
                            toggle(
                                "ブックマーク行を新しいタブへ抽出",
                                Cmd::BookmarkExtract,
                                has_bm,
                            ),
                            toggle("ブックマーク行を削除", Cmd::BookmarkDelete, has_bm && !ro),
                            toggle(
                                "ブックマーク以外の行を削除",
                                Cmd::BookmarkDeleteUnmarked,
                                has_bm && !ro,
                            ),
                            Item::Sep,
                            toggle("ブックマークをすべて解除", Cmd::BookmarkClear, has_bm),
                        ],
                    ),
                ],
            ),
            Item::Sub(
                "表示".into(),
                vec![
                    Item::Sub("折り返し".into(), self.wrap_menu()),
                    Item::Sub(
                        "ズーム".into(),
                        vec![
                            cmd("拡大 (フォント +1)", Cmd::ZoomIn),
                            cmd("縮小 (フォント -1)", Cmd::ZoomOut),
                            cmd("ズームをリセット", Cmd::ZoomReset),
                        ],
                    ),
                    Item::Sep,
                    Item::Cmd {
                        label: "サイドバー\tCtrl+B".into(),
                        cmd: Cmd::ToggleSidebar,
                        checked: self.sidebar.open,
                        enabled: true,
                    },
                    Item::Cmd {
                        label: "アウトライン".into(),
                        cmd: Cmd::ToggleOutline,
                        checked: self.outline.open,
                        enabled: true,
                    },
                    Item::Cmd {
                        label: "ミニマップを表示".into(),
                        cmd: Cmd::ToggleMinimap,
                        checked: self.settings.minimap,
                        enabled: true,
                    },
                    Item::Cmd {
                        label: "空白・改行を表示\tCtrl+Shift+M".into(),
                        cmd: Cmd::ToggleMarks,
                        checked: self.show_marks,
                        enabled: true,
                    },
                    Item::Sep,
                    cmd("配色テーマ…\tCtrl+Shift+Y", Cmd::ToggleTheme),
                    cmd("フォント…", Cmd::FontPanel),
                    Item::Cmd {
                        label: "Markdown 閲覧ビュー\tCtrl+Shift+V".into(),
                        cmd: Cmd::MdView,
                        checked: self.md_active(),
                        enabled: true,
                    },
                    Item::Cmd {
                        label: "CSV / TSV 表ビュー".into(),
                        cmd: Cmd::CsvView,
                        checked: self.csv_active(),
                        enabled: true,
                    },
                    Item::Cmd {
                        label: "末尾追従 (tail) モード".into(),
                        cmd: Cmd::ToggleTail,
                        checked: ro,
                        enabled: d.path.is_some(),
                    },
                    Item::Sep,
                    Item::Sub("画面分割".into(), self.split_menu_items()),
                    Item::Sep,
                    cmd("設定…\tCtrl+,", Cmd::OpenSettings),
                    cmd("キーボードショートカット…", Cmd::Shortcuts),
                ],
            ),
            Item::Sub(
                "ツール".into(),
                vec![
                    Item::Sub(
                        "キーマクロ".into(),
                        vec![
                            Item::Cmd {
                                label: if self.keymacro.recording {
                                    "記録を停止\tCtrl+Shift+R".into()
                                } else {
                                    "記録を開始\tCtrl+Shift+R".into()
                                },
                                cmd: Cmd::MacroToggleRecord,
                                checked: self.keymacro.recording,
                                enabled: !ro,
                            },
                            toggle(
                                "キーマクロを再生\tCtrl+Shift+E",
                                Cmd::MacroPlay,
                                has_macro && !ro && !self.keymacro.recording,
                            ),
                            toggle(
                                "末尾まで繰り返し再生",
                                Cmd::MacroPlayToEnd,
                                has_macro && !ro && !self.keymacro.recording,
                            ),
                        ],
                    ),
                    toggle("外部コマンドでフィルター…", Cmd::ExtFilter, !ro),
                    Item::Sep,
                    Item::Sub(
                        "差分比較".into(),
                        vec![
                            cmd("別のファイルと差分比較…", Cmd::CompareFile),
                            Item::Sub(
                                "別のタブと差分比較".into(),
                                if self.docs.len() <= 1 {
                                    vec![toggle("(他のタブがありません)", Cmd::Noop, false)]
                                } else {
                                    self.docs
                                        .iter()
                                        .enumerate()
                                        .filter(|(i, _)| *i != self.active)
                                        .take(20)
                                        .map(|(i, d)| {
                                            cmd(
                                                &d.title().replace('&', "&&"),
                                                Cmd::CompareTab(i as u8),
                                            )
                                        })
                                        .collect()
                                },
                            ),
                        ],
                    ),
                    Item::Sep,
                    cmd("コマンドパレット\tCtrl+Shift+P", Cmd::Palette),
                ],
            ),
            Item::Sub("文字コード".into(), {
                let mut v = self.encoding_menu();
                v.push(Item::Sep);
                v.extend(self.eol_menu());
                v
            }),
            Item::Sub(
                "ヘルプ".into(),
                vec![
                    cmd("コマンドパレット\tCtrl+Shift+P", Cmd::Palette),
                    cmd("キーボードショートカット…", Cmd::Shortcuts),
                    Item::Sep,
                    cmd("SobaPad について", Cmd::About),
                ],
            ),
        ]
    }
}

/// 3 桁区切り
fn group(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}
