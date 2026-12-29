//! コマンドとネイティブのポップアップメニュー。☰ メニューとステータスバーの項目が共有する。
//! メニューは項目の木(`Item`)で表し、Win32 の HMENU へ変換する。選ばれたコマンドは `App::exec` が実行する。

use sobapad_core::file::LineEnding;
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::PCWSTR;

use crate::app::App;
use crate::dialogs;
use crate::doc::Doc;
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
fn describe_meta(enc: &str, bom: bool, eol: LineEnding) -> String {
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
        let cur = self.doc().lang_name();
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
        vec![
            Item::Sub(
                "ファイル".into(),
                vec![
                    cmd("新規\tCtrl+N", Cmd::New),
                    cmd("開く…\tCtrl+O", Cmd::Open),
                    self.recent_menu(),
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
                    Item::Cmd {
                        label: "元に戻す\tCtrl+Z".into(),
                        cmd: Cmd::Undo,
                        checked: false,
                        enabled: !d.undo.is_empty(),
                    },
                    Item::Cmd {
                        label: "やり直し\tCtrl+Y".into(),
                        cmd: Cmd::Redo,
                        checked: false,
                        enabled: !d.redo.is_empty(),
                    },
                    Item::Sep,
                    cmd("切り取り\tCtrl+X", Cmd::Cut),
                    cmd("コピー\tCtrl+C", Cmd::Copy),
                    cmd("貼り付け\tCtrl+V", Cmd::Paste),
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
                    Item::Sep,
                    cmd("コメントの切り替え\tCtrl+/", Cmd::Comment),
                    cmd("インデントを増やす\tCtrl+]", Cmd::IndentMore),
                    cmd("インデントを減らす\tCtrl+[", Cmd::IndentLess),
                    cmd("外部コマンドでフィルター…", Cmd::ExtFilter),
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
                            Item::Cmd {
                                label: "矩形選択: Alt を押しながらドラッグ".into(),
                                cmd: Cmd::Noop,
                                checked: false,
                                enabled: false,
                            },
                            Item::Cmd {
                                label: "複数カーソル: Ctrl+クリック".into(),
                                cmd: Cmd::Noop,
                                checked: false,
                                enabled: false,
                            },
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
                    cmd("フォルダ内を検索…\tCtrl+Shift+F", Cmd::FindInFiles),
                ],
            ),
            Item::Sub(
                "表示".into(),
                vec![
                    Item::Sub("折り返し".into(), self.wrap_menu()),
                    Item::Cmd {
                        label: "アウトライン".into(),
                        cmd: Cmd::ToggleOutline,
                        checked: self.outline.open,
                        enabled: true,
                    },
                    cmd("コマンドパレット	Ctrl+Shift+P", Cmd::Palette),
                    cmd("クイックオープン\tCtrl+P", Cmd::QuickOpen),
                    cmd("指定行へ移動…\tCtrl+G", Cmd::GotoLine),
                    cmd("閉じたタブを開く\tCtrl+Shift+T", Cmd::ReopenClosed),
                    cmd("見出し・関数へ移動	Ctrl+Shift+O", Cmd::OutlineJump),
                    cmd("サイドバー\tCtrl+B", Cmd::ToggleSidebar),
                    Item::Cmd {
                        label: "空白・改行を表示\tCtrl+Shift+M".into(),
                        cmd: Cmd::ToggleMarks,
                        checked: self.show_marks,
                        enabled: true,
                    },
                    Item::Cmd {
                        label: "ミニマップを表示".into(),
                        cmd: Cmd::ToggleMinimap,
                        checked: self.settings.minimap,
                        enabled: true,
                    },
                    cmd("設定…\tCtrl+,", Cmd::OpenSettings),
                    Item::Sep,
                    cmd("配色テーマ…\tCtrl+Shift+Y", Cmd::ToggleTheme),
                    cmd("フォント…", Cmd::FontPanel),
                    cmd("Markdown 閲覧ビュー\tCtrl+Shift+V", Cmd::MdView),
                    Item::Cmd {
                        label: "CSV / TSV 表ビュー".into(),
                        cmd: Cmd::CsvView,
                        checked: self.csv_active(),
                        enabled: true,
                    },
                    Item::Cmd {
                        label: "末尾追従 (tail) モード".into(),
                        cmd: Cmd::ToggleTail,
                        checked: self.doc().tail.is_some(),
                        enabled: self.doc().path.is_some(),
                    },
                    Item::Sep,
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
                        enabled: self.split.mode != crate::split::SplitMode::Off,
                    },
                    Item::Cmd {
                        label: "同期スクロール".into(),
                        cmd: Cmd::SplitSyncScroll,
                        checked: self.split.sync_scroll,
                        enabled: self.split.mode != crate::split::SplitMode::Off,
                    },
                    Item::Cmd {
                        label: "分割ペインのフォーカスを切り替え\tF6".into(),
                        cmd: Cmd::SplitFocusToggle,
                        checked: false,
                        enabled: self.split.mode != crate::split::SplitMode::Off,
                    },
                    cmd("別のファイルと差分比較…", Cmd::CompareFile),
                    Item::Sub(
                        "別のタブと差分比較".into(),
                        if self.docs.len() <= 1 {
                            vec![Item::Cmd {
                                label: "(他のタブがありません)".into(),
                                cmd: Cmd::Noop,
                                checked: false,
                                enabled: false,
                            }]
                        } else {
                            self.docs
                                .iter()
                                .enumerate()
                                .filter(|(i, _)| *i != self.active)
                                .take(20)
                                .map(|(i, d)| {
                                    cmd(&d.title().replace('&', "&&"), Cmd::CompareTab(i as u8))
                                })
                                .collect()
                        },
                    ),
                    Item::Sep,
                    cmd("キーボードショートカット…", Cmd::Shortcuts),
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
                    cmd("SobaPad について", Cmd::About),
                ],
            ),
        ]
    }

    /// メニュー・ショートカット共通のコマンド実行
    pub fn exec(&mut self, c: Cmd) {
        let mutates_text = matches!(
            c,
            Cmd::Undo
                | Cmd::Redo
                | Cmd::Cut
                | Cmd::Paste
                | Cmd::DupDown
                | Cmd::DupUp
                | Cmd::DelLine
                | Cmd::MoveUp
                | Cmd::MoveDown
                | Cmd::Join
                | Cmd::SortAsc
                | Cmd::SortDesc
                | Cmd::Reverse
                | Cmd::Unique
                | Cmd::RemoveBlank
                | Cmd::TrimTrailing
                | Cmd::Upper
                | Cmd::Lower
                | Cmd::Conv(_)
                | Cmd::Comment
                | Cmd::IndentMore
                | Cmd::IndentLess
        );
        if mutates_text && self.reject_if_readonly() {
            return;
        }
        if mutates_text {
            self.keymacro.record(crate::keymacro::MacroStep::Cmd(c));
        }
        match c {
            Cmd::New => self.new_tab(),
            Cmd::Open => self.open_dialog(),
            Cmd::Save => {
                self.save(false);
            }
            Cmd::SaveAs => {
                self.save(true);
            }
            Cmd::CloseTab => {
                self.close_tab(self.active);
            }
            Cmd::ReopenClosed => self.reopen_closed_tab(None),
            Cmd::ReopenClosedAt(i) => self.reopen_closed_tab(Some(i as usize)),
            Cmd::QuickOpen => self.open_quick_open(),
            Cmd::GotoLine => self.open_goto_line(),
            Cmd::ZoomIn => self.zoom_by(1.0),
            Cmd::ZoomOut => self.zoom_by(-1.0),
            Cmd::ZoomReset => self.zoom_reset(),
            // 確認付きの終了処理(WM_CLOSE)へ回す
            Cmd::Quit => unsafe {
                let _ = PostMessageW(
                    Some(self.hwnd),
                    WM_CLOSE,
                    Default::default(),
                    Default::default(),
                );
            },
            Cmd::Undo => {
                self.doc_mut().do_undo();
            }
            Cmd::Redo => {
                self.doc_mut().do_redo();
            }
            Cmd::Cut => self.cut(),
            Cmd::Copy => self.copy(),
            Cmd::Paste => self.paste(),
            Cmd::SelectAll => self.doc_mut().select_all(),
            Cmd::ToggleTheme => self.toggle_theme_panel(),
            Cmd::ReopenAs(enc) => self.reopen_as(enc),
            Cmd::SaveEncoding(enc) => self.doc_mut().set_encoding(enc),
            Cmd::ToggleBom => self.doc_mut().toggle_bom(),
            Cmd::SetEol(e) => self.doc_mut().set_line_ending(e),
            Cmd::FindOpen => self.open_find(false),
            Cmd::FindReplace => self.open_find(true),
            Cmd::FindNext => self.find_or_open(true),
            Cmd::FindPrev => self.find_or_open(false),
            Cmd::BookmarkToggle => self.toggle_bookmark(),
            Cmd::BookmarkNext => self.jump_bookmark(true),
            Cmd::BookmarkPrev => self.jump_bookmark(false),
            Cmd::BookmarkClear => self.clear_bookmarks(),
            Cmd::BookmarkMatches => self.bookmark_search_matches(),
            Cmd::BookmarkExtract => self.extract_bookmarked_to_tab(),
            Cmd::BookmarkDelete => self.delete_bookmarked_lines(true),
            Cmd::BookmarkDeleteUnmarked => self.delete_bookmarked_lines(false),
            Cmd::FormatJson => self.run_format(crate::format::FormatKind::JsonPretty),
            Cmd::MinifyJson => self.run_format(crate::format::FormatKind::JsonMinify),
            Cmd::FormatXml => self.run_format(crate::format::FormatKind::XmlPretty),
            Cmd::MinifyXml => self.run_format(crate::format::FormatKind::XmlMinify),
            Cmd::MacroToggleRecord => self.macro_toggle_record(),
            Cmd::MacroPlay => self.macro_play(1),
            Cmd::MacroPlayToEnd => self.macro_play_to_end(),
            Cmd::OpenLinkAtCaret => self.open_link_at_caret(),
            Cmd::Print => self.print_current_doc(),
            Cmd::Fold => self.doc_mut().fold_caret(),
            Cmd::Unfold => self.doc_mut().unfold_caret(),
            Cmd::FoldAll => self.doc_mut().fold_all(),
            Cmd::UnfoldAll => self.doc_mut().unfold_all(),
            Cmd::SetLang(i) => {
                let lang = Lang::MENU.get(i as usize).copied();
                self.doc_mut().set_language(lang);
            }
            Cmd::SelectNext => self.doc_mut().select_next_occurrence(),
            Cmd::SelectMatches => self.doc_mut().select_all_occurrences(),
            Cmd::CursorAbove => self.doc_mut().add_cursors_vertical(true),
            Cmd::CursorBelow => self.doc_mut().add_cursors_vertical(false),
            Cmd::ToggleOutline => self.toggle_outline(),
            Cmd::OutlineJump => self.outline_jump_open(),
            Cmd::DupDown => self.doc_mut().duplicate_lines(true),
            Cmd::DupUp => self.doc_mut().duplicate_lines(false),
            Cmd::DelLine => self.doc_mut().delete_lines(),
            Cmd::MoveUp => self.doc_mut().move_lines(true),
            Cmd::MoveDown => self.doc_mut().move_lines(false),
            Cmd::Join => self.doc_mut().join_lines(),
            Cmd::SortAsc => self.doc_mut().transform_lines(textconv::sort_asc),
            Cmd::SortDesc => self.doc_mut().transform_lines(textconv::sort_desc),
            Cmd::Reverse => self.doc_mut().transform_lines(textconv::reverse),
            Cmd::Unique => self.doc_mut().transform_lines(textconv::unique),
            Cmd::RemoveBlank => self.doc_mut().transform_lines(textconv::remove_blank),
            Cmd::TrimTrailing => self.doc_mut().transform_lines(textconv::trim_trailing),
            Cmd::Upper => self.doc_mut().map_selection(|s| s.to_uppercase()),
            Cmd::Lower => self.doc_mut().map_selection(|s| s.to_lowercase()),
            Cmd::Conv(i) => {
                if let Some((_, f)) = textconv::CONVERSIONS.get(i as usize) {
                    self.doc_mut().convert_selection(*f);
                }
            }
            Cmd::Comment => self.doc_mut().toggle_comment(),
            Cmd::IndentMore => self.doc_mut().indent(true),
            Cmd::IndentLess => self.doc_mut().indent(false),
            Cmd::Palette => self.open_palette(),
            Cmd::OpenRecent(i) => {
                if let Some(p) = self.recent.get(i as usize).cloned() {
                    self.open_path(std::path::Path::new(&p));
                }
            }
            Cmd::ClearRecent => self.clear_recent(),
            Cmd::ToggleSidebar => self.toggle_sidebar(),
            Cmd::ToggleMarks => self.show_marks = !self.show_marks,
            Cmd::SetOpt(r, o) => self.settings_pick(r, o),
            Cmd::OpenSettings => self.open_settings(),
            Cmd::OpenSettingsFile => {
                let _ = sobapad_core::settings::write_settings(&self.data_dir, &self.settings);
                let path = self.data_dir.join("settings.json");
                self.close_settings();
                self.open_path(&path);
            }
            Cmd::History => self.open_history(),
            Cmd::ClearHistory => {
                if crate::dialogs::confirm(
                    self.hwnd,
                    "保存履歴をすべて削除します(元に戻せません)。よろしいですか?",
                ) {
                    let dir = self.data_dir.join("history");
                    match std::fs::remove_dir_all(&dir) {
                        Ok(()) => self.flash("保存履歴を削除しました"),
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                            self.flash("削除する履歴はありません")
                        }
                        Err(e) => self.flash(&format!("削除できませんでした: {e}")),
                    }
                }
            }
            Cmd::FindInFiles => self.open_fif(),
            Cmd::FindInTabs => self.open_fif_tabs(),
            Cmd::FindInCurrent => self.open_fif_current(),
            Cmd::Noop => {}
            Cmd::ToggleTop => self.set_look(Some(!self.settings.always_on_top), None),
            Cmd::SetOpacity(p) => self.set_look(None, Some(p)),
            Cmd::SetWrap(m) => self.set_wrap(m, None),
            Cmd::SetColumn(c) => {
                let mode = self.settings.wrap_mode.clone();
                self.set_wrap(&mode, Some(c));
            }
            Cmd::Status(h) => {
                let x = self.status_more_x;
                self.status_action(h, x)
            }
            Cmd::SetComplete(m) => {
                self.settings.complete_mode = m.to_string();
                let _ = sobapad_core::settings::write_settings(&self.data_dir, &self.settings);
                self.assist = None;
            }
            Cmd::SetBrackets(m) => {
                self.settings.brackets_mode = m.to_string();
                let _ = sobapad_core::settings::write_settings(&self.data_dir, &self.settings);
            }
            Cmd::SetNewDefault => {
                let m = self.doc().meta.clone();
                self.settings.new_encoding = m.encoding.clone();
                self.settings.new_bom = m.bom;
                self.settings.new_line_ending = m.line_ending;
                let _ = sobapad_core::settings::write_settings(&self.data_dir, &self.settings);
                let text = format!(
                    "新規ファイルの既定を {} にしました",
                    describe_meta(&m.encoding, m.bom, m.line_ending)
                );
                self.flash(&text);
            }
            Cmd::CopyStat(i) => {
                if let Some(v) = self.stat_copy.get(i as usize).cloned() {
                    self.set_clipboard(&v);
                    self.flash(&format!("コピーしました: {v}"));
                }
            }
            Cmd::FontPanel => self.toggle_font_panel(),
            Cmd::ExplorerRegister | Cmd::ExplorerUnregister => {
                let on = matches!(c, Cmd::ExplorerRegister);
                let r = if on {
                    sobapad_core::explorer::explorer_register()
                } else {
                    sobapad_core::explorer::explorer_unregister()
                };
                let text = match r {
                    Ok(()) if on => {
                        "右クリックメニューに「SobaPad で開く」を登録しました".to_string()
                    }
                    Ok(()) => "右クリックメニューの登録を解除しました".to_string(),
                    Err(e) => format!("登録を変更できませんでした: {e}"),
                };
                crate::dialogs::info(self.hwnd, "エクスプローラー連携", &text);
            }
            Cmd::AssocRegister => {
                let text = match sobapad_core::explorer::association_register() {
                    Ok(()) => {
                        crate::winlook::notify_assoc_changed();
                        // Windows の「既定のアプリ」の SobaPad のページを開く
                        let _ = std::process::Command::new(sobapad_core::explorer::system_exe(
                            "explorer.exe",
                        ))
                        .arg("ms-settings:defaultapps?registeredAppUser=SobaPad")
                        .spawn();
                        "「既定のアプリ」の一覧に SobaPad を登録しました。\n開いた画面で、SobaPad で開きたい拡張子(.txt など)を選んでください。\n(Windows の仕様で、アプリから既定を変更することはできません)".to_string()
                    }
                    Err(e) => format!("登録できませんでした: {e}"),
                };
                crate::dialogs::info(self.hwnd, "既定のアプリ", &text);
            }
            Cmd::AssocUnregister => {
                let text = match sobapad_core::explorer::association_unregister() {
                    Ok(()) => {
                        crate::winlook::notify_assoc_changed();
                        "既定のアプリの登録を解除しました".to_string()
                    }
                    Err(e) => format!("解除できませんでした: {e}"),
                };
                crate::dialogs::info(self.hwnd, "既定のアプリ", &text);
            }
            Cmd::TabClose(_)
            | Cmd::TabCloseOthers(_)
            | Cmd::TabCloseRight(_)
            | Cmd::TabCopyPath(_)
            | Cmd::TabReveal(_)
            | Cmd::TabDetach(_)
            | Cmd::MdCopy
            | Cmd::MdSelectAll
            | Cmd::MdLinkOpen
            | Cmd::MdLinkCopy => self.ctx_exec(c),
            Cmd::TabGo(i) => self.switch(i as usize),
            Cmd::Shortcuts => self.open_shortcuts(),
            Cmd::MdView => self.toggle_md_view(),
            Cmd::CsvView => self.toggle_csv_view(),
            Cmd::ToggleTail => self.toggle_tail(),
            Cmd::SplitRight => self.set_split(crate::split::SplitMode::Right),
            Cmd::SplitBottom => self.set_split(crate::split::SplitMode::Bottom),
            Cmd::SplitClose => self.set_split(crate::split::SplitMode::Off),
            Cmd::SplitFocusToggle => self.split_toggle_focus(),
            Cmd::SplitSyncScroll => self.split_toggle_sync(),
            Cmd::CompareFile => self.compare_with_file(),
            Cmd::CompareTab(i) => self.compare_with_tab(i as usize),
            Cmd::SetTabSize(n) => {
                self.doc_mut().tab_size = n.clamp(1, 16);
                self.rows_cache.replace(Default::default());
            }
            Cmd::ToggleInsertSpaces => {
                let d = self.doc_mut();
                d.insert_spaces = !d.insert_spaces;
            }
            Cmd::ConvertIndentSpaces => {
                if !self.reject_if_readonly() {
                    self.doc_mut().convert_indent(true);
                    self.flash("インデントをスペースに変換しました");
                }
            }
            Cmd::ConvertIndentTabs => {
                if !self.reject_if_readonly() {
                    self.doc_mut().convert_indent(false);
                    self.flash("インデントをタブに変換しました");
                }
            }
            Cmd::About => crate::dialogs::info(
                self.hwnd,
                "SobaPad について",
                &format!(
                    "SobaPad {}\n\n既存のエディタでは手の届かない「痒い所」に手が届く、コンテンポラリなメモ帳。\nライセンス: GPLv3\n\nキーボードショートカットは、settings.json の shortcuts で変えられます。",
                    env!("CARGO_PKG_VERSION")
                ),
            ),
            Cmd::ToggleRuler => {
                self.settings.ruler = !self.settings.ruler;
                let _ = sobapad_core::settings::write_settings(&self.data_dir, &self.settings);
            }
            Cmd::ToggleMinimap => self.toggle_minimap(),
            Cmd::ExtFilter => self.open_ext_filter(),
            Cmd::ToggleWrap => {
                let m = if self.settings.wrap_mode == "off" {
                    "window"
                } else {
                    "off"
                };
                self.set_wrap(m, None);
            }
        }
        self.reveal();
    }

    /// 指定したエンコーディングでファイルを読み直す(未保存の変更があれば確認)
    fn reopen_as(&mut self, enc: &str) {
        self.reopen_as_str(enc);
    }

    pub(crate) fn reopen_as_str(&mut self, enc: &str) {
        let Some(path) = self.doc().path.clone() else {
            return;
        };
        if self.doc().dirty
            && !dialogs::confirm(self.hwnd, "未保存の変更は失われます。開き直しますか?")
        {
            return;
        }
        match Doc::open(&path, Some(enc)) {
            Ok(d) => {
                self.docs[self.active] = d;
                self.reveal();
            }
            Err(e) => dialogs::error(self.hwnd, &format!("開き直せませんでした: {e}")),
        }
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
