//! 標準ダイアログ(ファイルを開く/名前を付けて保存、保存確認、エラー表示)。

use std::path::PathBuf;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Controls::Dialogs::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

#[derive(Debug, PartialEq, Eq)]
pub enum Answer {
    Save,
    Discard,
    Cancel,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// ファイルの種類の一覧(`\0` 区切り、`\0\0` 終端)。保存時に言語があれば、その種類を先頭(既定の選択)に置く
fn filter_spec(kind: Option<(&str, &str)>) -> String {
    let mut f = String::new();
    if let Some((label, ext)) = kind {
        f.push_str(&format!("{label} (*.{ext})\0*.{ext}\0"));
    }
    f.push_str("すべてのファイル\0*.*\0テキスト (*.txt)\0*.txt\0\0");
    f
}

fn run_dialog(
    hwnd: HWND,
    save: bool,
    initial_name: &str,
    kind: Option<(&str, &str)>,
) -> Option<PathBuf> {
    let mut buf = vec![0u16; 32768];
    let init: Vec<u16> = initial_name.encode_utf16().collect();
    let n = init.len().min(buf.len() - 1);
    buf[..n].copy_from_slice(&init[..n]);
    let filter: Vec<u16> = filter_spec(kind).encode_utf16().collect();
    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: windows::core::PWSTR(buf.as_mut_ptr()),
        nMaxFile: buf.len() as u32,
        nFilterIndex: 1,
        Flags: if save {
            OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST
        } else {
            OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST
        },
        ..Default::default()
    };
    let mut ok = unsafe {
        if save {
            GetSaveFileNameW(&mut ofn)
        } else {
            GetOpenFileNameW(&mut ofn)
        }
    };
    // 初期名がファイル名として不正だと、ダイアログを出さずに失敗する(FNERR_INVALIDFILENAME)。
    // 名前を空にして出し直し、ダイアログが黙って出ないことを防ぐ。
    if !ok.as_bool() && save && unsafe { CommDlgExtendedError() } == FNERR_INVALIDFILENAME {
        buf.fill(0);
        ok = unsafe { GetSaveFileNameW(&mut ofn) };
    }
    if !ok.as_bool() {
        return None;
    }
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(PathBuf::from(String::from_utf16_lossy(&buf[..n])))
}

pub fn open_dialog(hwnd: HWND) -> Option<PathBuf> {
    run_dialog(hwnd, false, "", None)
}

/// 名前を付けて保存。`kind` は (種類の表示名, 拡張子) で、ファイルの種類の既定の選択になる
pub fn save_dialog(hwnd: HWND, initial_name: &str, kind: Option<(&str, &str)>) -> Option<PathBuf> {
    run_dialog(hwnd, true, initial_name, kind)
}

/// 保存ダイアログの初期ファイル名にできるよう、Windows のファイル名に使えない文字を除く。
/// 無題の文書は本文の 1 行目を名前の候補にするため、`:` や `/` などが入りうる。
pub fn safe_file_name(s: &str) -> String {
    let replaced: String = s
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect();
    // 末尾の空白・ピリオドは Windows では使えない
    let out = replaced
        .trim_start()
        .trim_end_matches([' ', '.'])
        .to_string();
    let stem = out
        .split('.')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit());
    if out.is_empty() || reserved {
        format!("_{out}")
    } else {
        out
    }
}

/// 未保存の変更があるときの確認
pub fn ask_save(hwnd: HWND, name: &str) -> Answer {
    let text = wide(&format!("「{name}」への変更を保存しますか?"));
    let r = unsafe {
        MessageBoxW(
            Some(hwnd),
            PCWSTR(text.as_ptr()),
            w!("SobaPad"),
            MB_YESNOCANCEL | MB_ICONWARNING,
        )
    };
    match r {
        IDYES => Answer::Save,
        IDNO => Answer::Discard,
        _ => Answer::Cancel,
    }
}

/// はい/いいえの確認
pub fn confirm(hwnd: HWND, msg: &str) -> bool {
    let text = wide(msg);
    let r = unsafe {
        MessageBoxW(
            Some(hwnd),
            PCWSTR(text.as_ptr()),
            w!("SobaPad"),
            MB_YESNO | MB_ICONQUESTION,
        )
    };
    r == IDYES
}

pub fn error(hwnd: HWND, msg: &str) {
    let text = wide(msg);
    unsafe {
        MessageBoxW(
            Some(hwnd),
            PCWSTR(text.as_ptr()),
            w!("SobaPad"),
            MB_OK | MB_ICONERROR,
        );
    }
}

/// フォルダを選ぶ(標準のフォルダ参照ダイアログ)
pub fn pick_folder(hwnd: HWND) -> Option<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{
        BIF_NEWDIALOGSTYLE, BIF_RETURNONLYFSDIRS, BROWSEINFOW, SHBrowseForFolderW,
        SHGetPathFromIDListW,
    };
    let title = wide("フォルダを選択");
    let bi = BROWSEINFOW {
        hwndOwner: hwnd,
        lpszTitle: PCWSTR(title.as_ptr()),
        ulFlags: BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE,
        ..Default::default()
    };
    unsafe {
        let pidl = SHBrowseForFolderW(&bi);
        if pidl.is_null() {
            return None;
        }
        let mut buf = [0u16; 260];
        let ok = SHGetPathFromIDListW(pidl, &mut buf);
        CoTaskMemFree(Some(pidl as *const _));
        if !ok.as_bool() {
            return None;
        }
        let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(PathBuf::from(String::from_utf16_lossy(&buf[..n])))
    }
}

/// 情報の表示(OK だけ)
pub fn info(hwnd: HWND, title: &str, msg: &str) {
    let (t, text) = (wide(title), wide(msg));
    unsafe {
        MessageBoxW(
            Some(hwnd),
            PCWSTR(text.as_ptr()),
            PCWSTR(t.as_ptr()),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{filter_spec, safe_file_name};

    #[test]
    fn filter_puts_the_language_type_first() {
        assert_eq!(
            filter_spec(Some(("HTML", "html"))),
            "HTML (*.html)\0*.html\0すべてのファイル\0*.*\0テキスト (*.txt)\0*.txt\0\0"
        );
        assert_eq!(
            filter_spec(None),
            "すべてのファイル\0*.*\0テキスト (*.txt)\0*.txt\0\0"
        );
    }

    #[test]
    fn safe_file_name_replaces_characters_windows_rejects() {
        assert_eq!(safe_file_name("メモ: https://x.txt"), "メモ_ https___x.txt");
        assert_eq!(safe_file_name("a<b>c\"d|e?f*g\\h"), "a_b_c_d_e_f_g_h");
        assert_eq!(safe_file_name("  title. . "), "title");
        assert_eq!(safe_file_name("CON.txt"), "_CON.txt");
        assert_eq!(safe_file_name("com1"), "_com1");
        assert_eq!(safe_file_name("..."), "_");
        assert_eq!(safe_file_name("普通の名前.txt"), "普通の名前.txt");
    }
}
