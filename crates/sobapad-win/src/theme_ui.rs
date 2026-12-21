//! 配色テーマの選択パネル(現行版 theme-panel.ts と同じ仕様)。
//! 候補に触れると見本枠だけが切り替わり、クリックで初めてアプリ全体に適用する。
//! 自分用テーマは「このテーマを複製して編集」→ JSON を編集 →「再読み込み」で作る。
//! 画面右上に浮かぶパネルで、閉じるまで本文の操作を妨げない。

use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;

use crate::app::App;
use crate::gfx::{Pal, pal, rgb};
use crate::hover::CursorKind;
use crate::theme;

#[derive(Default)]
pub struct ThemePanel {
    pub open: bool,
    /// ホバー中の行(見本に出す)。None なら適用中のテーマを見本にする
    hover_row: Option<usize>,
    hover_btn: Option<usize>,
    scroll: f32,
    note: String,
    errors: Vec<String>,
}

const BUTTONS: [&str; 3] = [
    "このテーマを複製して編集",
    "テーマフォルダを開く",
    "再読み込み",
];

/// 見本の本文(現行版と同じ)。[種類, 文字] の並び。種類は色の系統(var/fn に sel・match が付くと選択・検索一致の見本)
type Tok = (&'static str, &'static str);
const SAMPLE: [&[Tok]; 8] = [
    &[("com", "// 配色の見本")],
    &[
        ("kw", "import"),
        ("", " { open } "),
        ("kw", "from"),
        ("", " "),
        ("str", "\"./file\""),
        ("", ";"),
    ],
    &[
        ("kw", "const"),
        ("", " "),
        ("var sel", "limit"),
        ("", ": "),
        ("ty", "number"),
        ("op", " = "),
        ("num", "100"),
        ("", ";"),
    ],
    &[
        ("kw", "function"),
        ("", " "),
        ("fn match", "greet"),
        ("", "("),
        ("prop", "name"),
        ("", ": "),
        ("ty", "string"),
        ("", ") {"),
    ],
    &[
        ("", "  "),
        ("kw", "return"),
        ("", " "),
        ("str", "\"こんにちは, \""),
        ("op", " + "),
        ("var", "name"),
        ("caret", ""),
        ("", ";"),
    ],
    &[("", "}")],
    &[
        ("tag", "<div"),
        ("", " "),
        ("attr", "class"),
        ("op", "="),
        ("str", "\"note\""),
        ("tag", ">"),
        ("", "本文"),
        ("tag", "</div>"),
    ],
    &[("inv", "let x = ;"), ("", "  "), ("com", "// エラー箇所")],
];
const ACTIVE_LINE: usize = 4;

#[derive(Clone, Copy)]
struct Cell(f32, f32, f32, f32);

impl Cell {
    fn has(&self, x: f32, y: f32) -> bool {
        x >= self.0 && x < self.2 && y >= self.1 && y < self.3
    }
    fn d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.0,
            top: self.1,
            right: self.2,
            bottom: self.3,
        }
    }
}

struct Geo {
    panel: Cell,
    close: Cell,
    frame: Cell,
    list: Cell,
    row_h: f32,
    buttons: [Cell; 3],
    note_y: f32,
    errors_y: f32,
    inner_w: f32,
}

impl App {
    fn row_count(&self) -> usize {
        1 + self.themes.len()
    }

    fn row_id(&self, i: usize) -> String {
        if i == 0 {
            "auto".into()
        } else {
            self.themes[i - 1].id.clone()
        }
    }

    fn pal_of_id(&self, id: &str) -> Pal {
        let (dark, custom) = theme::initial(&self.themes, id, crate::app::system_dark());
        custom.unwrap_or_else(|| pal(dark))
    }

    pub(crate) fn wrap_layout(&self, s: &str, w: f32) -> IDWriteTextLayout {
        let u: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            self.g
                .dw
                .as_ref()
                .unwrap()
                .CreateTextLayout(&u, self.g.small_fmt.as_ref().unwrap(), w, 1.0e6)
                .unwrap()
        }
    }

    pub(crate) fn wrap_height(&self, s: &str, w: f32) -> f32 {
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe {
            let _ = self.wrap_layout(s, w).GetMetrics(&mut m);
        }
        m.height
    }

    fn theme_geo(&self) -> Geo {
        let sc = self.g.scale;
        let w = (400.0 * sc).min(self.client_width() - 16.0 * sc);
        let x1 = self.client_width() - 8.0 * sc;
        let (x0, y0) = (x1 - w, 8.0 * sc);
        let (padx, inner_w) = (14.0 * sc, w - 28.0 * sc);
        let close = Cell(
            x1 - padx - 22.0 * sc,
            y0 + 10.0 * sc,
            x1 - padx,
            y0 + 34.0 * sc,
        );
        // 見本枠: タブ列 24 + コード 8 行 + 余白 8 + ステータス 22
        let frame_h = 24.0 * sc + 8.0 * self.g.lh + 8.0 * sc + 22.0 * sc;
        let ft = y0 + 12.0 * sc + 24.0 * sc + 8.0 * sc;
        let frame = Cell(x0 + padx, ft, x1 - padx, ft + frame_h);
        // 操作ボタン(幅が足りなければ折り返す)
        let (bh, bgap) = (26.0 * sc, 6.0 * sc);
        let mut rel = [Cell(0.0, 0.0, 0.0, 0.0); 3];
        let (mut bx, mut by) = (0.0f32, 0.0f32);
        for (i, t) in BUTTONS.iter().enumerate() {
            let bw = self.ui_width(t) + 24.0 * sc;
            if bx > 0.0 && bx + bw > inner_w {
                bx = 0.0;
                by += bh + bgap;
            }
            rel[i] = Cell(bx, by, bx + bw, by + bh);
            bx += bw + bgap;
        }
        let actions_h = by + bh;
        // 下に続く文(メモ・エラー)の高さ
        let note_h = if self.tui.note.is_empty() {
            0.0
        } else {
            self.wrap_height(&self.tui.note, inner_w) + 6.0 * sc
        };
        let err_h: f32 = self
            .tui
            .errors
            .iter()
            .map(|e| self.wrap_height(&format!("⚠ {e}"), inner_w) + 4.0 * sc)
            .sum();
        // 一覧の高さ: 最大 360。画面が低いときは収まる分だけ(最低 3 行)
        let row_h = 30.0 * sc;
        let fixed =
            (ft - y0) + frame_h + 8.0 * sc + 10.0 * sc + actions_h + note_h + err_h + 12.0 * sc;
        let room = self.client_height() - self.g.bot_px - 8.0 * sc - y0 - fixed;
        let list_h = (self.row_count() as f32 * row_h)
            .min(360.0 * sc)
            .min(room.max(row_h * 3.0));
        let lt = frame.3 + 8.0 * sc;
        let list = Cell(x0 + padx, lt, x1 - padx, lt + list_h);
        let ay = list.3 + 10.0 * sc;
        let buttons = rel.map(|c| Cell(x0 + padx + c.0, ay + c.1, x0 + padx + c.2, ay + c.3));
        let note_y = ay + actions_h + 6.0 * sc;
        let errors_y = note_y + note_h;
        let bottom = errors_y + err_h + 12.0 * sc;
        Geo {
            panel: Cell(x0, y0, x1, bottom.max(errors_y)),
            close,
            frame,
            list,
            row_h,
            buttons,
            note_y,
            errors_y,
            inner_w,
        }
    }

    fn list_max_scroll(&self, g: &Geo) -> f32 {
        (self.row_count() as f32 * g.row_h - (g.list.3 - g.list.1)).max(0.0)
    }

    // ---- 開閉と適用 ----
    pub fn toggle_theme_panel(&mut self) {
        if self.tui.open {
            self.close_theme_panel();
            return;
        }
        self.close_font_panel();
        self.tui = ThemePanel {
            open: true,
            ..Default::default()
        };
        self.reload_themes();
        // 適用中のテーマが見える位置までスクロール
        let g = self.theme_geo();
        let cur = (0..self.row_count())
            .find(|&i| self.row_id(i) == self.settings.theme)
            .unwrap_or(0);
        let want = (cur as f32 + 1.0) * g.row_h - (g.list.3 - g.list.1);
        self.tui.scroll = want.clamp(0.0, self.list_max_scroll(&g));
        self.invalidate();
    }

    pub fn close_theme_panel(&mut self) {
        self.tui.open = false;
        self.invalidate();
    }

    fn commit_theme(&mut self, id: &str) {
        self.settings.theme = id.to_string();
        let _ = sobapad_core::settings::write_settings(&self.data_dir, &self.settings);
        self.apply_theme();
        self.invalidate();
    }

    /// フォルダ内の JSON を読み直して反映する(エラーは一覧の下に出す)
    fn reload_themes(&mut self) {
        let (all, errors) = theme::load_report(&self.data_dir);
        self.themes = all;
        self.tui.errors = errors;
        let n = self.themes.iter().filter(|t| t.user).count();
        self.tui.note = format!("ユーザーテーマ {n} 件を読み込みました");
        self.apply_theme();
        self.invalidate();
    }

    fn open_themes_folder(&mut self) {
        let dir = self.data_dir.join("themes");
        let r = std::fs::create_dir_all(&dir).and_then(|_| {
            std::process::Command::new(sobapad_core::explorer::system_exe("explorer.exe"))
                .arg(&dir)
                .spawn()
                .map(|_| ())
        });
        if let Err(e) = r {
            self.tui.note = format!("開けません: {e}");
        }
    }

    fn copy_current_theme(&mut self) {
        let Some(def) = theme::resolve(
            &self.themes,
            &self.settings.theme,
            crate::app::system_dark(),
        ) else {
            return;
        };
        let [ui, ed, syn] = theme::merged(def, &self.themes);
        let id = format!("my-{}", def.id);
        let json = serde_json::to_string_pretty(&serde_json::json!({
            "id": id,
            "name": format!("{}(コピー)", def.name),
            "dark": def.dark,
            "ui": ui,
            "editor": ed,
            "syntax": syn,
        }))
        .unwrap_or_default();
        let dir = self.data_dir.join("themes");
        match sobapad_core::themes::save_new(&dir, &id, &json) {
            Ok(file) => {
                self.open_themes_folder();
                self.tui.note = format!(
                    "{file} を作成しました。色を書き換えて保存し、「再読み込み」を押してください(変えたい色だけ残しても構いません)"
                );
            }
            Err(e) => self.tui.note = format!("作成できません: {e}"),
        }
    }

    // ---- 入力 ----
    pub fn theme_has(&self, x: f32, y: f32) -> bool {
        self.tui.open && self.theme_geo().panel.has(x, y)
    }

    pub fn theme_click(&mut self, x: f32, y: f32) -> bool {
        if !self.theme_has(x, y) {
            return false;
        }
        let g = self.theme_geo();
        if g.close.has(x, y) {
            self.close_theme_panel();
        } else if g.list.has(x, y) {
            let i = ((y - g.list.1 + self.tui.scroll) / g.row_h) as usize;
            if i < self.row_count() {
                let id = self.row_id(i);
                self.commit_theme(&id);
            }
        } else if let Some(b) = g.buttons.iter().position(|c| c.has(x, y)) {
            match b {
                0 => self.copy_current_theme(),
                1 => self.open_themes_folder(),
                _ => self.reload_themes(),
            }
            self.invalidate();
        }
        true
    }

    /// マウス移動: 触れた行を見本に出す。パネルの外へ出たら適用中のテーマに戻す
    pub fn theme_hover(&mut self, x: f32, y: f32) {
        if !self.tui.open {
            return;
        }
        let g = self.theme_geo();
        let row = g
            .list
            .has(x, y)
            .then(|| ((y - g.list.1 + self.tui.scroll) / g.row_h) as usize)
            .filter(|&i| i < self.row_count());
        let btn = g.buttons.iter().position(|c| c.has(x, y));
        if (row, btn) != (self.tui.hover_row, self.tui.hover_btn) {
            self.tui.hover_row = row;
            self.tui.hover_btn = btn;
            self.invalidate();
        }
    }

    pub fn theme_leave(&mut self) {
        if self.tui.open && (self.tui.hover_row, self.tui.hover_btn) != (None, None) {
            self.tui.hover_row = None;
            self.tui.hover_btn = None;
            self.invalidate();
        }
    }

    pub fn theme_wheel(&mut self, rows: isize) -> bool {
        if !self.tui.open {
            return false;
        }
        let (x, y) = self.mouse;
        let g = self.theme_geo();
        if !g.list.has(x, y) {
            return self.theme_has(x, y);
        }
        let max = self.list_max_scroll(&g);
        self.tui.scroll = (self.tui.scroll + rows as f32 * 10.0 * self.g.scale).clamp(0.0, max);
        self.invalidate();
        true
    }

    pub fn theme_cursor(&self, x: f32, y: f32) -> Option<CursorKind> {
        if !self.theme_has(x, y) {
            return None;
        }
        let g = self.theme_geo();
        let hand = g.close.has(x, y) || g.list.has(x, y) || g.buttons.iter().any(|c| c.has(x, y));
        Some(if hand {
            CursorKind::Hand
        } else {
            CursorKind::Arrow
        })
    }

    // ---- 描画 ----
    pub fn draw_theme_panel(&self, rt: &ID2D1HwndRenderTarget, p: &Pal) {
        if !self.tui.open {
            return;
        }
        let (g, sc) = (self.theme_geo(), self.g.scale);
        let br = |c: u32, a: f32| unsafe { rt.CreateSolidColorBrush(&rgb(c, a), None).unwrap() };
        let (b_text, b_muted, b_border, b_accent, b_surface) = (
            br(p.text, 1.0),
            br(p.muted, 1.0),
            br(p.border, 1.0),
            br(p.accent, 1.0),
            br(p.surface, 1.0),
        );
        let (x0, y0) = (g.panel.0, g.panel.1);
        unsafe {
            // 影と本体
            let rr = |c: Cell, r: f32| D2D1_ROUNDED_RECT {
                rect: c.d2d(),
                radiusX: r * sc,
                radiusY: r * sc,
            };
            rt.FillRoundedRectangle(
                &rr(
                    Cell(
                        g.panel.0 + 2.0 * sc,
                        g.panel.1 + 4.0 * sc,
                        g.panel.2 + 2.0 * sc,
                        g.panel.3 + 4.0 * sc,
                    ),
                    8.0,
                ),
                &br(0x000000, 0.22),
            );
            rt.FillRoundedRectangle(&rr(g.panel, 8.0), &b_surface);
            rt.DrawRoundedRectangle(&rr(g.panel, 8.0), &b_border, 1.0, None);

            // 見出し
            let hy = y0 + 22.0 * sc;
            let tw = self.ui_text(rt, "配色テーマ", x0 + 14.0 * sc, hy, &b_text);
            self.small_text(
                rt,
                "触れると見本に表示 / クリックで適用",
                x0 + 14.0 * sc + tw + 10.0 * sc,
                hy,
                &b_muted,
            );
            self.ui_text(
                rt,
                "\u{00d7}",
                (g.close.0 + g.close.2) / 2.0 - 4.0 * sc,
                (g.close.1 + g.close.3) / 2.0,
                &b_muted,
            );

            self.draw_sample(rt, &g, &rr(g.frame, 6.0));

            // 一覧
            rt.PushAxisAlignedClip(&g.list.d2d(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            let first = (self.tui.scroll / g.row_h) as usize;
            for i in first..self.row_count() {
                let top = g.list.1 + i as f32 * g.row_h - self.tui.scroll;
                if top >= g.list.3 {
                    break;
                }
                let row = Cell(g.list.0, top, g.list.2, top + g.row_h);
                let id = self.row_id(i);
                if self.tui.hover_row == Some(i) {
                    rt.FillRectangle(&row.d2d(), &b_border);
                }
                if id == self.settings.theme {
                    rt.FillRectangle(
                        &Cell(row.0, row.1, row.0 + 3.0 * sc, row.3).d2d(),
                        &b_accent,
                    );
                }
                let yc = (row.1 + row.3) / 2.0;
                let name = if i == 0 {
                    "OS に合わせる"
                } else {
                    self.themes[i - 1].name.as_str()
                };
                self.ui_text(rt, name, row.0 + 8.0 * sc, yc, &b_text);
                let tag = if i == 0 {
                    "ライト/ダーク自動"
                } else if self.themes[i - 1].user {
                    "ユーザー"
                } else {
                    ""
                };
                let tag_w = if tag.is_empty() {
                    0.0
                } else {
                    self.small_width(tag) + 8.0 * sc
                };
                if !tag.is_empty() {
                    self.small_text(rt, tag, row.2 - 8.0 * sc - tag_w + 8.0 * sc, yc, &b_muted);
                }
                // 見本の色
                let sw = Cell(
                    row.0 + 8.0 * sc + 150.0 * sc + 8.0 * sc,
                    yc - 8.0 * sc,
                    row.2 - 8.0 * sc - tag_w,
                    yc + 8.0 * sc,
                );
                if sw.2 > sw.0 {
                    let pp = self.pal_of_id(&id);
                    let cols = [
                        pp.ed_bg, pp.ed_fg, pp.syn[0], pp.syn[1], pp.syn[2], pp.syn[3], pp.syn[4],
                    ];
                    let cw = (sw.2 - sw.0) / cols.len() as f32;
                    for (k, c) in cols.iter().enumerate() {
                        rt.FillRectangle(
                            &Cell(sw.0 + cw * k as f32, sw.1, sw.0 + cw * (k + 1) as f32, sw.3)
                                .d2d(),
                            &br(*c, 1.0),
                        );
                    }
                    rt.DrawRoundedRectangle(&rr(sw, 3.0), &b_border, 1.0, None);
                }
            }
            rt.PopAxisAlignedClip();
            rt.DrawRoundedRectangle(&rr(g.list, 6.0), &b_border, 1.0, None);

            // 操作ボタン
            for (i, c) in g.buttons.iter().enumerate() {
                let hot = self.tui.hover_btn == Some(i);
                rt.FillRoundedRectangle(
                    &rr(*c, 4.0),
                    &if hot {
                        br(p.border, 1.0)
                    } else {
                        br(p.bg, 1.0)
                    },
                );
                rt.DrawRoundedRectangle(&rr(*c, 4.0), &b_border, 1.0, None);
                self.ui_text(rt, BUTTONS[i], c.0 + 12.0 * sc, (c.1 + c.3) / 2.0, &b_text);
            }

            // メモとエラー
            let mut y = g.note_y;
            if !self.tui.note.is_empty() {
                rt.DrawTextLayout(
                    windows_numerics::Vector2 {
                        X: x0 + 14.0 * sc,
                        Y: y,
                    },
                    &self.wrap_layout(&self.tui.note, g.inner_w),
                    &b_muted,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }
            y = g.errors_y;
            let red = br(0xc42b1c, 1.0);
            for e in &self.tui.errors {
                let s = format!("⚠ {e}");
                rt.DrawTextLayout(
                    windows_numerics::Vector2 {
                        X: x0 + 14.0 * sc,
                        Y: y,
                    },
                    &self.wrap_layout(&s, g.inner_w),
                    &red,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
                y += self.wrap_height(&s, g.inner_w) + 4.0 * sc;
            }
        }
    }

    /// 見本枠: タブ・行番号・構文色・選択・検索一致・カーソル行・ステータスバーを一度に確認できる
    fn draw_sample(&self, rt: &ID2D1HwndRenderTarget, g: &Geo, frame: &D2D1_ROUNDED_RECT) {
        let sc = self.g.scale;
        let id = match self.tui.hover_row {
            Some(i) => self.row_id(i),
            None => self.settings.theme.clone(),
        };
        let pp = self.pal_of_id(&id);
        let br = |c: u32, a: f32| unsafe { rt.CreateSolidColorBrush(&rgb(c, a), None).unwrap() };
        let f = g.frame;
        let (lh, ty) = (self.g.lh, self.g.ty);
        unsafe {
            rt.FillRoundedRectangle(frame, &br(pp.bg, 1.0));
            rt.PushAxisAlignedClip(&f.d2d(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            // タブ列
            let tabs_h = 24.0 * sc;
            let mut tx = f.0 + 6.0 * sc;
            for (k, name) in ["main.ts", "memo.md"].iter().enumerate() {
                let w = self.small_width(name) + 20.0 * sc;
                let tab = Cell(tx, f.1 + 4.0 * sc, tx + w, f.1 + tabs_h);
                if k == 0 {
                    rt.FillRectangle(&tab.d2d(), &br(pp.surface, 1.0));
                    rt.FillRectangle(
                        &Cell(tab.0, tab.1, tab.2, tab.1 + 2.0 * sc).d2d(),
                        &br(pp.accent, 1.0),
                    );
                }
                self.small_text(
                    rt,
                    name,
                    tab.0 + 10.0 * sc,
                    (tab.1 + tab.3) / 2.0 + sc,
                    &br(if k == 0 { pp.text } else { pp.muted }, 1.0),
                );
                tx += w + 2.0 * sc;
            }
            // コード
            let code_top = f.1 + tabs_h;
            let code_bot = code_top + 8.0 * lh + 8.0 * sc;
            rt.FillRectangle(
                &Cell(f.0, code_top, f.2, code_bot).d2d(),
                &br(pp.ed_bg, 1.0),
            );
            let gut_w = 36.0 * sc;
            for (n, line) in SAMPLE.iter().enumerate() {
                let y = code_top + 4.0 * sc + n as f32 * lh;
                if n == ACTIVE_LINE {
                    rt.FillRectangle(
                        &Cell(f.0, y, f.2, y + lh).d2d(),
                        &br(pp.active.0, pp.active.1),
                    );
                }
                let num = (n + 1).to_string();
                self.small_text(
                    rt,
                    &num,
                    f.0 + gut_w - 8.0 * sc - self.small_width(&num),
                    y + lh / 2.0,
                    &br(pp.gut_fg, 1.0),
                );
                let mut x = f.0 + gut_w + 8.0 * sc;
                for (kind, text) in line.iter() {
                    if *kind == "caret" {
                        rt.FillRectangle(
                            &Cell(x, y + 2.0 * sc, x + 2.0 * sc, y + lh - 2.0 * sc).d2d(),
                            &br(pp.caret, 1.0),
                        );
                        continue;
                    }
                    let l = self.layout(text);
                    let mut m = DWRITE_TEXT_METRICS::default();
                    let _ = l.GetMetrics(&mut m);
                    m.width = m.widthIncludingTrailingWhitespace;
                    if kind.contains("sel") {
                        rt.FillRectangle(&Cell(x, y, x + m.width, y + lh).d2d(), &br(pp.sel, 1.0));
                    } else if kind.contains("match") {
                        rt.FillRectangle(
                            &Cell(x, y, x + m.width, y + lh).d2d(),
                            &br(pp.match_bg, 1.0),
                        );
                    }
                    let head = kind.split(' ').next().unwrap_or("");
                    let idx = match head {
                        "kw" => Some(0),
                        "str" => Some(1),
                        "num" => Some(2),
                        "com" => Some(3),
                        "fn" => Some(4),
                        "ty" => Some(5),
                        "prop" => Some(6),
                        "var" => Some(7),
                        "op" => Some(8),
                        "tag" => Some(9),
                        "attr" => Some(10),
                        _ => None,
                    };
                    if head == "com" {
                        let _ = l.SetFontStyle(
                            DWRITE_FONT_STYLE_ITALIC,
                            DWRITE_TEXT_RANGE {
                                startPosition: 0,
                                length: text.encode_utf16().count() as u32,
                            },
                        );
                    }
                    let brush = idx.map_or_else(|| br(pp.ed_fg, 1.0), |i| br(pp.syn[i], 1.0));
                    rt.DrawTextLayout(
                        windows_numerics::Vector2 { X: x, Y: y + ty },
                        &l,
                        &brush,
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                    );
                    if head == "inv" {
                        // エラー箇所は赤い下線
                        rt.FillRectangle(
                            &Cell(x, y + lh - 3.0 * sc, x + m.width, y + lh - 2.0 * sc).d2d(),
                            &br(0xe5484d, 1.0),
                        );
                    }
                    x += m.width;
                }
            }
            // ステータスバー
            let st_top = code_bot;
            rt.FillRectangle(
                &Cell(f.0, st_top, f.2, st_top + 1.0).d2d(),
                &br(pp.border, 1.0),
            );
            let yc = (st_top + f.3) / 2.0;
            let muted = br(pp.muted, 1.0);
            self.small_text(rt, "行 5, 列 31", f.0 + 8.0 * sc, yc, &muted);
            let mut rx = f.2 - 8.0 * sc;
            for t in ["LF", "UTF-8", "TypeScript"] {
                rx -= self.small_width(t);
                self.small_text(rt, t, rx, yc, &muted);
                rx -= 12.0 * sc;
            }
            rt.PopAxisAlignedClip();
            rt.DrawRoundedRectangle(frame, &br(pp.border, 1.0), 1.0, None);
        }
    }
}

impl App {
    /// 配色パネルの一覧のスクロールバー用の情報(単位は px)
    pub(crate) fn theme_bar(&self) -> Option<crate::vscroll::Bar> {
        if !self.tui.open {
            return None;
        }
        let g = self.theme_geo();
        let total = self.row_count() as f32 * g.row_h;
        let view = g.list.3 - g.list.1;
        (total > view + 1.0).then_some(crate::vscroll::Bar {
            right: g.list.2,
            top: g.list.1,
            bottom: g.list.3,
            total,
            view,
            off: self.tui.scroll,
        })
    }

    pub(crate) fn theme_bar_set(&mut self, off: f32) {
        let g = self.theme_geo();
        self.tui.scroll = off.clamp(0.0, self.list_max_scroll(&g));
        self.invalidate();
    }
}
