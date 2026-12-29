//! ウィンドウの見た目の設定: 常に手前に表示と透明度(現行版と同じ settings.json の項目)。

use windows::Win32::Foundation::COLORREF;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::app::App;

/// 透明度の選択肢(%)
pub const OPACITIES: [u8; 7] = [100, 90, 80, 70, 60, 50, 40];

impl App {
    /// 設定を実際のウィンドウに反映する
    pub fn apply_look(&self) {
        let top = if self.settings.always_on_top {
            HWND_TOPMOST
        } else {
            HWND_NOTOPMOST
        };
        let alpha = (u32::from(self.settings.opacity.clamp(20, 100)) * 255 / 100) as u8;
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(top),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
            let ex = GetWindowLongW(self.hwnd, GWL_EXSTYLE);
            if alpha == 255 {
                SetWindowLongW(self.hwnd, GWL_EXSTYLE, ex & !(WS_EX_LAYERED.0 as i32));
            } else {
                SetWindowLongW(self.hwnd, GWL_EXSTYLE, ex | WS_EX_LAYERED.0 as i32);
                let _ = SetLayeredWindowAttributes(self.hwnd, COLORREF(0), alpha, LWA_ALPHA);
            }
        }
    }

    pub fn set_look(&mut self, always_on_top: Option<bool>, opacity: Option<u8>) {
        if let Some(t) = always_on_top {
            self.settings.always_on_top = t;
        }
        if let Some(o) = opacity {
            self.settings.opacity = o.clamp(20, 100);
        }
        let _ = sobapad_core::settings::write_settings(&self.data_dir, &self.settings);
        self.apply_look();
    }
}

/// 直近に OS へ伝えたタイトルバーの明暗(-1: 未設定)
static TITLE_DARK: std::sync::atomic::AtomicI8 = std::sync::atomic::AtomicI8::new(-1);

/// 任意のウィンドウのタイトルバーを明暗に合わせる
pub fn set_dark_title_bar(hwnd: windows::Win32::Foundation::HWND, dark: bool) {
    let on = windows::core::BOOL::from(dark);
    unsafe {
        let _ = windows::Win32::Graphics::Dwm::DwmSetWindowAttribute(
            hwnd,
            windows::Win32::Graphics::Dwm::DWMWA_USE_IMMERSIVE_DARK_MODE,
            &on as *const _ as *const _,
            size_of::<windows::core::BOOL>() as u32,
        );
    }
}

impl App {
    /// タイトルバーを現在のテーマの明暗に合わせる(変わったときだけ OS を呼ぶ)
    pub fn sync_title_bar(&self) {
        use std::sync::atomic::Ordering::Relaxed;
        let v = i8::from(self.dark);
        if TITLE_DARK.swap(v, Relaxed) == v {
            return;
        }
        set_dark_title_bar(self.hwnd, self.dark);
        if let Some(h) = self.compare.win_hwnd {
            set_dark_title_bar(h, self.dark);
        }
    }
}

/// 関連付けを変えたことをシェルに知らせる(「既定のアプリ」の一覧・アイコンの更新)
pub fn notify_assoc_changed() {
    use windows::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
}
