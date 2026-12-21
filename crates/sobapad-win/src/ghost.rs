//! タブのドラッグ中に、カーソルに付いて動く小さな札(ゴースト)。
//! 最前面・半透明・マウス操作を通す別ウィンドウなので、本体のウィンドウの外でも見える。

use std::cell::Cell;

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

thread_local! {
    static GHOST: Cell<isize> = const { Cell::new(0) };
    /// (背景, 枠, 文字) = 0xRRGGBB
    static COLORS: Cell<(u32, u32, u32)> = const { Cell::new((0x202020, 0x808080, 0xffffff)) };
    static SCALE: Cell<f32> = const { Cell::new(1.0) };
}

fn colorref(c: u32) -> COLORREF {
    COLORREF(((c & 0xff) << 16) | (c & 0xff00) | ((c >> 16) & 0xff))
}

fn make_font(scale: f32) -> HFONT {
    unsafe {
        CreateFontW(
            -((15.0 * scale) as i32),
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            0,
            w!("Segoe UI"),
        )
    }
}

fn text_of(h: HWND) -> Vec<u16> {
    let mut buf = vec![0u16; 512];
    let n = unsafe { GetWindowTextW(h, &mut buf) } as usize;
    buf.truncate(n);
    buf
}

extern "system" fn ghost_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => unsafe {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            let (bg, border, fg) = COLORS.get();
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let b_bg = CreateSolidBrush(colorref(bg));
            let b_border = CreateSolidBrush(colorref(border));
            FillRect(dc, &rc, b_bg);
            FrameRect(dc, &rc, b_border);
            let font = make_font(SCALE.get());
            let old = SelectObject(dc, font.into());
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, colorref(fg));
            let mut t = text_of(hwnd);
            let _ = DrawTextW(
                dc,
                &mut t,
                &mut rc,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            SelectObject(dc, old);
            let _ = DeleteObject(font.into());
            let _ = DeleteObject(b_bg.into());
            let _ = DeleteObject(b_border.into());
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        },
        WM_ERASEBKGND => LRESULT(1),
        // マウス操作はすべて下のウィンドウへ通す
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

fn ensure() -> HWND {
    let h = GHOST.get();
    if h != 0 {
        return HWND(h as *mut _);
    }
    unsafe {
        let hinst = GetModuleHandleW(PCWSTR::null()).unwrap_or_default();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(ghost_proc),
            hInstance: hinst.into(),
            lpszClassName: w!("SobaPadGhost"),
            ..Default::default()
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
            w!("SobaPadGhost"),
            w!(""),
            WS_POPUP,
            0,
            0,
            10,
            10,
            None,
            None,
            Some(hinst.into()),
            None,
        )
        .unwrap_or_default();
        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 225, LWA_ALPHA);
        GHOST.set(hwnd.0 as isize);
        hwnd
    }
}

/// 札を `text` で、画面上の位置(カーソルの右下)に出す
pub fn show(text: &str, sx: i32, sy: i32, scale: f32, colors: (u32, u32, u32)) {
    COLORS.set(colors);
    SCALE.set(scale);
    let hwnd = ensure();
    if hwnd.0.is_null() {
        return;
    }
    unsafe {
        let u: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let changed = text_of(hwnd) != u[..u.len() - 1];
        if changed {
            let _ = SetWindowTextW(hwnd, PCWSTR(u.as_ptr()));
        }
        let dc = GetDC(Some(hwnd));
        let font = make_font(scale);
        let old = SelectObject(dc, font.into());
        let mut size = SIZE::default();
        let _ = GetTextExtentPoint32W(dc, &u[..u.len() - 1], &mut size);
        SelectObject(dc, old);
        let _ = DeleteObject(font.into());
        ReleaseDC(Some(hwnd), dc);
        let (pw, ph) = (
            size.cx + (20.0 * scale) as i32,
            size.cy + (12.0 * scale) as i32,
        );
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            sx + (16.0 * scale) as i32,
            sy + (20.0 * scale) as i32,
            pw,
            ph,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        if changed {
            let _ = InvalidateRect(Some(hwnd), None, true);
        }
    }
}

pub fn hide() {
    let h = GHOST.get();
    if h != 0 {
        unsafe {
            let _ = ShowWindow(HWND(h as *mut _), SW_HIDE);
        }
    }
}
