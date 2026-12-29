//! ホバー状態とマウスカーソルの種類。現行版(CSS)に合わせる:
//! 動く項目(ステータスバー・タブの ×)は手のひら、本文は I ビーム、それ以外は矢印。

use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};

use crate::app::{App, StatusHit};
use crate::find::FindHit;
use crate::gfx::{Pal, rgb};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Hover {
    #[default]
    None,
    Menu,
    /// タブバー右の「+」(新規タブ)
    NewTab,
    /// タブがあふれたときに右端に出るタブ一覧ボタン
    TabList,
    /// タブバー右端の保存アイコン(上書き保存・名前を付けて保存)
    SaveBtn,
    SaveAsBtn,
    /// 設定画面の右上の ×
    SettingsClose,
    /// 設定画面の項目(行番号, 0=本体 1=＋ 2=−)
    SettingsItem(usize, u8),
    /// 本文の縦スクロールバー
    VBar,
    Tab(usize),
    TabClose(usize),
    Status(StatusHit),
    Banner(crate::banner::BannerHit),
    Find(FindHit),
    /// アウトラインの行(絞り込み後の一覧での位置)・閉じるボタン・絞り込み欄
    Outline(usize),
    OutlineClose,
    OutlineField,
    /// サイドバー: 開いているファイルの行・その ×・「フォルダを選ぶ…」・ツリーの行
    SbTab(usize),
    SbTabClose(usize),
    SbPick,
    SbRow(usize),
    /// フォルダ内検索: 結果の行・入力欄・ボタン
    Fif(usize),
    FifField,
    FifButton,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CursorKind {
    Arrow,
    IBeam,
    Hand,
    SizeNs,
    SizeWe,
}

impl App {
    /// 点 (x, y)(クライアント座標)の下にあるもの
    pub fn hover_at(&self, x: f32, y: f32) -> Hover {
        if self.theme_has(x, y) || self.font_has(x, y) {
            return Hover::None;
        }
        if self.settings_close_has(x, y) {
            return Hover::SettingsClose;
        }
        if let Some((i, k)) = self.settings_item_at(x, y) {
            return Hover::SettingsItem(i, k);
        }
        let sc = self.g.scale;
        if y < self.g.top_px {
            if x >= 6.0 * sc && x < 42.0 * sc && y >= self.g.top_px - 30.0 * sc {
                return Hover::Menu;
            }
            let (p0, p1) = self.plus_rect();
            if x >= p0 && x < p1 && x >= self.tab_left() && y >= 6.0 * sc {
                return Hover::NewTab;
            }
            if let Some((a, b)) = self.tab_list_rect()
                && x >= a
                && x < b
                && y >= 6.0 * sc
            {
                return Hover::TabList;
            }
            for (k, (a, b)) in self.save_icon_rects().into_iter().enumerate() {
                if x >= a && x < b && y >= 6.0 * sc {
                    return if k == 0 {
                        Hover::SaveBtn
                    } else {
                        Hover::SaveAsBtn
                    };
                }
            }
            for (i, b) in self.tab_layout().iter().enumerate() {
                if x >= b.x0
                    && x < b.x1
                    && x >= self.tab_left()
                    && x < self.tab_area_right()
                    && y >= 6.0 * sc
                {
                    return if x >= b.close0 {
                        Hover::TabClose(i)
                    } else {
                        Hover::Tab(i)
                    };
                }
            }
            return Hover::None;
        }
        if self.vbar_has(x, y)
            || self.hbar_has(x, y)
            || self.minimap_has(x, y)
            || self.panel_bar_at(x, y).is_some()
        {
            return Hover::VBar;
        }
        if let Some(h) = self.fif_hover(x, y) {
            return h;
        }
        if let Some(h) = self.sidebar_hover(x, y) {
            return h;
        }
        if let Some(h) = self.outline_hover(x, y) {
            return h;
        }
        if let Some(b) = self.banner_hover(x, y) {
            return Hover::Banner(b);
        }
        if self.find.open && y < self.ed_top() {
            return self.find_hit_at(x, y).map(Hover::Find).unwrap_or_default();
        }
        if y >= self.client_height() - self.g.bot_px {
            return self
                .status_hits
                .iter()
                .find(|(a, b, _)| x >= *a && x < *b)
                .map(|h| Hover::Status(h.2))
                .unwrap_or_default();
        }
        Hover::None
    }

    pub fn cursor_kind(&self, x: f32, y: f32) -> CursorKind {
        if let Some(k) = self
            .compare_cursor(x, y)
            .or_else(|| self.theme_cursor(x, y))
            .or_else(|| self.font_cursor(x, y))
            .or_else(|| self.md_cursor(x, y))
        {
            return k;
        }
        use crate::find::FindHit::{Query, Replace};
        match self.hover_at(x, y) {
            // ☰ にもボタン共通のスタイル(cursor: pointer)が掛かっている
            Hover::TabClose(_)
            | Hover::Menu
            | Hover::NewTab
            | Hover::TabList
            | Hover::SaveBtn
            | Hover::SaveAsBtn
            | Hover::SettingsClose
            | Hover::SettingsItem(..) => CursorKind::Hand,
            Hover::Outline(_)
            | Hover::OutlineClose
            | Hover::SbTab(_)
            | Hover::SbTabClose(_)
            | Hover::SbPick
            | Hover::SbRow(_) => CursorKind::Hand,
            Hover::OutlineField | Hover::FifField => CursorKind::IBeam,
            Hover::Fif(_) | Hover::FifButton | Hover::Banner(_) => CursorKind::Hand,
            Hover::Status(k) if k.is_active() => CursorKind::Hand,
            Hover::Status(_) => CursorKind::Arrow,
            Hover::Find(Query | Replace) => CursorKind::IBeam,
            Hover::Find(_) | Hover::Tab(_) | Hover::VBar => CursorKind::Arrow,
            Hover::None => {
                if self
                    .fold_hits
                    .iter()
                    .any(|h| x >= h.0 && x < h.2 && y >= h.1 && y < h.3)
                {
                    return CursorKind::Hand;
                }
                let in_editor = y >= self.ed_top() && y < self.work_bottom();
                if in_editor && x >= self.gutter().0 && x < self.ed_right() {
                    CursorKind::IBeam
                } else {
                    CursorKind::Arrow
                }
            }
        }
    }

    /// タブの中クリックで閉じる
    pub fn tab_middle_click(&mut self, x: f32, y: f32) {
        if y < self.g.top_px
            && x >= self.tab_left()
            && x < self.tab_area_right()
            && let Some(i) = self.tab_layout().iter().position(|b| x >= b.x0 && x < b.x1)
        {
            self.close_tab(i);
        }
    }
}

const FADE_TIMER: usize = 2;
const TIP_TIMER: usize = 3;

impl App {
    /// ツールチップの文面(現行版の title 属性と同じ)。出さない場所は None
    pub fn tooltip_text(&self, h: Hover) -> Option<String> {
        let text = match h {
            Hover::Menu => "メニュー (F10)".to_string(),
            Hover::NewTab => {
                match crate::shortcut::key_for(&self.settings.shortcuts, crate::menu::Cmd::New) {
                    Some(k) if !k.is_empty() => format!("新規タブ ({k})"),
                    _ => "新規タブ".to_string(),
                }
            }
            Hover::TabList => format!("すべてのタブ ({} 個)", self.docs.len()),
            Hover::SaveBtn | Hover::SaveAsBtn => {
                let (label, cmd) = if h == Hover::SaveBtn {
                    ("保存", crate::menu::Cmd::Save)
                } else {
                    ("名前を付けて保存", crate::menu::Cmd::SaveAs)
                };
                match crate::shortcut::key_for(&self.settings.shortcuts, cmd) {
                    Some(k) if !k.is_empty() => format!("{label} ({k})"),
                    _ => label.to_string(),
                }
            }
            Hover::Tab(i) => {
                let d = self.docs.get(i)?;
                match &d.path {
                    Some(p) => crate::doc::display_safe(&p.display().to_string()),
                    None => {
                        let t = d.title();
                        if t == "無題" { "未保存".into() } else { format!("{t}(未保存)") }
                    }
                }
            }
            Hover::Outline(i) => self.outline_tip(i)?,
            Hover::SbTab(_) | Hover::SbRow(_) => self.sidebar_tip(h)?,
            Hover::Status(StatusHit::Eol) => {
                let d = self.doc();
                let e = match d.meta.line_ending {
                    sobapad_core::file::LineEnding::Crlf => "CRLF",
                    sobapad_core::file::LineEnding::Lf => "LF",
                    sobapad_core::file::LineEnding::Cr => "CR",
                };
                if d.meta.mixed_line_endings {
                    format!("開いたファイルには複数種類の改行が混在していました。保存すると {e} に統一されます")
                } else {
                    format!("改行コード: {e}(クリックで変更)")
                }
            }
            Hover::Status(k) => match k {
                StatusHit::Top => "常に手前に表示・ウィンドウの透明度 (Ctrl+Shift+Q で手前表示の切り替え)",
                StatusHit::Assist => "入力補助(補完ポップアップ・括弧の自動補完)の設定",
                StatusHit::Wrap => "折り返しと桁ガイド(Alt+Z で折り返しの切り替え)",
                StatusHit::Count => "文字数(クリックで詳細: バイト数・原稿用紙換算など)",
                StatusHit::Theme => "配色テーマ (Ctrl+Shift+Y)",
                StatusHit::Font => "フォント設定",
                StatusHit::Marks => "改行・空白・タブの表示を切り替え (Ctrl+Shift+M)",
                StatusHit::Sidebar => "サイドバー(開いているファイルとフォルダ) (Ctrl+B)",
                StatusHit::Outline => "アウトライン(見出し・関数の一覧)の表示切り替え。Ctrl+Shift+O で見出し・関数へ移動",
                StatusHit::Settings => "設定 (Ctrl+,)",
                StatusHit::Tail => "末尾追従(tail)モード中(クリックで解除)",
                StatusHit::Indent => "インデント設定(タブ幅・スペース/タブの切り替え・一括変換)",
                StatusHit::MacroRec => "キーマクロ記録中(クリックまたは Ctrl+Shift+R で記録終了)",
                StatusHit::Split => "画面分割(左右・上下・解除・同期スクロール)",
                StatusHit::More => "幅が足りず隠れている項目",
                StatusHit::Lang => "言語(クリックで手動切り替え)",
                StatusHit::Encoding | StatusHit::Eol => return None,
            }
            .to_string(),
            _ => return None,
        };
        Some(text)
    }

    /// ホバー先が変わったとき: ツールチップを隠して遅延タイマーを張り直し、☰ の背景を段階的に変える
    pub fn on_hover_changed(&mut self, old: Hover) {
        self.tip = false;
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIP_TIMER);
            if self.tooltip_text(self.hover).is_some() {
                SetTimer(Some(self.hwnd), TIP_TIMER, 500, None);
            }
            if (old == Hover::Menu) != (self.hover == Hover::Menu) {
                SetTimer(Some(self.hwnd), FADE_TIMER, 16, None);
            }
        }
    }

    pub fn hide_tip(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIP_TIMER);
        }
        if self.tip {
            self.tip = false;
            self.invalidate();
        }
    }

    /// UI 用タイマー(2: ☰ の背景のフェード 0.12 秒、3: ツールチップの表示遅延)
    pub fn ui_timer(&mut self, id: usize) {
        match id {
            FADE_TIMER => {
                let target = if self.hover == Hover::Menu { 1.0 } else { 0.0 };
                let step = 16.0 / 120.0;
                let diff: f32 = target - self.menu_fade;
                if diff.abs() <= step {
                    self.menu_fade = target;
                    unsafe {
                        let _ = KillTimer(Some(self.hwnd), FADE_TIMER);
                    }
                } else {
                    self.menu_fade += step * diff.signum();
                }
                self.invalidate();
            }
            TIP_TIMER => {
                unsafe {
                    let _ = KillTimer(Some(self.hwnd), TIP_TIMER);
                }
                if self.tooltip_text(self.hover).is_some() {
                    self.tip = true;
                    self.invalidate();
                }
            }
            _ => {}
        }
    }

    /// ツールチップ(カーソルの下側。下端に近ければ上側)
    pub fn draw_tooltip(&self, rt: &ID2D1HwndRenderTarget, p: &Pal) {
        if !self.tip {
            return;
        }
        let Some(text) = self.tooltip_text(self.hover) else {
            return;
        };
        let sc = self.g.scale;
        let (cw, ch) = (self.client_width(), self.client_height());
        let (w, h) = (self.ui_width(&text) + 16.0 * sc, 26.0 * sc);
        let x = (self.mouse.0 + 12.0 * sc)
            .min(cw - w - 4.0 * sc)
            .max(4.0 * sc);
        let below = self.mouse.1 + 22.0 * sc;
        let y = if below + h > ch {
            self.mouse.1 - h - 8.0 * sc
        } else {
            below
        };
        unsafe {
            let br = |c: u32| rt.CreateSolidColorBrush(&rgb(c, 1.0), None).unwrap();
            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: x,
                    top: y,
                    right: x + w,
                    bottom: y + h,
                },
                radiusX: 4.0 * sc,
                radiusY: 4.0 * sc,
            };
            rt.FillRoundedRectangle(&rr, &br(p.surface));
            rt.DrawRoundedRectangle(&rr, &br(p.border), 1.0, None);
            self.ui_text(rt, &text, x + 8.0 * sc, y + h / 2.0, &br(p.text));
        }
    }
}
