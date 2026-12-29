//! ショートカットのカスタマイズ。settings.json の `shortcuts`(コマンド ID → "Ctrl+Shift+K" 形式)を、
//! ネイティブ版のコマンドに割り当てる。現行版と同じ ID と表記を使う。再割り当てした ID の初期キーは無効になる。

use crate::menu::Cmd;

/// (コマンド ID, 表示名, 初期キー(空なら割り当てなし), コマンド)。ネイティブ版で実行できるものだけ
const TABLE: &[(&str, &str, &str, Cmd)] = &[
    ("file.new", "新規", "Ctrl+N", Cmd::New),
    ("file.open", "開く…", "Ctrl+O", Cmd::Open),
    ("file.save", "保存", "Ctrl+S", Cmd::Save),
    (
        "file.saveAs",
        "名前を付けて保存…",
        "Ctrl+Shift+S",
        Cmd::SaveAs,
    ),
    ("tab.close", "タブを閉じる", "Ctrl+W", Cmd::CloseTab),
    (
        "tab.reopenClosed",
        "閉じたタブを開く",
        "Ctrl+Shift+T",
        Cmd::ReopenClosed,
    ),
    (
        "nav.quickOpen",
        "クイックオープン",
        "Ctrl+P",
        Cmd::QuickOpen,
    ),
    ("nav.gotoLine", "指定行へ移動", "Ctrl+G", Cmd::GotoLine),
    (
        "bookmark.toggle",
        "ブックマークの切り替え",
        "Ctrl+F2",
        Cmd::BookmarkToggle,
    ),
    (
        "bookmark.next",
        "次のブックマークへ移動",
        "F2",
        Cmd::BookmarkNext,
    ),
    (
        "bookmark.prev",
        "前のブックマークへ移動",
        "Shift+F2",
        Cmd::BookmarkPrev,
    ),
    (
        "bookmark.matches",
        "検索一致行をすべてブックマーク",
        "",
        Cmd::BookmarkMatches,
    ),
    (
        "bookmark.extract",
        "ブックマーク行を新しいタブへ抽出",
        "",
        Cmd::BookmarkExtract,
    ),
    ("view.zoomIn", "拡大 (フォント +1)", "", Cmd::ZoomIn),
    ("view.zoomOut", "縮小 (フォント -1)", "", Cmd::ZoomOut),
    ("view.zoomReset", "ズームをリセット", "", Cmd::ZoomReset),
    (
        "find.inFiles",
        "フォルダ内を検索",
        "Ctrl+Shift+H",
        Cmd::FindInFiles,
    ),
    (
        "palette.commands",
        "コマンドパレットを開く",
        "Ctrl+Shift+P",
        Cmd::Palette,
    ),
    (
        "outline.jump",
        "見出し・関数へ移動",
        "Ctrl+Shift+O",
        Cmd::OutlineJump,
    ),
    (
        "outline.toggle",
        "アウトラインパネルの表示切り替え",
        "",
        Cmd::ToggleOutline,
    ),
    (
        "view.marks",
        "空白・改行の表示切り替え",
        "Ctrl+Shift+M",
        Cmd::ToggleMarks,
    ),
    ("view.wrap", "折り返しの切り替え", "Alt+Z", Cmd::ToggleWrap),
    ("view.ruler", "桁ガイドの表示切り替え", "", Cmd::ToggleRuler),
    (
        "view.minimap",
        "ミニマップの表示切り替え",
        "",
        Cmd::ToggleMinimap,
    ),
    (
        "view.markdown",
        "Markdown の編集ビューと閲覧ビューの切り替え",
        "Ctrl+Shift+V",
        Cmd::MdView,
    ),
    ("view.csv", "CSV / TSV 表ビューの切り替え", "", Cmd::CsvView),
    (
        "view.tail",
        "末尾追従 (tail) モードの切り替え",
        "",
        Cmd::ToggleTail,
    ),
    ("view.splitRight", "画面を左右に分割", "", Cmd::SplitRight),
    ("view.splitBottom", "画面を上下に分割", "", Cmd::SplitBottom),
    ("view.splitClose", "画面の分割を解除", "", Cmd::SplitClose),
    (
        "view.splitFocus",
        "分割ペインのフォーカスを切り替え",
        "F6",
        Cmd::SplitFocusToggle,
    ),
    (
        "view.splitSync",
        "分割ペインの同期スクロールを切り替え",
        "",
        Cmd::SplitSyncScroll,
    ),
    (
        "file.compare",
        "別のファイルと差分比較",
        "",
        Cmd::CompareFile,
    ),
    ("find.open", "検索・置換を開く", "Ctrl+F", Cmd::FindOpen),
    ("find.replace", "置換を開く", "Ctrl+H", Cmd::FindReplace),
    ("find.next", "次を検索", "F3", Cmd::FindNext),
    ("find.prev", "前を検索", "Shift+F3", Cmd::FindPrev),
    ("find.inTabs", "開いている全タブを検索", "", Cmd::FindInTabs),
    ("edit.duplicateUp", "行を上に複製", "", Cmd::DupUp),
    ("edit.deleteLine", "行を削除", "Ctrl+Shift+K", Cmd::DelLine),
    ("edit.moveUp", "行を上へ移動", "Alt+Up", Cmd::MoveUp),
    ("edit.moveDown", "行を下へ移動", "Alt+Down", Cmd::MoveDown),
    (
        "edit.sortAsc",
        "行を昇順に並べ替え(自然順)",
        "",
        Cmd::SortAsc,
    ),
    (
        "edit.sortDesc",
        "行を降順に並べ替え(自然順)",
        "",
        Cmd::SortDesc,
    ),
    ("edit.reverse", "行の順序を逆にする", "", Cmd::Reverse),
    ("edit.unique", "重複行を削除", "", Cmd::Unique),
    ("edit.removeBlank", "空行を削除", "", Cmd::RemoveBlank),
    (
        "edit.extFilter",
        "外部コマンドでフィルター",
        "",
        Cmd::ExtFilter,
    ),
    (
        "edit.trimTrailing",
        "行末の空白を削除",
        "",
        Cmd::TrimTrailing,
    ),
    ("edit.upper", "大文字にする", "", Cmd::Upper),
    ("edit.lower", "小文字にする", "", Cmd::Lower),
    ("format.json", "JSON を整形", "", Cmd::FormatJson),
    ("format.jsonMinify", "JSON を圧縮", "", Cmd::MinifyJson),
    ("format.xml", "XML を整形", "", Cmd::FormatXml),
    ("format.xmlMinify", "XML を圧縮", "", Cmd::MinifyXml),
    (
        "macro.record",
        "キーマクロの記録開始 / 終了",
        "Ctrl+Shift+R",
        Cmd::MacroToggleRecord,
    ),
    (
        "macro.play",
        "キーマクロを再生",
        "Ctrl+Shift+E",
        Cmd::MacroPlay,
    ),
    (
        "macro.playToEnd",
        "キーマクロを末尾まで繰り返し再生",
        "",
        Cmd::MacroPlayToEnd,
    ),
    ("file.print", "印刷…", "", Cmd::Print),
    (
        "nav.openLink",
        "カーソル下の URL・ファイルを開く",
        "",
        Cmd::OpenLinkAtCaret,
    ),
    ("edit.comment", "コメントの切り替え", "Ctrl+/", Cmd::Comment),
    ("edit.indentMore", "インデントを増やす", "", Cmd::IndentMore),
    ("edit.indentLess", "インデントを減らす", "", Cmd::IndentLess),
    (
        "edit.indentSpaces",
        "インデントをスペースに変換",
        "",
        Cmd::ConvertIndentSpaces,
    ),
    (
        "edit.indentTabs",
        "インデントをタブに変換",
        "",
        Cmd::ConvertIndentTabs,
    ),
    (
        "edit.selectNext",
        "次の同じ語も選択に追加",
        "Ctrl+D",
        Cmd::SelectNext,
    ),
    (
        "edit.selectMatches",
        "同じ語をすべて選択",
        "Ctrl+Shift+L",
        Cmd::SelectMatches,
    ),
    ("fold.fold", "現在の行を折りたたむ", "", Cmd::Fold),
    ("fold.unfold", "現在の行の折りたたみを解除", "", Cmd::Unfold),
    ("fold.foldAll", "すべて折りたたむ", "", Cmd::FoldAll),
    (
        "fold.unfoldAll",
        "すべての折りたたみを解除",
        "",
        Cmd::UnfoldAll,
    ),
    (
        "bookmark.clear",
        "ブックマークをすべて解除",
        "",
        Cmd::BookmarkClear,
    ),
    (
        "bookmark.delete",
        "ブックマーク行を削除",
        "",
        Cmd::BookmarkDelete,
    ),
    (
        "bookmark.deleteUnmarked",
        "ブックマーク以外の行を削除",
        "",
        Cmd::BookmarkDeleteUnmarked,
    ),
    ("theme.open", "配色テーマ", "Ctrl+Shift+Y", Cmd::ToggleTheme),
    ("font.open", "フォント", "", Cmd::FontPanel),
    (
        "window.top",
        "常に手前に表示の切り替え",
        "Ctrl+Shift+Q",
        Cmd::ToggleTop,
    ),
    ("settings.open", "設定", "Ctrl+,", Cmd::OpenSettings),
    (
        "sidebar.toggle",
        "サイドバーの表示切り替え",
        "Ctrl+B",
        Cmd::ToggleSidebar,
    ),
    ("history.open", "保存履歴", "", Cmd::History),
    (
        "edit.duplicateDown",
        "行を下に複製",
        "Ctrl+Shift+D",
        Cmd::DupDown,
    ),
    ("edit.joinLines", "行を連結", "Ctrl+J", Cmd::Join),
    (
        "edit.cursorAbove",
        "上にカーソルを追加",
        "Ctrl+Alt+Up",
        Cmd::CursorAbove,
    ),
    (
        "edit.cursorBelow",
        "下にカーソルを追加",
        "Ctrl+Alt+Down",
        Cmd::CursorBelow,
    ),
    (
        "shortcuts.open",
        "キーボードショートカットの設定",
        "",
        Cmd::Shortcuts,
    ),
    ("app.about", "SobaPad について", "", Cmd::About),
    ("app.quit", "終了", "", Cmd::Quit),
];

/// 割り当てできない(エディタの基本操作として固定している)キー
const RESERVED: [&str; 7] = [
    "Ctrl+C",
    "Ctrl+V",
    "Ctrl+X",
    "Ctrl+Z",
    "Ctrl+Y",
    "Ctrl+A",
    "Ctrl+Shift+Z",
];

/// 設定画面に並べるコマンド(ID, 表示名)
pub fn commands() -> impl Iterator<Item = (&'static str, &'static str)> {
    TABLE.iter().map(|(id, title, _, _)| (*id, *title))
}

pub fn default_of(id: &str) -> &'static str {
    TABLE
        .iter()
        .find(|(i, ..)| *i == id)
        .map_or("", |(_, _, d, _)| *d)
}

/// 利用者の上書きを反映した、そのコマンドの今のキー(割り当てなしは空)。不正な上書きは初期値に戻す
pub fn effective(shortcuts: &std::collections::BTreeMap<String, String>, id: &str) -> String {
    match shortcuts.get(id) {
        Some(v) if v.is_empty() => String::new(),
        Some(v) => normalize(v)
            .filter(|c| validate(c).is_ok())
            .unwrap_or_else(|| default_of(id).to_string()),
        None => default_of(id).to_string(),
    }
}

/// そのキーを今使っているコマンド ID
pub fn holder(
    shortcuts: &std::collections::BTreeMap<String, String>,
    chord: &str,
) -> Option<&'static str> {
    TABLE
        .iter()
        .map(|(id, ..)| *id)
        .find(|id| effective(shortcuts, id) == chord)
}

/// 割り当てとして使えるか。使えないなら理由
pub fn validate(chord: &str) -> Result<(), &'static str> {
    let norm = normalize(chord).ok_or("キーの表記を解釈できません")?;
    let parts: Vec<&str> = norm.split('+').collect();
    let key = parts[parts.len() - 1];
    let is_f = key
        .strip_prefix('F')
        .is_some_and(|n| n.parse::<u8>().is_ok_and(|n| (1..=24).contains(&n)));
    if !parts.iter().any(|m| matches!(*m, "Ctrl" | "Alt")) && !is_f {
        return Err(
            "Ctrl か Alt を含めてください(文字キー単独だと、その文字を入力できなくなります)",
        );
    }
    if RESERVED.contains(&norm.as_str()) {
        return Err("コピー・貼り付け・取り消しなどの基本操作として予約されています");
    }
    Ok(())
}

/// そのコマンドの今のキー(メニューやパレットの表示用)。ショートカットの対象外のコマンドは None
pub fn key_for(shortcuts: &std::collections::BTreeMap<String, String>, cmd: Cmd) -> Option<String> {
    TABLE
        .iter()
        .find(|(_, _, _, c)| *c == cmd)
        .map(|(id, ..)| effective(shortcuts, id))
}

/// 割り当てを書き込む。初期値と同じなら上書きを消す。`chord` が空なら「割り当てなし」
pub fn set(shortcuts: &mut std::collections::BTreeMap<String, String>, id: &str, chord: &str) {
    if chord == default_of(id) {
        shortcuts.remove(id);
    } else {
        shortcuts.insert(id.to_string(), chord.to_string());
    }
}

/// 仮想キーコードのキー名(対応外は None)
fn key_name(vk: u16) -> Option<String> {
    Some(match vk {
        0x30..=0x39 | 0x41..=0x5A => char::from(vk as u8).to_string(),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        0x25 => "Left".into(),
        0x26 => "Up".into(),
        0x27 => "Right".into(),
        0x28 => "Down".into(),
        0x21 => "PageUp".into(),
        0x22 => "PageDown".into(),
        0x0D => "Enter".into(),
        0x20 => "Space".into(),
        0x09 => "Tab".into(),
        0xBC => ",".into(),
        0xBE => ".".into(),
        0xBF => "/".into(),
        _ => return None,
    })
}

/// 押されたキーの表記("Ctrl+Alt+Shift+キー")
pub fn chord(vk: u16, ctrl: bool, alt: bool, shift: bool) -> Option<String> {
    let mut s = String::new();
    for (on, m) in [(ctrl, "Ctrl+"), (alt, "Alt+"), (shift, "Shift+")] {
        if on {
            s += m;
        }
    }
    Some(s + &key_name(vk)?)
}

/// ユーザーが書いた表記を比較用に整える(大小文字・修飾キーの順を吸収)
pub fn normalize(text: &str) -> Option<String> {
    let (mut ctrl, mut alt, mut shift) = (false, false, false);
    let mut key = None;
    for p in text.split('+').map(str::trim) {
        match p.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => ctrl = true,
            "alt" => alt = true,
            "shift" => shift = true,
            "" => {
                // "Ctrl++" のような書き方は未対応
                return None;
            }
            _ if key.is_none() => key = Some(p.to_string()),
            _ => return None,
        }
    }
    let k = key?;
    let k = if k.chars().count() == 1 {
        k.to_ascii_uppercase()
    } else {
        k
    };
    let mut s = String::new();
    for (on, m) in [(ctrl, "Ctrl+"), (alt, "Alt+"), (shift, "Shift+")] {
        if on {
            s += m;
        }
    }
    Some(s + &k)
}

/// 設定の上書きを考慮して、押されたキーに割り当てられたコマンドを返す。
/// 上書きが無い ID の初期キーは対象外(従来のキー処理に任せる)。再割り当て済みの初期キーは Swallow。
pub enum Hit {
    Run(Cmd),
    Swallow,
}

pub fn lookup(
    shortcuts: &std::collections::BTreeMap<String, String>,
    pressed: &str,
) -> Option<Hit> {
    for (id, _, _, cmd) in TABLE {
        if let Some(c) = shortcuts.get(*id).and_then(|v| normalize(v))
            && c == pressed
        {
            return Some(Hit::Run(*cmd));
        }
    }
    for (id, _, default, _) in TABLE {
        if *default == pressed
            && shortcuts
                .get(*id)
                .is_some_and(|v| normalize(v).as_deref() != Some(pressed))
        {
            return Some(Hit::Swallow);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn assigning_validates_and_unbinding_frees_the_default() {
        assert!(validate("Ctrl+Alt+K").is_ok() && validate("F6").is_ok());
        assert!(validate("K").is_err() && validate("Ctrl+C").is_err());
        let mut m = BTreeMap::new();
        set(&mut m, "file.save", "Ctrl+Alt+K");
        assert_eq!(effective(&m, "file.save"), "Ctrl+Alt+K");
        assert_eq!(holder(&m, "Ctrl+Alt+K"), Some("file.save"));
        assert_eq!(holder(&m, "Ctrl+S"), None);
        set(&mut m, "file.save", "Ctrl+S"); // 初期値に戻すと上書きは消える
        assert!(m.is_empty());
        set(&mut m, "file.new", ""); // 割り当てなし
        assert_eq!(effective(&m, "file.new"), "");
        assert_eq!(m["file.new"], "");
        set(&mut m, "font.open", ""); // 初期値が空なら上書きは要らない
        assert!(!m.contains_key("font.open"));
    }

    #[test]
    fn chords_are_formatted_and_normalized() {
        assert_eq!(
            chord(0x53, true, false, true).as_deref(),
            Some("Ctrl+Shift+S")
        );
        assert_eq!(normalize("shift+ctrl+k").as_deref(), Some("Ctrl+Shift+K"));
        assert_eq!(normalize("Ctrl+"), None);
    }

    #[test]
    fn rebinding_runs_the_new_key_and_frees_the_default() {
        let mut m = BTreeMap::new();
        m.insert("file.save".to_string(), "ctrl+alt+k".to_string());
        assert!(matches!(
            lookup(&m, "Ctrl+Alt+K"),
            Some(Hit::Run(Cmd::Save))
        ));
        assert!(matches!(lookup(&m, "Ctrl+S"), Some(Hit::Swallow)));
        assert!(lookup(&m, "Ctrl+O").is_none());
    }
}
