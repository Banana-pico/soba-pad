//! SobaPad ネイティブ版(WebView 非依存)。ウィンドウとメッセージ処理。
#![windows_subsystem = "windows"]

mod app;
mod banner;
mod bookmark;
mod closed;
mod cmd_exec;
mod compare_ui;
mod complete;
mod csvview;
mod ctxmenu;
mod detach;
mod dialogs;
mod diff;
mod doc;
mod edit;
mod extfilter;
mod field;
mod fif;
mod find;
mod fold;
mod font_ui;
mod format;
mod gfx;
mod ghost;
mod history_ui;
mod hover;
mod keymacro;
mod lang;
mod layout;
mod marks;
mod mdparse;
mod mdview;
mod menu;
mod minimap;
mod multi;
mod openlink;
mod outline;
mod pair;
mod palette;
mod panel;
mod print;
mod render;
mod search;
mod session;
mod settings_ui;
mod shortcut;
mod shortcut_ui;
mod sidebar;
mod single;
mod sniff;
mod split;
mod stats;
mod statusbar;
mod syntax;
mod tabbar;
mod textconv;
mod theme;
mod theme_ui;
mod uia;
mod user_lang;
mod vscroll;

use std::cell::RefCell;
use std::path::PathBuf;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, PAINTSTRUCT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::Ime::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, VK_SHIFT, VK_Z,
};
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

mod winlook;
mod winstate;

use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};

use app::App;
use hover::{CursorKind, Hover};
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_CONTROL, VK_MENU};

/// WM_MOUSELEAVE(Win32::UI::Controls にあるが、そのためだけに機能を足さない)
const WM_MOUSELEAVE: u32 = 0x02A3;

thread_local! { static APP: RefCell<Option<App>> = const { RefCell::new(None) }; }

/// ダイアログ表示中の再入(WM_PAINT など)では借用できないので、その場合は何もしない
pub(crate) fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f)))
}

fn with<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    with_app(f)
}

fn xy(lp: LPARAM) -> (i32, i32) {
    (
        (lp.0 & 0xFFFF) as i16 as i32,
        ((lp.0 >> 16) & 0xFFFF) as i16 as i32,
    )
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            // 借用できない再入時も BeginPaint/EndPaint で無効領域を解消する(再描画ループ防止)
            let mut ps = PAINTSTRUCT::default();
            unsafe { BeginPaint(hwnd, &mut ps) };
            with(|a| a.draw());
            unsafe {
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            with(|a| {
                a.g.resize((lp.0 & 0xFFFF) as u32, ((lp.0 >> 16) & 0xFFFF) as u32);
                // 幅が変わるとタブのはみ出し量も変わる。現在のタブが隠れないようにする
                a.tab_into_view();
                a.reveal();
            });
            LRESULT(0)
        }
        WM_KEYDOWN => {
            with(|a| a.key_down(wp.0 as u16));
            LRESULT(0)
        }
        // UI Automation(スクリーンリーダーなど)からの問い合わせ
        WM_GETOBJECT => match uia::on_getobject(hwnd, wp, lp) {
            Some(r) => r,
            None => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
        },
        // 右クリック・メニューキー・Shift+F10
        WM_CONTEXTMENU => {
            let (sx, sy) = (
                (lp.0 & 0xFFFF) as i16 as i32,
                ((lp.0 >> 16) & 0xFFFF) as i16 as i32,
            );
            with(|a| a.context_menu_at(sx, sy));
            LRESULT(0)
        }
        WM_CHAR => {
            with(|a| a.char_input(wp.0 as u16));
            LRESULT(0)
        }
        // IME: 既定の変換窓は出さず、未確定文字は同じフォントで行内に描く
        WM_IME_STARTCOMPOSITION => LRESULT(0),
        WM_IME_ENDCOMPOSITION => {
            with(|a| {
                a.comp.clear();
                a.comp_cur = 0;
                a.reveal();
            });
            LRESULT(0)
        }
        WM_IME_COMPOSITION => {
            let flags = lp.0 as u32;
            unsafe {
                let ctx = ImmGetContext(hwnd);
                if !ctx.is_invalid() {
                    let read = |idx: IME_COMPOSITION_STRING| -> Option<String> {
                        let n = ImmGetCompositionStringW(ctx, idx, None, 0);
                        if n < 0 {
                            return None;
                        }
                        let mut buf = vec![0u16; n as usize / 2];
                        if n > 0 {
                            ImmGetCompositionStringW(
                                ctx,
                                idx,
                                Some(buf.as_mut_ptr() as *mut _),
                                n as u32,
                            );
                        }
                        Some(String::from_utf16_lossy(&buf))
                    };
                    if flags & GCS_RESULTSTR.0 != 0
                        && let Some(r) = read(GCS_RESULTSTR)
                    {
                        with(|a| {
                            a.comp.clear();
                            a.comp_cur = 0;
                            if !r.is_empty() {
                                a.insert_text(&r);
                            }
                            a.reveal();
                        });
                    }
                    if flags & GCS_COMPSTR.0 != 0 {
                        let c = read(GCS_COMPSTR).unwrap_or_default();
                        let cur =
                            ImmGetCompositionStringW(ctx, GCS_CURSORPOS, None, 0).max(0) as usize;
                        with(|a| {
                            a.comp = c;
                            a.comp_cur = cur;
                            a.reveal();
                        });
                    }
                    let _ = ImmReleaseContext(hwnd, ctx);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = xy(lp);
            with(|a| {
                a.hide_tip();
                if a.shortcut_click(x as f32, y as f32) {
                    return;
                }
                if a.hist_click(x as f32, y as f32) || a.compare_click(x as f32, y as f32) {
                    return;
                }
                if a.theme_click(x as f32, y as f32) || a.font_click(x as f32, y as f32) {
                    return;
                }
                if a.settings_click(x as f32, y as f32) {
                    return;
                }
                if a.palette_click(x as f32, y as f32) {
                    return;
                }
                if a.theme_click(x as f32, y as f32) {
                    return;
                }
                if a.font_click(x as f32, y as f32) {
                    return;
                }
                if a.vbar_click(x as f32, y as f32) || a.minimap_click(x as f32, y as f32) {
                    return;
                }
                if a.md_click(x as f32, y as f32) {
                    if a.md_is_selecting() {
                        a.dragging = true;
                        unsafe {
                            SetCapture(hwnd);
                        }
                    }
                    return;
                }
                if (y as f32) < a.g.top_px {
                    // 左端の ☰ はメニュー、それ以降はタブ
                    if (x as f32) < 44.0 * a.g.scale {
                        a.open_main_menu();
                    } else {
                        a.tab_drag_begin(x as f32, y as f32);
                        a.tab_click(x as f32);
                    }
                    return;
                }
                if a.fif_click(x as f32, y as f32) {
                    return;
                }
                if (y as f32) < a.client_height() - a.g.bot_px
                    && a.sidebar_click(x as f32, y as f32)
                {
                    return;
                }
                if (y as f32) < a.client_height() - a.g.bot_px
                    && a.outline_click(x as f32, y as f32)
                {
                    return;
                }
                let shift_now = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
                if a.split_click(x as f32, y as f32, shift_now) {
                    return;
                }
                if a.main_split_hdr_click(x as f32, y as f32) {
                    return;
                }
                if a.banner_click(x as f32, y as f32) {
                    return;
                }
                if a.find_click(x as f32, y as f32) {
                    return;
                }
                if (y as f32) >= a.client_height() - a.g.bot_px {
                    a.status_click(x as f32);
                    return;
                }
                if a.fold_click(x as f32, y as f32) || a.csv_click(x as f32, y as f32) {
                    return;
                }
                a.find.focus = crate::find::Focus::Editor;
                a.split.focus = false;
                let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
                let alt = unsafe { GetKeyState(VK_MENU.0 as i32) } < 0;
                let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
                a.dragging = true;
                if alt {
                    a.rect_begin(x, y); // Alt+ドラッグ: 矩形選択
                } else if ctrl {
                    let p = a.hit(x, y);
                    if !a.try_open_link_at(p) {
                        a.doc_mut().add_cursor_at(p); // Ctrl+クリック: カーソルを追加
                    }
                } else {
                    let p = a.hit(x, y);
                    a.doc_mut().move_to(p, shift);
                }
                a.reveal();
                unsafe {
                    SetCapture(hwnd);
                }
            });
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = xy(lp);
            with(|a| {
                if !a.tracking {
                    let mut e = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    unsafe {
                        let _ = TrackMouseEvent(&mut e);
                    }
                    a.tracking = true;
                }
                a.mouse = (x as f32, y as f32);
                a.theme_hover(x as f32, y as f32);
                a.font_move(x as f32, y as f32);
                a.vbar_move(x as f32, y as f32);
                a.minimap_move(y as f32);
                a.tab_drag_move(x as f32, y as f32);
                let h = a.hover_at(x as f32, y as f32);
                if h != a.hover {
                    let old = a.hover;
                    a.hover = h;
                    a.on_hover_changed(old);
                    a.invalidate();
                }
                if a.md_is_selecting() {
                    a.md_drag_to(x as f32, y as f32);
                } else if a.compare_drag(x as f32, y as f32) {
                    // 差分パネルの境界ドラッグリサイズ
                } else if a.split_drag(x as f32, y as f32) {
                    // 副ペインのドラッグ選択
                } else if a.dragging {
                    if a.rect.is_some() {
                        a.rect_update(x, y);
                        a.invalidate();
                    } else if !a.doc().has_multi() {
                        let p = a.hit(x, y);
                        a.doc_mut().move_to(p, true);
                        a.reveal();
                    }
                }
            });
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            with(|a| {
                a.tracking = false;
                a.theme_leave();
                a.font_leave();
                if a.hover != Hover::None {
                    let old = a.hover;
                    a.hover = Hover::None;
                    a.on_hover_changed(old);
                    a.invalidate();
                }
            });
            LRESULT(0)
        }
        // 領域ごとにカーソルを切り替える(動く項目は手のひら、本文は I ビーム)
        // タブのドラッグ中は、離したときの結果に合わせたカーソルにする(ウィンドウの外でも)
        WM_SETCURSOR if with(|a| a.drag_cursor()).flatten().is_some() => {
            let ok = with(|a| a.drag_cursor()).flatten().unwrap_or(false);
            unsafe {
                SetCursor(LoadCursorW(None, if ok { IDC_SIZEALL } else { IDC_NO }).ok());
            }
            LRESULT(1)
        }
        WM_SETCURSOR if (lp.0 & 0xFFFF) as u32 == HTCLIENT => {
            let mut pt = POINT::default();
            unsafe {
                let _ = GetCursorPos(&mut pt);
                let _ = ScreenToClient(hwnd, &mut pt);
            }
            let kind =
                with(|a| a.cursor_kind(pt.x as f32, pt.y as f32)).unwrap_or(CursorKind::Arrow);
            let id = match kind {
                CursorKind::Arrow => IDC_ARROW,
                CursorKind::IBeam => IDC_IBEAM,
                CursorKind::Hand => IDC_HAND,
                CursorKind::SizeNs => IDC_SIZENS,
                CursorKind::SizeWe => IDC_SIZEWE,
            };
            unsafe {
                SetCursor(LoadCursorW(None, id).ok());
            }
            LRESULT(1)
        }
        WM_MBUTTONUP => {
            let (x, y) = xy(lp);
            with(|a| a.tab_middle_click(x as f32, y as f32));
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            with(|a| {
                a.md_finish_drag();
                a.dragging = false;
                a.rect = None;
                a.font_up();
                a.vbar_up();
                a.minimap_up();
                a.compare_up();
                a.split_drag_end();
                a.tab_drag_end();
            });
            unsafe {
                let _ = ReleaseCapture();
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let d = ((wp.0 >> 16) & 0xFFFF) as i16 as i32 / 120;
            let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
            let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
            with(|a| {
                if ctrl {
                    a.zoom_by(d as f32);
                } else if !a.compare_wheel(-(d as isize) * 3)
                    && !a.shortcut_wheel(-(d as isize) * 3)
                    && !a.theme_wheel(-(d as isize) * 3)
                    && !a.font_wheel(-(d as isize) * 3)
                    && !a.fif_wheel(-(d as isize) * 3)
                    && !a.hist_wheel(-(d as isize) * 3)
                    && !a.tab_wheel(-(d as isize) * 3)
                    && !a.settings_wheel(-(d as isize) * 3)
                    && !a.palette_wheel(-(d as isize) * 3)
                    && !a.sidebar_wheel(-(d as isize) * 3)
                    && !a.outline_wheel(-(d as isize) * 3)
                    && !a.split_wheel(-(d as isize) * 3)
                    && !a.csv_wheel(-(d as isize) * 3, shift)
                    && !a.md_wheel(-(d as isize) * 3)
                {
                    if shift {
                        a.hscroll_by(-(d as isize) * 6);
                    } else {
                        a.scroll_by(-(d as isize) * 3);
                    }
                }
            });
            LRESULT(0)
        }
        // Alt+Z: 折り返しの切り替え
        // Ctrl+Alt+↑/↓: カーソルを上/下の行に追加(Alt が押されているのでシステムキーとして届く)
        WM_SYSKEYDOWN if matches!(wp.0 as u16, 0x26 | 0x28) => {
            with(|a| a.key_down(wp.0 as u16));
            LRESULT(0)
        }
        // Ctrl+Alt+[ / ]: すべて折りたたむ/解除(Alt が押されているのでシステムキーとして届く)
        WM_SYSKEYDOWN
            if matches!(wp.0 as u16, 0xDB | 0xDD)
                && unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0 =>
        {
            with(|a| a.key_down(wp.0 as u16));
            LRESULT(0)
        }
        WM_SYSKEYDOWN if wp.0 as u16 == VK_Z.0 => {
            with(|a| a.exec(menu::Cmd::ToggleWrap));
            LRESULT(0)
        }
        // Alt+Enter: カーソル下の URL / ファイルパスを開く
        WM_SYSKEYDOWN if wp.0 as u16 == 0x0D => {
            with(|a| {
                a.skip_next_cr = true;
                a.open_link_at_caret();
            });
            LRESULT(0)
        }
        WM_COPYDATA => {
            match single::receive(hwnd, lp) {
                Some(single::Incoming::Paths(paths)) => {
                    with(|a| {
                        a.open_paths(&paths);
                        a.reveal();
                    });
                }
                Some(single::Incoming::Adopt(file)) => {
                    with(|a| a.adopt_tab(&file));
                }
                None => {}
            }
            LRESULT(1)
        }
        WM_DROPFILES => {
            let hdrop = HDROP(wp.0 as *mut _);
            let mut paths = Vec::new();
            unsafe {
                let n = DragQueryFileW(hdrop, u32::MAX, None);
                for i in 0..n {
                    let len = DragQueryFileW(hdrop, i, None) as usize;
                    let mut buf = vec![0u16; len + 1];
                    DragQueryFileW(hdrop, i, Some(&mut buf));
                    paths.push(PathBuf::from(String::from_utf16_lossy(&buf[..len])));
                }
                DragFinish(hdrop);
            }
            with(|a| a.open_paths(&paths));
            LRESULT(0)
        }
        WM_ACTIVATE if (wp.0 & 0xFFFF) != 0 => {
            with(|a| a.check_external());
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        // OS のライト/ダーク切り替えに追従する(テーマが「OS に合わせる」のとき)
        WM_SETTINGCHANGE => {
            with(|a| {
                if a.settings.theme == "auto" {
                    a.dark = app::system_dark();
                    a.invalidate();
                }
            });
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        // フォルダ内検索のスレッドが終わった
        fif::WM_FIF_DONE => {
            with(|a| a.fif_done());
            LRESULT(0)
        }
        WM_TIMER => {
            with(|a| {
                if wp.0 == 1 {
                    a.session_tick();
                    a.auto_language_tick();
                    a.tail_tick();
                } else if wp.0 == 4 {
                    a.outline_tick();
                } else if wp.0 == 8 {
                    a.detach_tick();
                } else if wp.0 == 6 {
                    a.uia_tick();
                } else if wp.0 == 7 {
                    unsafe {
                        let _ = KillTimer(Some(hwnd), 7);
                    }
                    a.restore_settled();
                } else if !a.msg_timer(wp.0) {
                    a.ui_timer(wp.0);
                }
            });
            LRESULT(0)
        }
        WM_CLOSE => {
            // 未保存のタブがあれば確認し、キャンセルされたら閉じない。
            // 状態を借りられない(ダイアログやメニューの最中)ときは閉じない(保存しないまま閉じてしまわないため)
            if with(|a| {
                let ok = (!a.secondary && a.save_session().is_ok()) || a.confirm_exit();
                if ok {
                    a.restore_settled();
                }
                ok
            })
            .unwrap_or(false)
            {
                if !with(|a| a.secondary).unwrap_or(false) {
                    winstate::save(&app::data_dir(), hwnd);
                }
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
            }
            LRESULT(0)
        }
        // Windows のシャットダウン・サインアウト: 閉じる前に未保存の内容を保存しておく
        WM_QUERYENDSESSION => {
            with(|a| {
                let _ = a.save_session();
            });
            LRESULT(1)
        }
        WM_ENDSESSION => {
            if wp.0 != 0 {
                with(|a| {
                    let _ = a.save_session();
                    a.restore_settled();
                });
                if !with(|a| a.secondary).unwrap_or(false) {
                    winstate::save(&app::data_dir(), hwnd);
                }
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            with(|a| a.destroy_compare_window());
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

fn main() {
    // DLL は System32 からだけ読み込む(実行ファイルのあるフォルダに置かれた DLL を読み込まない)
    unsafe {
        let _ = windows::Win32::System::LibraryLoader::SetDefaultDllDirectories(
            windows::Win32::System::LibraryLoader::LOAD_LIBRARY_SEARCH_SYSTEM32,
        );
    }
    // インストーラから呼ばれる関連付けの登録・解除(画面は出さずに終える)
    let assoc = std::env::args().nth(1);
    if matches!(
        assoc.as_deref(),
        Some("--register-association" | "--unregister-association")
    ) {
        let _ = if assoc.as_deref() == Some("--register-association") {
            sobapad_core::explorer::association_register()
        } else {
            sobapad_core::explorer::association_unregister()
        };
        winlook::notify_assoc_changed();
        return;
    }
    // 起動済みのウィンドウがあれば、そこへファイルを渡して終える
    let raw: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let secondary = raw.iter().any(|a| a == "--new-window");
    let adopt_file = detach::adopt_arg(&raw);
    // 開くファイル(オプションと、その値は除く)
    let mut args: Vec<PathBuf> = Vec::new();
    let mut at: Option<(i32, i32)> = None;
    let mut it = raw.iter();
    while let Some(a) = it.next() {
        if a == "--adopt" {
            it.next();
        } else if a == "--at" {
            at = it
                .next()
                .and_then(|v| v.to_str())
                .and_then(|v| v.split_once(','))
                .and_then(|(x, y)| Some((x.parse::<i32>().ok()?, y.parse::<i32>().ok()?)));
        } else if a != "--new-window" {
            args.push(PathBuf::from(a));
        }
    }
    if !secondary && single::forward(&args) {
        return;
    }
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let hinst = GetModuleHandleW(PCWSTR::null()).unwrap();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            lpszClassName: w!("SobaPadNative"),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap(),
            // exe に埋め込んだアイコン(リソース ID 1)
            hIcon: LoadIconW(
                Some(hinst.into()),
                PCWSTR(std::ptr::without_provenance::<u16>(1)),
            )
            .unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("SobaPadNative"),
            w!("SobaPad"),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1100,
            750,
            None,
            None,
            Some(hinst.into()),
            None,
        )
        .unwrap();
        DragAcceptFiles(hwnd, true);
        single::tag(hwnd, !secondary);
        // フォルダ選択ダイアログ(COM)のため
        let _ = windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
        );
        // 未保存内容を守る定期保存(2 秒ごとに変化を調べる)
        SetTimer(Some(hwnd), 1, 2000, None);
        // 支援技術への選択変更の通知(接続がなければ何もしない)
        SetTimer(Some(hwnd), 6, 250, None);
        // 起動後 3 秒たったら、セッション復元の目印を消す(それまでに落ちたら次回は復元を見送る)
        SetTimer(Some(hwnd), 7, 3000, None);
        // 別のウィンドウへ移したタブの受け渡しの見届け
        SetTimer(Some(hwnd), 8, 300, None);

        APP.with(|a| *a.borrow_mut() = Some(App::new(hwnd)));
        with(|a| a.g.ensure(hwnd));
        with(|a| {
            a.secondary = secondary;
            a.restore_session();
        });
        with(|a| a.apply_look());
        let paths = args;
        with(|a| {
            if let Some(d) = adopt_file.as_deref().and_then(detach::adopt) {
                a.docs = vec![d];
                a.active = 0;
            }
            a.open_paths(&paths);
            a.reveal();
        });

        // 前回終了時の位置・大きさで表示する
        winstate::show(
            hwnd,
            if secondary {
                None
            } else {
                winstate::load(&app::data_dir())
            },
        );
        if let Some((x, y)) = at.filter(|_| secondary) {
            let _ = SetWindowPos(
                hwnd,
                None,
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        with(|a| a.invalidate());

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        // 描画の資源は、ここで解放する。スレッドローカルの破棄に任せると、Direct2D などの DLL が
        // 終わり始めた後の解放になり、異常終了する(終了コード 0x87A)
        let app = APP.with(|a| a.borrow_mut().take());
        drop(app);
    }
}
