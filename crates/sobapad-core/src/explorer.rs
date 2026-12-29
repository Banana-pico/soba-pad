//! エクスプローラー連携: 右クリックメニューに「SobaPad で開く」を登録・解除する。
//!
//! 変更するのは現在のユーザーの領域(HKCU\Software\Classes)だけで、管理者権限は要らない。
//! 利用者が設定画面から明示的に実行したときだけ書き換え、解除ですべて元に戻る。
//! Windows 11 では「その他のオプションを確認」の中(従来のメニュー)に出る。

use std::path::PathBuf;
use std::process::Command;

use crate::file::FileError;

/// 登録するキー(すべてのファイル、フォルダの右クリック)
const KEYS: [&str; 2] = [
    r"HKCU\Software\Classes\*\shell\SobaPad",
    r"HKCU\Software\Classes\Directory\shell\SobaPad",
];
const LABEL: &str = "SobaPad で開く";

/// `reg add` の引数の組(キーごと: 表示名・アイコン・コマンド)。実際には実行せず、組み立てだけをテストできるようにしてある
pub fn registration_commands(exe: &str) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    for key in KEYS {
        let add = |sub: &str, name: Option<&str>, data: &str| {
            let mut a = vec!["add".to_string(), format!("{key}{sub}")];
            match name {
                Some(n) => a.extend(["/v".into(), n.to_string()]),
                None => a.push("/ve".into()),
            }
            a.extend(["/d".into(), data.to_string(), "/f".into()]);
            a
        };
        out.push(add("", None, LABEL));
        out.push(add("", Some("Icon"), &format!("\"{exe}\",0")));
        // %1 を引用符で囲み、空白を含むパスでも 1 つの引数として渡す。フォルダは %1 がフォルダ自身
        out.push(add(r"\command", None, &format!("\"{exe}\" \"%1\"")));
    }
    out
}

/// Windows 標準のプログラムの絶対パス(`%SystemRoot%` 配下)。実行ファイルのフォルダなどに置かれた
/// 同名のプログラムを、検索パスの順序で呼んでしまわないために使う。
pub fn system_exe(rel: &str) -> PathBuf {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    PathBuf::from(root).join(rel)
}

fn reg(args: &[String]) -> Result<bool, FileError> {
    let out = Command::new(system_exe("System32\\reg.exe"))
        .args(args)
        .output()?;
    Ok(out.status.success())
}

fn current_exe() -> Result<String, FileError> {
    Ok(std::env::current_exe()?.to_string_lossy().into_owned())
}

/// 右クリックメニューに登録済みか
pub fn explorer_status() -> bool {
    reg(&["query".to_string(), KEYS[0].to_string()]).unwrap_or(false)
}

pub fn explorer_register() -> Result<(), FileError> {
    let exe = current_exe()?;
    for args in registration_commands(&exe) {
        if !reg(&args)? {
            // 途中で失敗したら、中途半端に残さないよう取り除く
            let _ = explorer_unregister();
            return Err(FileError::Io(std::io::Error::other(
                "レジストリへの登録に失敗しました",
            )));
        }
    }
    Ok(())
}

pub fn explorer_unregister() -> Result<(), FileError> {
    for key in KEYS {
        // キーが無い場合の失敗は無視してよい(すでに解除済み)
        let _ = reg(&["delete".to_string(), key.to_string(), "/f".to_string()]);
    }
    Ok(())
}

// ---- 既定のアプリ(関連付け) ----
// 「既定のアプリ」の一覧と「プログラムから開く」に SobaPad を出すための登録。
// Windows の仕様で、アプリが既定そのものを書き換えることはできない(拡張子ごとに利用者が選ぶ)。
// 書き換えるのは HKCU だけで、解除ですべて取り除く。

/// 登録する拡張子(テキスト系)
const EXTS: &[&str] = &[
    ".txt",
    ".md",
    ".markdown",
    ".log",
    ".json",
    ".jsonc",
    ".xml",
    ".yaml",
    ".yml",
    ".toml",
    ".ini",
    ".cfg",
    ".conf",
    ".csv",
    ".tsv",
    ".js",
    ".mjs",
    ".ts",
    ".tsx",
    ".jsx",
    ".py",
    ".rs",
    ".c",
    ".h",
    ".cpp",
    ".ino",
    ".html",
    ".htm",
    ".css",
    ".sh",
    ".bat",
    ".ps1",
    ".sql",
];
const PROGID: &str = "SobaPad.Document";
const APP_EXE: &str = "sobapad.exe";
const HKCU: &str = r"HKEY_CURRENT_USER\Software";

/// .reg ファイルの文字列値のエスケープ
fn esc(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// 関連付けの登録(`register`)または解除用の .reg の本文。実際には書き込まず、組み立てだけをテストできる
pub fn association_reg(exe: &str, register: bool) -> String {
    let cmd = esc(&format!("\"{exe}\" \"%1\""));
    let mut o = String::from("Windows Registry Editor Version 5.00\r\n\r\n");
    let mut add = |line: &str| {
        o.push_str(line);
        o.push_str("\r\n");
    };
    if register {
        add(&format!("[{HKCU}\\Classes\\{PROGID}]"));
        add("@=\"テキスト文書 (SobaPad)\"");
        add(&format!("[{HKCU}\\Classes\\{PROGID}\\DefaultIcon]"));
        add(&format!("@=\"{}\"", esc(&format!("\"{exe}\",0"))));
        add(&format!(
            "[{HKCU}\\Classes\\{PROGID}\\shell\\open\\command]"
        ));
        add(&format!("@=\"{cmd}\""));
        add(&format!("[{HKCU}\\Classes\\Applications\\{APP_EXE}]"));
        add("\"FriendlyAppName\"=\"SobaPad\"");
        add(&format!(
            "[{HKCU}\\Classes\\Applications\\{APP_EXE}\\shell\\open\\command]"
        ));
        add(&format!("@=\"{cmd}\""));
        add(&format!(
            "[{HKCU}\\Classes\\Applications\\{APP_EXE}\\SupportedTypes]"
        ));
        for e in EXTS {
            add(&format!("\"{e}\"=\"\""));
        }
        add(&format!("[{HKCU}\\SobaPad\\Capabilities]"));
        add("\"ApplicationName\"=\"SobaPad\"");
        add("\"ApplicationDescription\"=\"痒い所に手が届く、コンテンポラリなメモ帳\"");
        add(&format!(
            "[{HKCU}\\SobaPad\\Capabilities\\FileAssociations]"
        ));
        for e in EXTS {
            add(&format!("\"{e}\"=\"{PROGID}\""));
        }
        add(&format!("[{HKCU}\\RegisteredApplications]"));
        add("\"SobaPad\"=\"Software\\\\SobaPad\\\\Capabilities\"");
        for e in EXTS {
            add(&format!("[{HKCU}\\Classes\\{e}\\OpenWithProgids]"));
            add(&format!("\"{PROGID}\"=hex(0):"));
        }
    } else {
        add(&format!("[-{HKCU}\\Classes\\{PROGID}]"));
        add(&format!("[-{HKCU}\\Classes\\Applications\\{APP_EXE}]"));
        add(&format!("[-{HKCU}\\SobaPad\\Capabilities]"));
        add(&format!("[{HKCU}\\RegisteredApplications]"));
        add("\"SobaPad\"=-");
        for e in EXTS {
            add(&format!("[{HKCU}\\Classes\\{e}\\OpenWithProgids]"));
            add(&format!("\"{PROGID}\"=-"));
        }
    }
    o
}

/// .reg を UTF-16 の一時ファイルに書いて `reg import` する
fn import(text: &str) -> Result<(), FileError> {
    // 一時ファイルは、予測できない名前で、既存のものを辿らず新規に作る
    let mut path = PathBuf::new();
    let mut file = None;
    for n in 0..16u32 {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        path = std::env::temp_dir().join(format!(
            "sobapad-assoc-{}-{nanos:x}-{n}.reg",
            std::process::id()
        ));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(f) => {
                file = Some(f);
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    let mut file =
        file.ok_or_else(|| FileError::Io(std::io::Error::other("一時ファイルを作れません")))?;
    let mut bytes = vec![0xFF, 0xFE];
    bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    std::io::Write::write_all(&mut file, &bytes)?;
    drop(file);
    let ok = reg(&["import".to_string(), path.to_string_lossy().into_owned()]);
    let _ = std::fs::remove_file(&path);
    if ok? {
        Ok(())
    } else {
        Err(FileError::Io(std::io::Error::other(
            "レジストリへの登録に失敗しました",
        )))
    }
}

/// 「既定のアプリ」の一覧と「プログラムから開く」に登録する
pub fn association_register() -> Result<(), FileError> {
    import(&association_reg(&current_exe()?, true))
}

pub fn association_unregister() -> Result<(), FileError> {
    import(&association_reg(&current_exe()?, false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn association_touches_only_hkcu_and_quotes_the_command() {
        let exe = r"C:\Users\a b\SobaPad\sobapad.exe";
        let on = association_reg(exe, true);
        assert!(!on.contains("HKEY_LOCAL_MACHINE") && !on.contains("HKEY_CLASSES_ROOT"));
        assert!(on.contains(r#"@="\"C:\\Users\\a b\\SobaPad\\sobapad.exe\" \"%1\"""#));
        assert!(on.contains(r"[HKEY_CURRENT_USER\Software\Classes\.txt\OpenWithProgids]"));
        let off = association_reg(exe, false);
        assert!(off.contains(r"[-HKEY_CURRENT_USER\Software\Classes\SobaPad.Document]"));
        assert!(off.contains("\"SobaPad\"=-"));
        assert!(!off.contains("[HKEY_CURRENT_USER\\Software\\Classes\\SobaPad.Document\\shell"));
    }

    #[test]
    fn registers_only_under_hkcu_for_files_and_folders() {
        let cmds = registration_commands(r"C:\Program Files\SobaPad\sobapad.exe");
        assert_eq!(cmds.len(), 6);
        for c in &cmds {
            assert!(c[1].starts_with(r"HKCU\Software\Classes\"), "{c:?}");
            assert!(c.contains(&"/f".to_string()));
        }
        assert!(cmds.iter().any(|c| c[1].contains(r"\*\shell\")));
        assert!(cmds.iter().any(|c| c[1].contains(r"\Directory\shell\")));
    }

    #[test]
    fn command_quotes_the_exe_and_the_argument() {
        let cmds = registration_commands(r"C:\Program Files\T\t.exe");
        let command = cmds.iter().find(|c| c[1].ends_with(r"\command")).unwrap();
        let data = &command[command.iter().position(|x| x == "/d").unwrap() + 1];
        assert_eq!(data, "\"C:\\Program Files\\T\\t.exe\" \"%1\"");
    }

    /// 実機確認用: `cargo test explorer_roundtrip -- --ignored --nocapture`
    /// 実際に HKCU へ登録 → 内容を確認 → 解除して、元に戻ることを確かめる
    #[test]
    #[ignore]
    fn explorer_roundtrip() {
        assert!(!explorer_status(), "前提: 登録されていない");
        explorer_register().unwrap();
        assert!(explorer_status());
        let q = Command::new(system_exe("System32\\reg.exe"))
            .args([
                "query",
                r"HKCU\Software\Classes\*\shell\SobaPad\command",
                "/ve",
            ])
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&q.stdout).to_string();
        println!("{text}");
        assert!(text.contains("%1"), "コマンドに %1 が入っている: {text}");
        explorer_unregister().unwrap();
        assert!(!explorer_status(), "解除後は残らない");
        let dir = Command::new(system_exe("System32\\reg.exe"))
            .args(["query", r"HKCU\Software\Classes\Directory\shell\SobaPad"])
            .output()
            .unwrap();
        assert!(!dir.status.success(), "フォルダ側も残らない");
    }
}

#[cfg(test)]
mod assoc_roundtrip {
    use super::*;

    /// 実機確認用: `cargo test association_roundtrip -- --ignored --nocapture`(HKCU に一時的に書き、すぐ解除する)
    #[test]
    #[ignore]
    fn association_roundtrip() {
        let q = |k: &str| reg(&["query".to_string(), k.to_string()]).unwrap();
        association_register().unwrap();
        assert!(q(
            r"HKCU\Software\Classes\SobaPad.Document\shell\open\command"
        ));
        assert!(q(r"HKCU\Software\SobaPad\Capabilities\FileAssociations"));
        assert!(q(r"HKCU\Software\Classes\.txt\OpenWithProgids"));
        association_unregister().unwrap();
        assert!(!q(r"HKCU\Software\Classes\SobaPad.Document"));
        assert!(!q(r"HKCU\Software\SobaPad\Capabilities"));
    }
}
