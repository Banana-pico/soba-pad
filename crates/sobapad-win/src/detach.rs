//! タブを新しいウィンドウへ移す。
//! 移す側は、タブの内容(未保存の本文を含む)を転送用のファイルに書き、`--new-window --adopt <ファイル>` で
//! 新しいプロセスを起動する。新しい側は読み込んだあと、転送用のファイルを消す。
//! 移す側は、そのファイルが消えたのを見てから元のタブを閉じる(渡せなかったときは、元のタブを残す)。
//! 新しいウィンドウ(secondary)は、セッションの保存・復元をしない(セッションは最初のウィンドウのもの)。

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use sobapad_core::file::stamp_of;
use sobapad_core::session::SessionTab;

use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetWindowRect};

use crate::app::App;
use crate::doc::Doc;

/// ドラッグ中のタブを、いま離したときの結果
#[derive(Clone, Copy, PartialEq)]
pub enum DragMode {
    /// タブバーの上: 並べ替え
    Reorder,
    /// 自分のウィンドウの中(タブバー以外): 何も起きない
    Inside,
    /// 別の SobaPad のウィンドウの上: そこへ移す
    Move(windows::Win32::Foundation::HWND),
    /// ウィンドウの外: 新しいウィンドウへ切り出す
    Detach,
    /// ウィンドウの外だが、タブが 1 つだけなので何も起きない
    Blocked,
}

/// 移す側が、相手の読み込みを待つ時間
const WAIT: Duration = Duration::from_secs(15);

/// 転送中のタブ(文書 ID, 転送用ファイル, 開始時刻)
pub type Pending = (u32, PathBuf, Instant);

fn transfer_dir(data: &Path) -> PathBuf {
    data.join("transfer")
}

/// 起動引数から `--adopt <ファイル>` を取り出す
pub fn adopt_arg(args: &[std::ffi::OsString]) -> Option<PathBuf> {
    let i = args.iter().position(|a| a == "--adopt")?;
    args.get(i + 1).map(PathBuf::from)
}

/// 転送用ファイルから文書を作る。読み込めたら、ファイルを消す(相手への受領の合図)
pub fn adopt(file: &Path) -> Option<Doc> {
    // 転送用のフォルダの中のファイルだけを受け付ける(任意のファイルを消されないように)
    let dir = transfer_dir(&crate::app::data_dir()).canonicalize().ok()?;
    if file.canonicalize().ok()?.parent()? != dir {
        return None;
    }
    let json = std::fs::read(file).ok()?;
    let t: SessionTab = serde_json::from_slice(&json).ok()?;
    let path = t.path.as_ref().map(PathBuf::from);
    let txt = file.with_extension("txt");
    let doc = if t.dirty || path.is_none() {
        let b = std::fs::read(&txt).ok()?;
        let stamp = path.as_deref().and_then(stamp_of);
        let mut d = Doc::with_text(
            &String::from_utf8_lossy(&b),
            path.clone(),
            t.meta.clone(),
            stamp,
        );
        d.dirty = t.dirty;
        d
    } else {
        let p = path.as_ref()?;
        Doc::open(p, Some(&t.meta.encoding))
            .or_else(|_| Doc::open(p, None))
            .ok()?
    };
    let mut doc = doc;
    doc.caret = t.cursor.min(doc.len_chars());
    doc.anchor = doc.caret;
    let _ = std::fs::remove_file(&txt);
    let _ = std::fs::remove_file(file);
    Some(doc)
}

impl App {
    /// タブ `i` の内容を転送用ファイルに書く(受領の合図になる .json のパスを返す)
    fn write_transfer(&mut self, i: usize) -> Option<PathBuf> {
        if self.detach.is_some() {
            self.flash("前のタブを移している途中です");
            return None;
        }
        let d = self.docs.get(i)?;
        let dir = transfer_dir(&self.data_dir);
        if std::fs::create_dir_all(&dir).is_err() {
            self.flash("タブを移せませんでした");
            return None;
        }
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |t| t.as_nanos());
        let json = dir.join(format!("{}-{nonce}.json", d.id));
        let tab = SessionTab {
            id: d.id,
            path: d.path.as_ref().map(|p| p.to_string_lossy().into_owned()),
            meta: d.meta.clone(),
            dirty: d.dirty,
            cursor: d.caret,
        };
        // 本文を先に書き、受領の合図になる .json を最後に書く
        let ok = std::fs::write(json.with_extension("txt"), d.rope.to_string().as_bytes()).is_ok()
            && serde_json::to_vec(&tab).is_ok_and(|b| std::fs::write(&json, b).is_ok());
        if !ok {
            self.discard_transfer(&json);
            self.flash("タブを移せませんでした");
            return None;
        }
        self.detach_close = false;
        self.detach = Some((d.id, json.clone(), Instant::now()));
        Some(json)
    }

    fn discard_transfer(&mut self, json: &Path) {
        let _ = std::fs::remove_file(json.with_extension("txt"));
        let _ = std::fs::remove_file(json);
        self.detach = None;
    }

    /// タブ `i` を新しいウィンドウへ移す(完了は `detach_tick` が見届ける)。`at` は新しいウィンドウの左上(画面座標)
    pub fn detach_tab(&mut self, i: usize, at: Option<(i32, i32)>) {
        let Some(json) = self.write_transfer(i) else {
            return;
        };
        let spawned = std::env::current_exe().is_ok_and(|e| {
            let mut c = std::process::Command::new(e);
            c.arg("--new-window").arg("--adopt").arg(&json);
            if let Some((x, y)) = at {
                c.arg("--at").arg(format!("{x},{y}"));
            }
            c.spawn().is_ok()
        });
        if !spawned {
            self.discard_transfer(&json);
            self.flash("タブを移せませんでした");
        }
    }

    /// タブ `i` を、同じ SobaPad の別のウィンドウへ移す
    pub fn send_tab(&mut self, i: usize, target: windows::Win32::Foundation::HWND) {
        let Some(json) = self.write_transfer(i) else {
            return;
        };
        if !crate::single::send_adopt(target, &json) {
            self.discard_transfer(&json);
            self.flash("別のウィンドウに渡せませんでした");
        } else {
            self.detach_close = self.docs.len() == 1;
        }
    }

    /// 別のウィンドウから移されてきたタブを開く
    pub fn adopt_tab(&mut self, file: &Path) {
        if let Some(d) = adopt(file) {
            self.docs.push(d);
            self.switch(self.docs.len() - 1);
            self.reveal();
        }
    }

    // ---- タブのドラッグ ----

    /// タブの上でボタンを押した: ドラッグの開始を記録する
    pub fn tab_drag_begin(&mut self, x: f32, y: f32) {
        if let crate::hover::Hover::Tab(i) = self.hover_at(x, y)
            && let Some(d) = self.docs.get(i)
        {
            self.tab_drag = Some((d.id, x, false));
            unsafe {
                windows::Win32::UI::Input::KeyboardAndMouse::SetCapture(self.hwnd);
            }
        }
    }

    /// ドラッグ中のタブを、いま離したときの結果
    fn drag_mode(&self) -> DragMode {
        use windows::Win32::Foundation::{POINT, RECT};
        let mut pt = POINT::default();
        let mut rc = RECT::default();
        unsafe {
            let _ = GetCursorPos(&mut pt);
            let _ = GetWindowRect(self.hwnd, &mut rc);
        }
        if let Some(t) = crate::single::peer_at(pt.x, pt.y)
            && t != self.hwnd
        {
            return DragMode::Move(t);
        }
        let inside = pt.x >= rc.left && pt.x < rc.right && pt.y >= rc.top && pt.y < rc.bottom;
        if !inside {
            return if self.docs.len() > 1 {
                DragMode::Detach
            } else {
                DragMode::Blocked
            };
        }
        let (x, y) = self.mouse;
        if x >= 0.0 && x < self.client_width() && y >= 0.0 && y < self.g.top_px {
            DragMode::Reorder
        } else {
            DragMode::Inside
        }
    }

    /// ドラッグ中のカーソルの形: Some(true)=移動 / Some(false)=何も起きない / None=通常どおり
    pub fn drag_cursor(&self) -> Option<bool> {
        if !self.tab_drag.is_some_and(|d| d.2) {
            return None;
        }
        match self.drag_mode() {
            DragMode::Move(_) | DragMode::Detach => Some(true),
            DragMode::Blocked | DragMode::Inside => Some(false),
            DragMode::Reorder => None,
        }
    }

    /// カーソルに付く札を、いま離したときの結果に合わせて出す
    fn update_ghost(&self, id: u32, mode: DragMode) {
        use windows::Win32::Foundation::POINT;
        let Some(d) = self.docs.iter().find(|d| d.id == id) else {
            return;
        };
        let title = d.title();
        let text = match mode {
            DragMode::Reorder => {
                crate::ghost::hide();
                return;
            }
            DragMode::Inside => title,
            DragMode::Move(_) => format!("「{title}」をこのウィンドウへ移動"),
            DragMode::Detach => format!("「{title}」を新しいウィンドウへ切り出す"),
            DragMode::Blocked => "タブが 1 つだけなので切り出せません".to_string(),
        };
        let mut pt = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut pt);
        }
        let p = self.pal_now();
        crate::ghost::show(
            &text,
            pt.x,
            pt.y,
            self.g.scale,
            (p.surface, p.accent, p.text),
        );
    }

    /// ドラッグの取り消し(Esc)
    pub fn tab_drag_cancel(&mut self) {
        if self.tab_drag.take().is_some() {
            crate::ghost::hide();
            unsafe {
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
            }
            self.invalidate();
        }
    }

    /// ドラッグ中のマウス移動: 同じタブバーの上では並べ替え、それ以外は離したときの結果を札で示す
    pub fn tab_drag_move(&mut self, x: f32, _y: f32) {
        let Some((id, sx, moved)) = self.tab_drag else {
            return;
        };
        if !moved && (x - sx).abs() < 6.0 * self.g.scale {
            return;
        }
        self.tab_drag = Some((id, sx, true));
        let mode = self.drag_mode();
        self.update_ghost(id, mode);
        if mode != DragMode::Reorder {
            return;
        }
        let (Some(from), Some(to)) = (
            self.docs.iter().position(|d| d.id == id),
            self.tab_layout().iter().position(|b| x >= b.x0 && x < b.x1),
        ) else {
            return;
        };
        if from != to {
            let d = self.docs.remove(from);
            self.docs.insert(to, d);
            self.active = to;
            self.invalidate();
        }
    }

    /// ボタンを離した: 別のウィンドウの上なら、そこへ移す。ウィンドウの外なら、新しいウィンドウへ切り出す
    pub fn tab_drag_end(&mut self) {
        let Some((id, _, moved)) = self.tab_drag else {
            return;
        };
        let mode = self.drag_mode();
        self.tab_drag = None;
        crate::ghost::hide();
        if !moved {
            return;
        }
        let Some(i) = self.docs.iter().position(|d| d.id == id) else {
            return;
        };
        match mode {
            DragMode::Move(t) => self.send_tab(i, t),
            DragMode::Detach => {
                let mut pt = windows::Win32::Foundation::POINT::default();
                unsafe {
                    let _ = GetCursorPos(&mut pt);
                }
                let s = self.g.scale;
                self.detach_tab(
                    i,
                    Some((pt.x - (80.0 * s) as i32, pt.y - (20.0 * s) as i32)),
                );
            }
            _ => {}
        }
    }

    /// タイマーから呼ぶ: 相手が読み込んだら元のタブを閉じる。待ちきれなければ、元のタブを残す
    pub fn detach_tick(&mut self) {
        let Some((id, file, at)) = self.detach.clone() else {
            return;
        };
        if !file.exists() {
            self.detach = None;
            let close = std::mem::take(&mut self.detach_close) && self.docs.len() == 1;
            if let Some(i) = self.docs.iter().position(|d| d.id == id) {
                self.docs.remove(i);
                if self.docs.is_empty() {
                    self.new_tab();
                }
                self.active = self.active.min(self.docs.len() - 1);
                self.reveal();
                if close {
                    // 最後のタブを別のウィンドウへ移したので、空になったこのウィンドウを閉じる
                    unsafe {
                        let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                            Some(self.hwnd),
                            windows::Win32::UI::WindowsAndMessaging::WM_CLOSE,
                            windows::Win32::Foundation::WPARAM(0),
                            windows::Win32::Foundation::LPARAM(0),
                        );
                    }
                }
            }
        } else if at.elapsed() > WAIT {
            self.detach = None;
            let _ = std::fs::remove_file(file.with_extension("txt"));
            let _ = std::fs::remove_file(&file);
            self.flash("新しいウィンドウに渡せなかったため、タブはそのままにしました");
        }
    }
}
