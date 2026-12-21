//! 単一インスタンス: 起動済みなら、新しいウィンドウを作らず、開くファイルを既存のウィンドウへ渡す。
//! 同じデータ置き場(設定・セッション)を使うウィンドウどうしだけが対象
//! (`SOBAPAD_DATA_DIR` で隔離したテスト用の起動は、本番のウィンドウに触れない)。

use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, WPARAM,
};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};

/// WM_COPYDATA の識別値("TSZP")
pub const COPY_MAGIC: usize = 0x5453_5A50;
/// WM_COPYDATA の識別値(別のウィンドウから移されたタブ。データは転送用ファイルのパス)
pub const COPY_ADOPT: usize = 0x5453_5A51;
/// 受け取るデータの上限(バイト)
const MAX_BYTES: usize = 1 << 20;

fn key() -> usize {
    key_of(&crate::app::data_dir())
}

fn key_of(dir: &Path) -> usize {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    dir.to_string_lossy().to_lowercase().hash(&mut h);
    h.finish() as usize | 1
}

fn prop() -> PCWSTR {
    w!("SobaPadDataKey")
}

/// 自分のウィンドウに目印を付ける(あとから起動した側・タブの移動先として見つけられるように)。
/// `primary` は、ファイルを開く転送を受ける最初のウィンドウ
pub fn tag(hwnd: HWND, primary: bool) {
    unsafe {
        if primary {
            let _ = SetPropW(
                hwnd,
                w!("SobaPadPrimary"),
                Some(HANDLE(std::ptr::dangling_mut())),
            );
        }
        let _ = SetPropW(
            hwnd,
            prop(),
            Some(HANDLE(std::ptr::without_provenance_mut(key()))),
        );
    }
}

fn find_window() -> Option<HWND> {
    find_window_by(
        w!("SobaPadNative"),
        prop(),
        w!("SobaPadPrimary"),
        key_of(&crate::app::data_dir()),
    )
}

fn find_window_by(class: PCWSTR, key_prop: PCWSTR, primary: PCWSTR, k: usize) -> Option<HWND> {
    let mut prev: Option<HWND> = None;
    unsafe {
        loop {
            let h = FindWindowExW(None, prev, class, PCWSTR::null()).ok()?;
            if GetPropW(h, key_prop).0 as usize == k && !GetPropW(h, primary).0.is_null() {
                return Some(h);
            }
            prev = Some(h);
        }
    }
}

/// 起動済みのウィンドウへ `paths` を渡せたら true(この起動は、そのまま終えてよい)。
/// 設定で無効のとき・自分が最初の起動のときは false
pub fn forward(paths: &[PathBuf]) -> bool {
    if !sobapad_core::settings::read_settings(&crate::app::data_dir()).single_instance {
        return false;
    }
    let name = HSTRING::from(format!("Local\\SobaPad-{:x}", key()));
    let first = unsafe {
        // ハンドルは閉じない(最初の起動の間、持ち続ける)
        match CreateMutexW(None, false, &name) {
            Ok(_) => GetLastError() != ERROR_ALREADY_EXISTS,
            Err(_) => return false,
        }
    };
    if first {
        return false;
    }
    // 先に起動した側が、ウィンドウを作り終えるまで少し待つ
    let mut target = None;
    for _ in 0..100 {
        target = find_window();
        if target.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let Some(h) = target else {
        return false;
    };
    let joined = paths
        .iter()
        .map(|p: &PathBuf| absolute(p).to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("\n");
    let u: Vec<u16> = joined.encode_utf16().collect();
    let cds = COPYDATASTRUCT {
        dwData: COPY_MAGIC,
        cbData: (u.len() * 2) as u32,
        lpData: u.as_ptr() as *mut _,
    };
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        let mut res = 0usize;
        let ok = SendMessageTimeoutW(
            h,
            WM_COPYDATA,
            WPARAM(0),
            LPARAM(&cds as *const _ as isize),
            SMTO_ABORTIFHUNG,
            15000,
            Some(&mut res),
        );
        ok.0 != 0
    }
}

fn absolute(p: &Path) -> PathBuf {
    std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf())
}

/// 画面上の位置にあるウィンドウが、同じデータの置き場を使う SobaPad のウィンドウならそれ(最上位)を返す
pub fn peer_at(x: i32, y: i32) -> Option<HWND> {
    use windows::Win32::Foundation::POINT;
    unsafe {
        let h = WindowFromPoint(POINT { x, y });
        if h.0.is_null() {
            return None;
        }
        let root = GetAncestor(h, GA_ROOT);
        let mut cls = [0u16; 32];
        let n = GetClassNameW(root, &mut cls) as usize;
        if String::from_utf16_lossy(&cls[..n]) != "SobaPadNative"
            || GetPropW(root, prop()).0 as usize != key()
        {
            return None;
        }
        Some(root)
    }
}

/// 移すタブの転送用ファイルを相手のウィンドウへ知らせる。相手が受け取れたら true
pub fn send_adopt(target: HWND, file: &Path) -> bool {
    let u: Vec<u16> = file.to_string_lossy().encode_utf16().collect();
    let cds = COPYDATASTRUCT {
        dwData: COPY_ADOPT,
        cbData: (u.len() * 2) as u32,
        lpData: u.as_ptr() as *mut _,
    };
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        let mut res = 0usize;
        SendMessageTimeoutW(
            target,
            WM_COPYDATA,
            WPARAM(0),
            LPARAM(&cds as *const _ as isize),
            SMTO_ABORTIFHUNG,
            15000,
            Some(&mut res),
        )
        .0 != 0
    }
}

/// 受け取った内容
pub enum Incoming {
    Paths(Vec<PathBuf>),
    Adopt(PathBuf),
}

/// WM_COPYDATA を受けたとき: 渡されたファイルを開いて、ウィンドウを手前に出す
pub fn receive(hwnd: HWND, lp: LPARAM) -> Option<Incoming> {
    let cds = unsafe { (lp.0 as *const COPYDATASTRUCT).as_ref()? };
    if (cds.dwData != COPY_MAGIC && cds.dwData != COPY_ADOPT)
        || cds.lpData.is_null()
        || cds.cbData as usize > MAX_BYTES
        || cds.cbData % 2 != 0
    {
        return None;
    }
    let u =
        unsafe { std::slice::from_raw_parts(cds.lpData as *const u16, cds.cbData as usize / 2) };
    let s = String::from_utf16_lossy(u);
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
    }
    if cds.dwData == COPY_ADOPT {
        return Some(Incoming::Adopt(PathBuf::from(s)));
    }
    Some(Incoming::Paths(
        s.split('\n')
            .filter(|x| !x.is_empty())
            .map(PathBuf::from)
            .collect(),
    ))
}
