//! 外部コマンドフィルター。
//! 選択範囲(なければ文書全体)を標準入力で任意の外部コマンドへ渡し、
//! 標準出力(UTF-8)で 1 回の Undo として置換する。

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::app::App;

/// 外部コマンド実行の既定タイムアウト
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);
/// 標準出力の最大バイト数(16 MB)
pub const MAX_OUTPUT_BYTES: usize = 16 * 1024 * 1024;
/// 標準エラーの読み取り上限(64 KB)
const MAX_STDERR_BYTES: usize = 64 * 1024;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn cmd_exe_path() -> PathBuf {
    if let Some(root) = std::env::var_os("SystemRoot") {
        let p = PathBuf::from(root).join("System32").join("cmd.exe");
        if p.is_file() {
            return p;
        }
    }
    PathBuf::from(r"C:\Windows\System32\cmd.exe")
}

/// 改行を内部表現の LF へ揃える
fn normalize_lf(s: &str) -> String {
    if !s.contains('\r') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push('\n');
        } else {
            out.push(c);
        }
    }
    out
}

fn read_capped<R: Read>(mut r: R, limit: usize) -> Result<(Vec<u8>, bool), String> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match r.read(&mut chunk) {
            Ok(0) => return Ok((buf, false)),
            Ok(n) => {
                if buf.len() + n > limit {
                    return Ok((buf, true));
                }
                buf.extend_from_slice(&chunk[..n]);
            }
            Err(e) => return Err(format!("読み取りに失敗しました: {e}")),
        }
    }
}

fn kill_process_tree(pid: u32) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut tk = Command::new("taskkill");
        tk.args(["/F", "/T", "/PID", &pid.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW);
        let _ = tk.status();
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
    }
}

/// 外部コマンドを `cmd.exe /C <command>` で実行し、標準入力から標準出力へ変換する。
pub fn run_command_filter(
    command: &str,
    input: &str,
    timeout: Duration,
    max_bytes: usize,
) -> Result<String, String> {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return Err("コマンドが空です".into());
    }

    let mut cmd = Command::new(cmd_exe_path());
    cmd.args(["/C", trimmed])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("コマンドを起動できませんでした: {e}"))?;

    let stdin_data = input.as_bytes().to_vec();
    let stdin_handle = child.stdin.take().map(|mut stdin| {
        std::thread::spawn(move || {
            let _ = stdin.write_all(&stdin_data);
            let _ = stdin.flush();
        })
    });

    let stdout_handle = child
        .stdout
        .take()
        .map(|stdout| std::thread::spawn(move || read_capped(stdout, max_bytes)));
    let stderr_handle = child
        .stderr
        .take()
        .map(|stderr| std::thread::spawn(move || read_capped(stderr, MAX_STDERR_BYTES)));

    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if start.elapsed() >= timeout {
                    kill_process_tree(child.id());
                    let _ = child.kill();
                    let _ = child.wait();
                    if let Some(h) = stdin_handle {
                        let _ = h.join();
                    }
                    if let Some(h) = stdout_handle {
                        let _ = h.join();
                    }
                    if let Some(h) = stderr_handle {
                        let _ = h.join();
                    }
                    return Err(format!(
                        "タイムアウト({} 秒)のため中断しました",
                        timeout.as_secs().max(1)
                    ));
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("プロセス待機に失敗しました: {e}"));
            }
        }
    };

    if let Some(h) = stdin_handle {
        let _ = h.join();
    }
    let (stdout_bytes, stdout_overflow) = match stdout_handle {
        Some(h) => h
            .join()
            .map_err(|_| "標準出力の読み取りスレッドが異常終了しました".to_string())??,
        None => (Vec::new(), false),
    };
    let (stderr_bytes, _) = match stderr_handle {
        Some(h) => h
            .join()
            .map_err(|_| "標準エラーの読み取りスレッドが異常終了しました".to_string())??,
        None => (Vec::new(), false),
    };

    if !status.success() {
        let err_text = String::from_utf8_lossy(&stderr_bytes);
        let first_line = err_text
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("");
        let code = status
            .code()
            .map(|c| c.to_string())
            .unwrap_or_else(|| "不明".into());
        return if first_line.is_empty() {
            Err(format!("終了コード {code}"))
        } else {
            Err(format!("終了コード {code}: {first_line}"))
        };
    }

    if stdout_overflow {
        return Err(format!(
            "出力が上限({} MB)を超えたため中止しました",
            (max_bytes / (1024 * 1024)).max(1)
        ));
    }

    let text = String::from_utf8(stdout_bytes)
        .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
    Ok(normalize_lf(&text))
}

impl App {
    /// 外部コマンドフィルターを実行して選択範囲(なければ全体)を置換する
    pub fn run_ext_filter(&mut self, command: &str) {
        if self.reject_if_readonly() {
            return;
        }
        let (a, b) = self.doc().sel();
        let (start, end, is_sel) = if b > a {
            (a, b, true)
        } else {
            (0, self.doc().len_chars(), false)
        };
        let src = self.doc().rope.slice(start..end).to_string();
        match run_command_filter(command, &src, DEFAULT_TIMEOUT, MAX_OUTPUT_BYTES) {
            Ok(out) => {
                if out == src {
                    self.flash("外部コマンドの出力に変化はありませんでした");
                } else {
                    self.doc_mut().apply(start, end - start, &out, true);
                    self.reveal();
                    if is_sel {
                        self.flash("選択範囲を外部コマンドの出力で置換しました");
                    } else {
                        self.flash("文書全体を外部コマンドの出力で置換しました");
                    }
                }
            }
            Err(e) => self.flash(&format!("外部コマンド失敗: {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_transforms_stdin_to_stdout_and_normalizes_lf() {
        let out = run_command_filter(
            "findstr keep",
            "keep 1\nskip 2\nkeep 3\n",
            Duration::from_secs(5),
            1024 * 1024,
        )
        .expect("findstr should succeed");
        assert_eq!(out, "keep 1\nkeep 3\n");
    }

    #[test]
    fn filter_reports_nonzero_exit() {
        let err = run_command_filter("exit /b 3", "hello", Duration::from_secs(5), 1024)
            .expect_err("non-zero exit should fail");
        assert!(err.contains('3'), "unexpected error: {err}");
    }

    #[test]
    fn filter_enforces_output_limit() {
        let err = run_command_filter("echo 12345678901234567890", "", Duration::from_secs(5), 8)
            .expect_err("oversized output should fail");
        assert!(err.contains("上限"), "unexpected error: {err}");
    }

    #[test]
    fn filter_enforces_timeout() {
        let err = run_command_filter(
            "ping -n 5 127.0.0.1 >nul",
            "",
            Duration::from_millis(200),
            1024,
        )
        .expect_err("slow command should time out");
        assert!(err.contains("タイムアウト"), "unexpected error: {err}");
    }
}
