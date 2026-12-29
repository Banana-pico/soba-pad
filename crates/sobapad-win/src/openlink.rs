//! 編集ビューでの URL・ファイルパス開き(Alt+Enter / Ctrl+クリック / パレット)。
//! URL は http/https のみ、パスは実在確認のうえテキストならタブで開き、:行:桁 に対応。
//! バイナリ・実行ファイルは実行せずエクスプローラーで表示のみ、UNC パスは拒否する。

use std::path::{Path, PathBuf};

use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::PCWSTR;

use crate::app::App;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkTarget {
    Url(String),
    Path {
        raw: String,
        line: Option<usize>,
        col: Option<usize>,
    },
}

fn is_token_char(c: char) -> bool {
    !c.is_whitespace()
        && !matches!(
            c,
            '"' | '\'' | '<' | '>' | '[' | ']' | '(' | ')' | '`' | '「' | '」' | '（' | '）'
        )
}

/// 行内の桁位置 `col`(文字単位)にある URL またはパスを抽出する
pub fn extract_target_at(line: &str, col: usize) -> Option<LinkTarget> {
    let chars: Vec<char> = line.chars().collect();
    if chars.is_empty() {
        return None;
    }
    let idx = col.min(chars.len().saturating_sub(1));
    if !is_token_char(chars[idx]) {
        return None;
    }
    let mut start = idx;
    while start > 0 && is_token_char(chars[start - 1]) {
        start -= 1;
    }
    let mut end = idx + 1;
    while end < chars.len() && is_token_char(chars[end]) {
        end += 1;
    }
    let mut tok: String = chars[start..end].iter().collect();
    // 末尾の句読点やカンマを落とす
    while tok.ends_with(['.', ',', ';', '。', '、']) {
        tok.pop();
    }
    if tok.starts_with("http://") || tok.starts_with("https://") {
        return Some(LinkTarget::Url(tok));
    }
    // UNC パスは拒否(NTLM 資格情報漏洩防止)
    if tok.starts_with(r"\\") || tok.starts_with("//") {
        return None;
    }
    // :line または :line:col を分離(Windows ドライブの C:\ の : は残す)
    let (path_part, line_no, col_no) = split_line_col(&tok);
    let looks_path = (path_part.len() >= 3
        && path_part.as_bytes()[0].is_ascii_alphabetic()
        && path_part.as_bytes()[1] == b':'
        && matches!(path_part.as_bytes()[2], b'\\' | b'/'))
        || path_part.starts_with("./")
        || path_part.starts_with("../")
        || path_part.starts_with(".\\")
        || path_part.starts_with("..\\");
    if looks_path {
        Some(LinkTarget::Path {
            raw: path_part.to_string(),
            line: line_no,
            col: col_no,
        })
    } else {
        None
    }
}

fn split_line_col(s: &str) -> (&str, Option<usize>, Option<usize>) {
    // 末尾から :数字 を最大 2 個はがす(先頭のドライブレター C: は残す)
    let min_prefix = if s.len() >= 2 && s.as_bytes()[1] == b':' {
        2
    } else {
        0
    };
    let rest = &s[min_prefix..];
    let parts: Vec<&str> = rest.rsplitn(3, ':').collect();
    if parts.len() == 3
        && let (Ok(col), Ok(line)) = (parts[0].parse::<usize>(), parts[1].parse::<usize>())
    {
        let cut = s.len() - parts[0].len() - parts[1].len() - 2;
        return (&s[..cut], Some(line), Some(col));
    }
    if parts.len() >= 2
        && let Ok(line) = parts[0].parse::<usize>()
    {
        let cut = s.len() - parts[0].len() - 1;
        return (&s[..cut], Some(line), None);
    }
    (s, None, None)
}

fn open_url(url: &str) {
    let op: Vec<u16> = "open\0".encode_utf16().collect();
    let target: Vec<u16> = url.encode_utf16().chain(Some(0)).collect();
    unsafe {
        let _ = ShellExecuteW(
            None,
            PCWSTR(op.as_ptr()),
            PCWSTR(target.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

fn reveal_in_explorer(path: &Path) {
    let sys = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let explorer = sys.join("explorer.exe");
    let mut cmd = std::process::Command::new(explorer);
    if path.is_dir() {
        cmd.arg(path);
    } else {
        cmd.arg(format!("/select,{}", path.display()));
    }
    let _ = cmd.spawn();
}

impl App {
    /// 指定文字位置 `pos` にある URL またはファイルパスを開く。開けたら true。
    pub fn try_open_link_at(&mut self, pos: usize) -> bool {
        let (line_idx, col) = self.doc().pos_to_lc(pos);
        let text = crate::search::line_text(&self.doc().rope, line_idx);
        let Some(target) = extract_target_at(&text, col) else {
            return false;
        };
        match target {
            LinkTarget::Url(url) => {
                open_url(&url);
                self.flash(&format!("URL を開きました: {url}"));
                true
            }
            LinkTarget::Path { raw, line, col } => {
                let p = Path::new(&raw);
                let resolved = if p.is_absolute() {
                    p.to_path_buf()
                } else if let Some(base) = self.doc().path.as_deref().and_then(Path::parent) {
                    base.join(p)
                } else {
                    return false;
                };
                if !resolved.exists() {
                    return false;
                }
                if resolved.is_dir() {
                    reveal_in_explorer(&resolved);
                    return true;
                }
                // バイナリらしいファイルは実行せずエクスプローラーで選択表示のみ
                if let Ok(mut f) = std::fs::File::open(&resolved) {
                    use std::io::Read;
                    let mut head = [0u8; 4096];
                    let n = f.read(&mut head).unwrap_or(0);
                    if sobapad_core::file::looks_binary(&head[..n]) {
                        reveal_in_explorer(&resolved);
                        self.flash("バイナリファイルのためエクスプローラーで表示しました");
                        return true;
                    }
                }
                self.open_path(&resolved);
                if let Some(l) = line {
                    let l0 = l.saturating_sub(1);
                    let c0 = col.unwrap_or(1).saturating_sub(1);
                    self.goto_line_col(l0, c0);
                }
                true
            }
        }
    }

    pub fn open_link_at_caret(&mut self) {
        let pos = self.doc().caret;
        if !self.try_open_link_at(pos) {
            self.flash("カーソル位置に開ける URL または実在するファイルパスがありません");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_urls_and_rejects_unc() {
        assert_eq!(
            extract_target_at("参照: https://example.com/docs/a.html です", 10),
            Some(LinkTarget::Url("https://example.com/docs/a.html".into()))
        );
        assert_eq!(extract_target_at(r"\\server\share\secret.txt", 5), None);
    }

    #[test]
    fn extracts_windows_and_relative_paths_with_line_col() {
        assert_eq!(
            extract_target_at(r"at C:\work\src\main.rs:42:5 failed", 10),
            Some(LinkTarget::Path {
                raw: r"C:\work\src\main.rs".into(),
                line: Some(42),
                col: Some(5),
            })
        );
        assert_eq!(
            extract_target_at("see ./notes/todo.md:12", 8),
            Some(LinkTarget::Path {
                raw: "./notes/todo.md".into(),
                line: Some(12),
                col: None,
            })
        );
    }
}
