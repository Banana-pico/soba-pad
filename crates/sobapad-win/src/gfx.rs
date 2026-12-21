//! 描画資源(Direct2D / DirectWrite)と配色。現行 UI の色・寸法(src/themes.ts, styles.css)を引き継ぐ。

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::core::{PCWSTR, w};

/// COM オブジェクトは参照カウントなので、描画の間だけ複製して使う
/// 本文フォントの設定(settings.json の fontFamily / fallbackFamily / fontSize / lineHeight)
#[derive(Clone)]
pub struct FontCfg {
    pub family: String,
    pub fallback: String,
    /// CSS px 相当(DPI で拡大する前)
    pub size: f32,
    pub line_height: f32,
}

impl Default for FontCfg {
    fn default() -> Self {
        FontCfg {
            family: String::new(),
            fallback: String::new(),
            size: 14.0,
            line_height: 1.5,
        }
    }
}

#[derive(Clone, Default)]
pub struct Gfx {
    pub cfg: FontCfg,
    pub rt: Option<ID2D1HwndRenderTarget>,
    pub fmt: Option<IDWriteTextFormat>,
    pub ui_fmt: Option<IDWriteTextFormat>,
    pub icon_fmt: Option<IDWriteTextFormat>,
    /// UI 用・等幅(本文)のフォント名(Markdown の閲覧ビューが使う)
    pub ui_family: String,
    pub mono_family: String,
    /// アイコンフォント(Segoe Fluent Icons / Segoe MDL2 Assets)の 14px。無ければ None
    pub glyph_fmt: Option<IDWriteTextFormat>,
    pub small_fmt: Option<IDWriteTextFormat>,
    /// 9px(制御文字の札・改行コード名)
    pub tiny_fmt: Option<IDWriteTextFormat>,
    pub dw: Option<IDWriteFactory>,
    pub d2d: Option<ID2D1Factory>,
    pub scale: f32,
    /// 等幅フォントの 1 文字幅 / 行の高さ(行高 1.5) / 行内の縦オフセット
    pub cw: f32,
    pub lh: f32,
    pub ty: f32,
    /// タブ列・ステータスバーの高さ(px)
    pub top_px: f32,
    pub bot_px: f32,
}

impl Gfx {
    /// 描画先とフォントを(未作成なら)作る。デバイス喪失後も同じ呼び出しで作り直す。
    pub fn ensure(&mut self, hwnd: HWND) {
        if self.rt.is_some() {
            return;
        }
        unsafe {
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let d2d: ID2D1Factory =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).unwrap();
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).unwrap();
            // 96dpi 固定(ピクセル単位)。拡大率は scale だけで掛ける(二重適用を避ける)
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                dpiX: 96.0,
                dpiY: 96.0,
                ..Default::default()
            };
            let hp = D2D1_HWND_RENDER_TARGET_PROPERTIES {
                hwnd,
                pixelSize: D2D_SIZE_U {
                    width: rc.right as u32,
                    height: rc.bottom as u32,
                },
                presentOptions: D2D1_PRESENT_OPTIONS_NONE,
            };
            let rt = d2d.CreateHwndRenderTarget(&props, &hp).unwrap();
            let scale = GetDpiForWindow(hwnd) as f32 / 96.0;

            let mut coll: Option<IDWriteFontCollection> = None;
            let _ = dw.GetSystemFontCollection(&mut coll, false);
            let has = |name: PCWSTR| -> bool {
                let (mut i, mut ex) = (0u32, windows::core::BOOL(0));
                coll.as_ref()
                    .map(|c| c.FindFamilyName(name, &mut i, &mut ex).is_ok() && ex.as_bool())
                    .unwrap_or(false)
            };
            // 設定のフォント → 代替フォント → Cascadia Code → Consolas の順に、入っているものを使う
            let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() };
            let fam_w: Vec<u16> = [
                self.cfg.family.as_str(),
                self.cfg.fallback.as_str(),
                "Cascadia Code",
            ]
            .into_iter()
            .filter(|n| !n.is_empty())
            .map(wide)
            .find(|w| has(PCWSTR(w.as_ptr())))
            .unwrap_or_else(|| wide("Consolas"));
            let mk = |family: PCWSTR, px: f32| {
                dw.CreateTextFormat(
                    family,
                    None,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    px * scale,
                    w!("ja-jp"),
                )
                .unwrap()
            };
            // 本文のフォント: メインフォントにない文字(日本語など)は、日本語フォントで描く
            let main_name = String::from_utf16_lossy(&fam_w[..fam_w.len() - 1]);
            let fb = self.cfg.fallback.as_str();
            let use_fb = !fb.is_empty()
                && !fb.eq_ignore_ascii_case(&main_name)
                && has(PCWSTR(wide(fb).as_ptr()));
            let fmt = text_format(
                &dw,
                &main_name,
                if use_fb { fb } else { "" },
                self.cfg.size * scale,
            );
            let uif = if has(w!("Segoe UI Variable Text")) {
                w!("Segoe UI Variable Text")
            } else {
                w!("Segoe UI")
            };
            self.ui_fmt = Some(mk(uif, 13.0));
            self.ui_family = if has(w!("Segoe UI Variable Text")) {
                "Segoe UI Variable Text".into()
            } else {
                "Segoe UI".into()
            };
            self.mono_family = main_name.clone();
            self.icon_fmt = Some(mk(uif, 17.0));
            self.glyph_fmt = if has(w!("Segoe Fluent Icons")) {
                Some(mk(w!("Segoe Fluent Icons"), 14.0))
            } else if has(w!("Segoe MDL2 Assets")) {
                Some(mk(w!("Segoe MDL2 Assets"), 14.0))
            } else {
                None
            };
            self.small_fmt = Some(mk(uif, 10.0));
            self.tiny_fmt = Some(mk(uif, 9.0));

            let probe = dw
                .CreateTextLayout(&[b'M' as u16], &fmt, 1000.0, 1000.0)
                .unwrap();
            let mut m = DWRITE_TEXT_METRICS::default();
            probe.GetMetrics(&mut m).unwrap();
            self.cw = m.width.max(1.0);
            self.lh = self.cfg.size * self.cfg.line_height * scale;
            self.ty = ((self.lh - m.height) / 2.0).max(0.0);
            self.scale = scale;
            self.top_px = 35.0 * scale;
            self.bot_px = 24.0 * scale;
            self.rt = Some(rt);
            self.fmt = Some(fmt);
            self.dw = Some(dw);
            self.d2d = Some(d2d);
        }
    }

    pub fn resize(&self, w: u32, h: u32) {
        if let Some(rt) = &self.rt {
            let _ = unsafe {
                rt.Resize(&D2D_SIZE_U {
                    width: w,
                    height: h,
                })
            };
        }
    }
}

#[derive(Clone)]
pub struct Pal {
    pub bg: u32,
    pub surface: u32,
    pub text: u32,
    pub muted: u32,
    pub border: u32,
    pub accent: u32,
    pub ed_bg: u32,
    pub ed_fg: u32,
    pub caret: u32,
    pub sel: u32,
    pub gut_fg: u32,
    pub active: (u32, f32),
    pub match_bg: u32,
    /// 構文の色(syntax::Group の並び順)
    pub syn: [u32; 13],
}

pub fn pal(dark: bool) -> Pal {
    if dark {
        Pal {
            bg: 0x202020,
            surface: 0x272727,
            text: 0xf3f3f3,
            muted: 0xaaaaaa,
            border: 0x3a3a3a,
            accent: 0x60cdff,
            ed_bg: 0x272727,
            ed_fg: 0xf3f3f3,
            caret: 0xffffff,
            sel: 0x264f78,
            gut_fg: 0x858585,
            active: (0xffffff, 0.06),
            match_bg: 0x613214,
            syn: [
                0x569cd6, 0xce9178, 0xb5cea8, 0x6a9955, 0xdcdcaa, 0x4ec9b0, 0x9cdcfe, 0xd4d4d4,
                0xd4d4d4, 0x569cd6, 0x9cdcfe, 0x569cd6, 0x3794ff,
            ],
        }
    } else {
        Pal {
            bg: 0xf3f3f3,
            surface: 0xffffff,
            text: 0x1b1b1b,
            muted: 0x5d5d5d,
            border: 0xe0e0e0,
            accent: 0x0067c0,
            ed_bg: 0xffffff,
            ed_fg: 0x1b1b1b,
            caret: 0x1b1b1b,
            sel: 0xadd6ff,
            gut_fg: 0x8a8a8a,
            active: (0x000000, 0.05),
            match_bg: 0xffe58f,
            syn: [
                0x0000ff, 0xa31515, 0x098658, 0x008000, 0x795e26, 0x267f99, 0x001080, 0x1b1b1b,
                0x1b1b1b, 0x800000, 0xe50000, 0x800000, 0x0451a5,
            ],
        }
    }
}

pub fn rgb(h: u32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((h >> 16) & 255) as f32 / 255.0,
        g: ((h >> 8) & 255) as f32 / 255.0,
        b: (h & 255) as f32 / 255.0,
        a,
    }
}

/// 本文用のテキスト形式。`fallback` が空でなければ、`main` にない文字をそのフォントで描く
/// (現行版の CSS font-family: main, fallback と同じ解決順)
pub fn text_format(dw: &IDWriteFactory, main: &str, fallback: &str, px: f32) -> IDWriteTextFormat {
    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() };
    unsafe {
        let name = wide(main);
        let fmt = dw
            .CreateTextFormat(
                PCWSTR(name.as_ptr()),
                None,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                px,
                w!("ja-jp"),
            )
            .unwrap();
        if !fallback.is_empty() {
            let _ = set_fallback(dw, &fmt, fallback);
        }
        fmt
    }
}

/// 全 Unicode 範囲を `family` に割り当て、残りは OS 標準の代替へ回す
fn set_fallback(
    dw: &IDWriteFactory,
    fmt: &IDWriteTextFormat,
    family: &str,
) -> windows::core::Result<()> {
    use windows::core::Interface;
    let f2: IDWriteFactory2 = dw.cast()?;
    unsafe {
        let b = f2.CreateFontFallbackBuilder()?;
        let name: Vec<u16> = family.encode_utf16().chain(Some(0)).collect();
        let range = DWRITE_UNICODE_RANGE {
            first: 0,
            last: 0x10FFFF,
        };
        b.AddMapping(
            &[range],
            &[name.as_ptr()],
            None,
            PCWSTR::null(),
            PCWSTR::null(),
            1.0,
        )?;
        b.AddMappings(&f2.GetSystemFontFallback()?)?;
        let fb = b.CreateFontFallback()?;
        fmt.cast::<IDWriteTextFormat1>()?.SetFontFallback(&fb)
    }
}
