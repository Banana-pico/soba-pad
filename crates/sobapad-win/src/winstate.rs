//! ウィンドウの位置・大きさ・最大化の記憶。終了時に `<データ置き場>/window.json` へ書き、次の起動で戻す。
//! 保存した場所がどのモニターにも掛からない(モニターを外したあとなど)ときは、既定の位置で開く。

use std::path::Path;

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromRect};
use windows::Win32::UI::WindowsAndMessaging::*;

pub struct WinState {
    pub rect: RECT,
    pub maximized: bool,
}

/// JSON の文字列から読む。大きさが極端なものは捨てる
fn parse(text: &str) -> Option<WinState> {
    let v: serde_json::Value = serde_json::from_str(text).ok()?;
    let n = |k: &str| v.get(k).and_then(serde_json::Value::as_i64);
    let (x, y, w, h) = (n("x")?, n("y")?, n("w")?, n("h")?);
    if !(300..=20_000).contains(&w) || !(200..=20_000).contains(&h) {
        return None;
    }
    if x.abs() > 100_000 || y.abs() > 100_000 {
        return None;
    }
    Some(WinState {
        rect: RECT {
            left: x as i32,
            top: y as i32,
            right: (x + w) as i32,
            bottom: (y + h) as i32,
        },
        maximized: v
            .get("maximized")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
    })
}

pub fn load(dir: &Path) -> Option<WinState> {
    let s = parse(&std::fs::read_to_string(dir.join("window.json")).ok()?)?;
    // どれかのモニターに掛かっていること
    let on_screen = unsafe { !MonitorFromRect(&s.rect, MONITOR_DEFAULTTONULL).is_invalid() };
    on_screen.then_some(s)
}

/// 現在の状態を保存する(最大化・最小化中は、元の大きさを残す)
pub fn save(dir: &Path, hwnd: HWND) {
    let mut wp = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    if unsafe { GetWindowPlacement(hwnd, &mut wp) }.is_err() {
        return;
    }
    let r = wp.rcNormalPosition;
    let json = serde_json::json!({
        "x": r.left,
        "y": r.top,
        "w": r.right - r.left,
        "h": r.bottom - r.top,
        "maximized": wp.showCmd == SW_SHOWMAXIMIZED.0 as u32,
    });
    let _ = std::fs::create_dir_all(dir);
    let _ = std::fs::write(dir.join("window.json"), json.to_string());
}

/// 記憶した状態で表示する(なければ既定の位置で表示)
pub fn show(hwnd: HWND, saved: Option<WinState>) {
    unsafe {
        match saved {
            Some(s) => {
                let wp = WINDOWPLACEMENT {
                    length: size_of::<WINDOWPLACEMENT>() as u32,
                    showCmd: if s.maximized {
                        SW_SHOWMAXIMIZED.0 as u32
                    } else {
                        SW_SHOWNORMAL.0 as u32
                    },
                    rcNormalPosition: s.rect,
                    ..Default::default()
                };
                let _ = SetWindowPlacement(hwnd, &wp);
            }
            None => {
                let _ = ShowWindow(hwnd, SW_SHOW);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_state_is_read_and_absurd_values_are_rejected() {
        let s = parse(r#"{"x":-20,"y":40,"w":900,"h":600,"maximized":true}"#).unwrap();
        assert_eq!(
            (s.rect.left, s.rect.top, s.rect.right, s.rect.bottom),
            (-20, 40, 880, 640)
        );
        assert!(s.maximized);
        assert!(parse(r#"{"x":0,"y":0,"w":10,"h":600}"#).is_none());
        assert!(parse(r#"{"x":0,"y":0,"w":900}"#).is_none());
        assert!(parse("not json").is_none());
        assert!(!parse(r#"{"x":0,"y":0,"w":900,"h":600}"#).unwrap().maximized);
    }
}
