//! キーボードショートカットの設定画面(現行版 shortcuts-panel.ts と同じ操作)。
//! キーの欄をクリック → 新しいキーを押す。Esc で取消、Backspace / Delete で割り当てなし。
//! すでに使われているキーは、確認のうえで付け替える。

use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

use crate::app::App;
use crate::gfx::{Pal, rgb};
use crate::shortcut;

#[derive(Default)]
pub struct ShortcutPanel {
    pub open: bool,
    scroll: f32,
    /// キーを記録中のコマンド(`shortcut::commands()` の番号)
    rec: Option<usize>,
    msg: String,
}

#[derive(Clone, Copy, Default)]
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Hit {
    Close,
    Key(usize),
    Reset(usize),
    ResetAll,
}

struct Lay {
    boxr: Cell,
    list: Cell,
    row_h: f32,
    reset_all: Cell,
    max_scroll: f32,
}

impl App {
    fn sc_lay(&self) -> Lay {
        let sc = self.g.scale;
        let w = (620.0 * sc).min(self.client_width() * 0.92);
        let x0 = (self.client_width() - w) / 2.0;
        let y0 = self.client_height() * 0.08;
        let boxr = Cell(x0, y0, x0 + w, y0 + self.client_height() * 0.84);
        let list = Cell(boxr.0, boxr.1 + 44.0 * sc, boxr.2, boxr.3 - 48.0 * sc);
        let row_h = 36.0 * sc;
        let n = shortcut::commands().count() as f32;
        let bw = self.ui_width("すべて初期値に戻す") + 24.0 * sc;
        Lay {
            boxr,
            list,
            row_h,
            reset_all: Cell(
                boxr.2 - 16.0 * sc - bw,
                boxr.3 - 40.0 * sc,
                boxr.2 - 16.0 * sc,
                boxr.3 - 12.0 * sc,
            ),
            max_scroll: (n * row_h - (list.3 - list.1)).max(0.0),
        }
    }

    /// 行ごとの欄: (キーの欄, 初期値に戻すボタン)
    fn sc_row_cells(&self, l: &Lay, i: usize) -> (Cell, Cell) {
        let sc = self.g.scale;
        let top = l.list.1 + i as f32 * l.row_h - self.scut.scroll;
        let key = Cell(
            l.boxr.2 - 16.0 * sc - 150.0 * sc,
            top + 5.0 * sc,
            l.boxr.2 - 16.0 * sc,
            top + l.row_h - 5.0 * sc,
        );
        let reset = Cell(
            key.0 - 8.0 * sc - 100.0 * sc,
            key.1,
            key.0 - 8.0 * sc,
            key.3,
        );
        (key, reset)
    }

    fn sc_hit(&self, x: f32, y: f32) -> Option<Hit> {
        let l = self.sc_lay();
        let sc = self.g.scale;
        if Cell(
            l.boxr.2 - 36.0 * sc,
            l.boxr.1 + 8.0 * sc,
            l.boxr.2 - 8.0 * sc,
            l.boxr.1 + 36.0 * sc,
        )
        .has(x, y)
        {
            return Some(Hit::Close);
        }
        if l.reset_all.has(x, y) {
            return Some(Hit::ResetAll);
        }
        if !l.list.has(x, y) {
            return None;
        }
        for (i, (id, _)) in shortcut::commands().enumerate() {
            let (key, reset) = self.sc_row_cells(&l, i);
            if key.has(x, y) {
                return Some(Hit::Key(i));
            }
            let changed =
                shortcut::effective(&self.settings.shortcuts, id) != shortcut::default_of(id);
            if changed && reset.has(x, y) {
                return Some(Hit::Reset(i));
            }
        }
        None
    }

    pub fn open_shortcuts(&mut self) {
        self.close_theme_panel();
        self.close_font_panel();
        self.scut = ShortcutPanel {
            open: true,
            ..Default::default()
        };
        self.invalidate();
    }

    pub fn close_shortcuts(&mut self) {
        self.scut.open = false;
        self.scut.rec = None;
        self.invalidate();
    }

    fn sc_save(&mut self) {
        let _ = sobapad_core::settings::write_settings(&self.data_dir, &self.settings);
    }

    fn sc_title(id: &str) -> &'static str {
        shortcut::commands()
            .find(|(i, _)| *i == id)
            .map_or("", |(_, t)| t)
    }

    /// 割り当てる。すでに他のコマンドが使っていれば、確認のうえで付け替える
    fn sc_assign(&mut self, id: &str, chord: &str) {
        if !chord.is_empty()
            && let Some(other) = shortcut::holder(&self.settings.shortcuts, chord)
            && other != id
        {
            let ask = format!(
                "「{chord}」は、すでに「{}」に割り当てられています。\nこちらに付け替えますか?(元のコマンドは割り当てなしになります)",
                Self::sc_title(other)
            );
            if !crate::dialogs::confirm(self.hwnd, &ask) {
                return;
            }
            shortcut::set(&mut self.settings.shortcuts, other, "");
        }
        shortcut::set(&mut self.settings.shortcuts, id, chord);
        self.sc_save();
        self.scut.msg = if chord.is_empty() {
            format!("「{}」の割り当てを外しました", Self::sc_title(id))
        } else {
            format!("「{}」に {chord} を割り当てました", Self::sc_title(id))
        };
    }

    // ---- 入力 ----
    pub fn shortcut_click(&mut self, x: f32, y: f32) -> bool {
        if !self.scut.open {
            return false;
        }
        let hit = self.sc_hit(x, y);
        let was_recording = self.scut.rec.take().is_some();
        match hit {
            Some(Hit::Close) => self.close_shortcuts(),
            Some(Hit::Key(i)) => {
                self.scut.rec = Some(i);
                self.scut.msg = String::new();
            }
            Some(Hit::Reset(i)) => {
                if let Some((id, _)) = shortcut::commands().nth(i) {
                    self.sc_assign(id, shortcut::default_of(id));
                }
            }
            Some(Hit::ResetAll) => {
                if crate::dialogs::confirm(
                    self.hwnd,
                    "すべてのショートカットを初期値に戻します。よろしいですか?",
                ) {
                    self.settings.shortcuts.clear();
                    self.sc_save();
                    self.scut.msg = "すべて初期値に戻しました".into();
                }
            }
            None => {
                if !was_recording && !self.sc_lay().boxr.has(x, y) {
                    self.close_shortcuts();
                }
            }
        }
        self.invalidate();
        true
    }

    /// キー入力。記録中は押されたキーを割り当てとして受け取る。常に処理済みとして扱う(モーダル)
    pub fn shortcut_key(&mut self, vk: u16) {
        let down = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) } < 0;
        let (ctrl, alt, shift) = (down(VK_CONTROL), down(VK_MENU), down(VK_SHIFT));
        let plain = !ctrl && !alt && !shift;
        let k = VIRTUAL_KEY(vk);
        let Some(i) = self.scut.rec else {
            if k == VK_ESCAPE {
                self.close_shortcuts();
            }
            return;
        };
        if matches!(k, VK_CONTROL | VK_SHIFT | VK_MENU | VK_LWIN | VK_RWIN) {
            return; // 修飾キーだけ。続きを待つ
        }
        let Some((id, _)) = shortcut::commands().nth(i) else {
            return;
        };
        if k == VK_ESCAPE && plain {
            self.scut.msg = "取り消しました".into();
            self.scut.rec = None;
        } else if matches!(k, VK_BACK | VK_DELETE) && plain {
            self.scut.rec = None;
            self.sc_assign(id, "");
        } else {
            match shortcut::chord(vk, ctrl, alt, shift) {
                None => self.scut.msg = "このキーは割り当てできません".into(),
                Some(c) => match shortcut::validate(&c) {
                    Err(e) => self.scut.msg = format!("「{c}」は使えません: {e}"),
                    Ok(()) => {
                        self.scut.rec = None;
                        self.sc_assign(id, &c);
                    }
                },
            }
        }
        self.invalidate();
    }

    pub fn shortcut_wheel(&mut self, rows: isize) -> bool {
        if !self.scut.open {
            return false;
        }
        let l = self.sc_lay();
        self.scut.scroll =
            (self.scut.scroll + rows as f32 * 12.0 * self.g.scale).clamp(0.0, l.max_scroll);
        self.invalidate();
        true
    }

    // ---- 描画 ----
    pub fn draw_shortcuts(&self, rt: &ID2D1HwndRenderTarget, p: &Pal) {
        if !self.scut.open {
            return;
        }
        let (l, sc) = (self.sc_lay(), self.g.scale);
        let br = |c: u32, a: f32| unsafe { rt.CreateSolidColorBrush(&rgb(c, a), None).unwrap() };
        let (b_text, b_muted, b_border, b_accent, b_surface, b_bg) = (
            br(p.text, 1.0),
            br(p.muted, 1.0),
            br(p.border, 1.0),
            br(p.accent, 1.0),
            br(p.surface, 1.0),
            br(p.bg, 1.0),
        );
        let rr = |c: Cell, r: f32| D2D1_ROUNDED_RECT {
            rect: c.d2d(),
            radiusX: r * sc,
            radiusY: r * sc,
        };
        let b = l.boxr;
        unsafe {
            rt.FillRectangle(
                &Cell(0.0, 0.0, self.client_width(), self.client_height()).d2d(),
                &br(0x000000, 0.18),
            );
            rt.FillRoundedRectangle(&rr(b, 8.0), &b_surface);
            rt.DrawRoundedRectangle(&rr(b, 8.0), &b_border, 1.0, None);
            let tw = self.ui_text(
                rt,
                "キーボードショートカット",
                b.0 + 16.0 * sc,
                b.1 + 22.0 * sc,
                &b_text,
            );
            self.small_text(
                rt,
                "キーの欄をクリック → 新しいキーを押す。Esc で取消、Backspace で解除",
                b.0 + 16.0 * sc + tw + 10.0 * sc,
                b.1 + 22.0 * sc,
                &b_muted,
            );
            self.ui_text(rt, "\u{00d7}", b.2 - 22.0 * sc, b.1 + 22.0 * sc, &b_muted);
            rt.FillRectangle(
                &Cell(b.0 + 1.0, b.1 + 43.0 * sc, b.2 - 1.0, b.1 + 44.0 * sc).d2d(),
                &b_border,
            );

            rt.PushAxisAlignedClip(&l.list.d2d(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            for (i, (id, title)) in shortcut::commands().enumerate() {
                let (key, reset) = self.sc_row_cells(&l, i);
                let yc = (key.1 + key.3) / 2.0;
                if key.3 < l.list.1 || key.1 > l.list.3 {
                    continue;
                }
                self.small_text(rt, "コマンド", b.0 + 16.0 * sc, yc, &b_muted);
                self.ui_text(rt, title, b.0 + 76.0 * sc, yc, &b_text);
                let cur = shortcut::effective(&self.settings.shortcuts, id);
                let rec = self.scut.rec == Some(i);
                rt.FillRoundedRectangle(&rr(key, 4.0), &b_bg);
                rt.DrawRoundedRectangle(
                    &rr(key, 4.0),
                    &if rec {
                        br(p.accent, 1.0)
                    } else {
                        br(p.border, 1.0)
                    },
                    1.0,
                    None,
                );
                let label = if rec {
                    "キーを押してください…"
                } else if cur.is_empty() {
                    "—"
                } else {
                    cur.as_str()
                };
                let lw = self.ui_width(label);
                self.ui_text(
                    rt,
                    label,
                    (key.0 + key.2) / 2.0 - lw / 2.0,
                    yc,
                    if rec { &b_accent } else { &b_text },
                );
                if cur != shortcut::default_of(id) {
                    rt.DrawRoundedRectangle(&rr(reset, 4.0), &b_border, 1.0, None);
                    let t = "初期値に戻す";
                    self.small_text(
                        rt,
                        t,
                        (reset.0 + reset.2) / 2.0 - self.small_width(t) / 2.0,
                        yc,
                        &b_muted,
                    );
                }
            }
            rt.PopAxisAlignedClip();

            // 下部: メッセージとすべて初期値に戻す
            rt.FillRectangle(
                &Cell(b.0 + 1.0, b.3 - 48.0 * sc, b.2 - 1.0, b.3 - 47.0 * sc).d2d(),
                &b_border,
            );
            if !self.scut.msg.is_empty() {
                rt.PushAxisAlignedClip(
                    &Cell(
                        b.0 + 16.0 * sc,
                        b.3 - 46.0 * sc,
                        l.reset_all.0 - 8.0 * sc,
                        b.3,
                    )
                    .d2d(),
                    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                );
                self.small_text(
                    rt,
                    &self.scut.msg,
                    b.0 + 16.0 * sc,
                    b.3 - 24.0 * sc,
                    &b_muted,
                );
                rt.PopAxisAlignedClip();
            }
            let r = l.reset_all;
            rt.DrawRoundedRectangle(&rr(r, 4.0), &b_border, 1.0, None);
            self.ui_text(
                rt,
                "すべて初期値に戻す",
                r.0 + 12.0 * sc,
                (r.1 + r.3) / 2.0,
                &b_text,
            );
        }
    }
}
