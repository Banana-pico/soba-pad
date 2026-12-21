//! 保存履歴の画面。左に版の一覧、右に現在の内容との差分。「この版に戻す」「別のタブで開く」。

use std::path::PathBuf;

use sobapad_core::file::{FileMeta, decode_detailed};
use sobapad_core::history::{self, Version};
use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};

use crate::app::App;
use crate::dialogs;
use crate::diff::{self, Kind, Row};
use crate::doc::Doc;
use crate::gfx::{Pal, rgb};

/// 差分を作る行数の上限(これを超えると、戻す・別タブで開くだけ使える)
const MAX_DIFF_LINES: usize = 20_000;

#[derive(Default)]
pub struct HistoryUi {
    pub open: bool,
    path: Option<PathBuf>,
    versions: Vec<Version>,
    sel: Option<usize>,
    rows: Vec<Row>,
    summary: String,
    text: Option<String>,
    meta: Option<FileMeta>,
    list_scroll: usize,
    diff_scroll: usize,
}

/// unix ミリ秒 → ローカル時刻の文字列
pub fn local_time(ms: u64) -> String {
    let ticks = ms * 10_000 + 116_444_736_000_000_000;
    let ft = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe {
        if FileTimeToSystemTime(&ft, &mut utc).is_err()
            || SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).is_err()
        {
            return ms.to_string();
        }
    }
    format!(
        "{:04}/{:02}/{:02} {:02}:{:02}:{:02}",
        local.wYear, local.wMonth, local.wDay, local.wHour, local.wMinute, local.wSecond
    )
}

struct B(f32, f32, f32, f32);

impl B {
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

enum Hit {
    Close,
    Version(usize),
    Restore,
    OpenTab,
}

impl App {
    pub fn open_history(&mut self) {
        let Some(path) = self.doc().path.clone() else {
            dialogs::error(
                self.hwnd,
                "保存履歴は、ファイルとして保存したあとに使えます。",
            );
            return;
        };
        let mut versions = history::list(&self.data_dir.join("history"), &path);
        versions.sort_by_key(|v| std::cmp::Reverse(v.id));
        self.hist = HistoryUi {
            open: true,
            path: Some(path),
            summary: "左の一覧から版を選ぶと、現在の内容との差分を表示します".into(),
            versions,
            ..HistoryUi::default()
        };
        self.invalidate();
    }

    pub fn close_history(&mut self) {
        self.hist.open = false;
        self.invalidate();
    }

    /// 版を選び、現在の内容との差分を作る
    pub fn hist_select(&mut self, i: usize) {
        let (Some(v), Some(path)) = (
            self.hist.versions.get(i).map(|v| v.id),
            self.hist.path.clone(),
        ) else {
            return;
        };
        self.hist.sel = Some(i);
        self.hist.rows.clear();
        self.hist.diff_scroll = 0;
        let when = local_time(v);
        let bytes = match history::read(&self.data_dir.join("history"), &path, v) {
            Ok(b) => b,
            Err(e) => {
                self.hist.summary = format!("読み込めません: {e}");
                self.hist.text = None;
                return;
            }
        };
        let Ok(dec) = decode_detailed(&bytes, None) else {
            self.hist.summary = "文字コードを判定できませんでした".into();
            self.hist.text = None;
            return;
        };
        let cur = self.doc().rope.to_string();
        let (a, b): (Vec<String>, Vec<String>) = (
            dec.text.split('\n').map(str::to_string).collect(),
            cur.split('\n').map(str::to_string).collect(),
        );
        self.hist.summary = if a.len() > MAX_DIFF_LINES || b.len() > MAX_DIFF_LINES {
            format!("{when} — 行数が多いため差分は表示しません(戻す・別タブで開くは使えます)")
        } else {
            match diff::diff_lines(&a, &b, diff::MAX_EDIT_DISTANCE) {
                None => {
                    format!("{when} — 差分が大きすぎて表示できません(戻す・別タブで開くは使えます)")
                }
                Some(ops) => {
                    let (add, del) = diff::count_changes(&ops);
                    self.hist.rows = diff::to_rows(&ops, 3);
                    if add + del == 0 {
                        format!("{when} — 現在の内容と同じです")
                    } else {
                        format!(
                            "{when} — 現在の内容との差: +{add} 行 / \u{2212}{del} 行(赤=この版にあって今はない行、緑=今あってこの版にない行)"
                        )
                    }
                }
            }
        };
        self.hist.text = Some(dec.text);
        self.hist.meta = Some(dec.meta);
    }

    fn hist_restore(&mut self) {
        let Some(text) = self.hist.text.clone() else {
            return;
        };
        let len = self.doc().len_chars();
        self.doc_mut().apply(0, len, &text, true);
        self.close_history();
        self.reveal();
    }

    fn hist_open_tab(&mut self) {
        let (Some(text), Some(meta)) = (self.hist.text.clone(), self.hist.meta.clone()) else {
            return;
        };
        let mut d = Doc::with_text(&text, None, meta, None);
        d.dirty = true;
        self.docs.push(d);
        self.close_history();
        self.switch(self.docs.len() - 1);
    }

    fn hist_box(&self) -> B {
        let w = (980.0 * self.g.scale).min(self.client_width() * 0.94);
        let x0 = (self.client_width() - w) / 2.0;
        let y0 = self.client_height() * 0.06;
        B(x0, y0, x0 + w, y0 + self.client_height() * 0.86)
    }

    /// 領域: (左の一覧, 右の差分, 操作ボタンの帯)
    fn hist_areas(&self) -> (B, B, B) {
        let (b, sc) = (self.hist_box(), self.g.scale);
        let top = b.1 + 40.0 * sc;
        let split = b.0 + 240.0 * sc;
        (
            B(b.0, top, split, b.3),
            B(split, top + 30.0 * sc, b.2, b.3 - 44.0 * sc),
            B(split, b.3 - 44.0 * sc, b.2, b.3),
        )
    }

    fn hist_buttons(&self) -> (B, B) {
        let (_, _, bar) = self.hist_areas();
        let sc = self.g.scale;
        let (w1, w2) = (
            self.ui_width("この版に戻す") + 28.0 * sc,
            self.ui_width("別のタブで開く") + 28.0 * sc,
        );
        let y = (bar.1 + 8.0 * sc, bar.3 - 8.0 * sc);
        let r2 = B(bar.2 - 12.0 * sc - w2, y.0, bar.2 - 12.0 * sc, y.1);
        (B(r2.0 - 8.0 * sc - w1, y.0, r2.0 - 8.0 * sc, y.1), r2)
    }

    fn hist_hit(&self, x: f32, y: f32) -> Option<Hit> {
        let (b, sc) = (self.hist_box(), self.g.scale);
        if B(
            b.2 - 36.0 * sc,
            b.1 + 6.0 * sc,
            b.2 - 8.0 * sc,
            b.1 + 34.0 * sc,
        )
        .has(x, y)
        {
            return Some(Hit::Close);
        }
        let (list, ..) = self.hist_areas();
        if list.has(x, y) {
            let i = self.hist.list_scroll + ((y - list.1) / (24.0 * sc)) as usize;
            return (i < self.hist.versions.len()).then_some(Hit::Version(i));
        }
        let (restore, open) = self.hist_buttons();
        if self.hist.text.is_some() {
            if restore.has(x, y) {
                return Some(Hit::Restore);
            }
            if open.has(x, y) {
                return Some(Hit::OpenTab);
            }
        }
        None
    }

    pub fn hist_click(&mut self, x: f32, y: f32) -> bool {
        if !self.hist.open {
            return false;
        }
        if !self.hist_box().has(x, y) {
            self.close_history();
            return true;
        }
        match self.hist_hit(x, y) {
            Some(Hit::Close) => self.close_history(),
            Some(Hit::Version(i)) => self.hist_select(i),
            Some(Hit::Restore) => self.hist_restore(),
            Some(Hit::OpenTab) => self.hist_open_tab(),
            None => {}
        }
        self.invalidate();
        true
    }

    pub fn hist_key(&mut self, vk: u16) {
        use windows::Win32::UI::Input::KeyboardAndMouse::*;
        match VIRTUAL_KEY(vk) {
            VK_ESCAPE => self.close_history(),
            VK_UP | VK_DOWN => {
                let n = self.hist.versions.len();
                let next = match (self.hist.sel, VIRTUAL_KEY(vk) == VK_UP) {
                    (None, _) => Some(0),
                    (Some(i), true) => i.checked_sub(1),
                    (Some(i), false) => (i + 1 < n).then_some(i + 1),
                };
                if let Some(i) = next.filter(|_| n > 0) {
                    self.hist_select(i);
                }
                self.invalidate();
            }
            _ => {}
        }
    }

    pub fn hist_wheel(&mut self, rows: isize) -> bool {
        if !self.hist.open {
            return false;
        }
        let (list, diff, _) = self.hist_areas();
        let sc = self.g.scale;
        if list.has(self.mouse.0, self.mouse.1) {
            let max = self
                .hist
                .versions
                .len()
                .saturating_sub(((list.3 - list.1) / (24.0 * sc)) as usize);
            self.hist.list_scroll =
                (self.hist.list_scroll as isize + rows).clamp(0, max as isize) as usize;
        } else {
            let max = self
                .hist
                .rows
                .len()
                .saturating_sub(((diff.3 - diff.1) / self.g.lh) as usize);
            self.hist.diff_scroll =
                (self.hist.diff_scroll as isize + rows * 3).clamp(0, max as isize) as usize;
        }
        self.invalidate();
        true
    }

    pub fn draw_history(&self, rt: &ID2D1HwndRenderTarget, p: &Pal) {
        if !self.hist.open {
            return;
        }
        let (b, sc) = (self.hist_box(), self.g.scale);
        let (list, diff, bar) = self.hist_areas();
        unsafe {
            let br = |c: u32, a: f32| rt.CreateSolidColorBrush(&rgb(c, a), None).unwrap();
            let (b_text, b_muted, b_border, b_accent, b_surface, b_bg) = (
                br(p.text, 1.0),
                br(p.muted, 1.0),
                br(p.border, 1.0),
                br(p.accent, 1.0),
                br(p.surface, 1.0),
                br(p.bg, 1.0),
            );
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: self.client_width(),
                    bottom: self.client_height(),
                },
                &br(0x000000, 0.18),
            );
            let rr = D2D1_ROUNDED_RECT {
                rect: b.d2d(),
                radiusX: 8.0 * sc,
                radiusY: 8.0 * sc,
            };
            rt.FillRoundedRectangle(&rr, &b_surface);
            rt.DrawRoundedRectangle(&rr, &b_border, 1.0, None);
            let name = self
                .hist
                .path
                .as_deref()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            self.ui_text(
                rt,
                &format!("保存履歴 \u{2014} {name}"),
                b.0 + 16.0 * sc,
                b.1 + 20.0 * sc,
                &b_text,
            );
            self.ui_text(rt, "\u{00d7}", b.2 - 26.0 * sc, b.1 + 20.0 * sc, &b_muted);
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: b.0 + 1.0,
                    top: b.1 + 39.0 * sc,
                    right: b.2 - 1.0,
                    bottom: b.1 + 40.0 * sc,
                },
                &b_border,
            );
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: list.2 - 1.0,
                    top: list.1,
                    right: list.2,
                    bottom: list.3 - 4.0 * sc,
                },
                &b_border,
            );

            // 左: 版の一覧(新しい順)
            rt.PushAxisAlignedClip(
                &D2D_RECT_F {
                    left: list.0 + 1.0,
                    top: list.1,
                    right: list.2 - 1.0,
                    bottom: list.3 - 4.0 * sc,
                },
                D2D1_ANTIALIAS_MODE_ALIASED,
            );
            if self.hist.versions.is_empty() {
                self.ui_text(
                    rt,
                    "まだ履歴がありません",
                    list.0 + 12.0 * sc,
                    list.1 + 14.0 * sc,
                    &b_muted,
                );
            }
            let rows = ((list.3 - list.1) / (24.0 * sc)) as usize;
            for i in 0..rows {
                let idx = self.hist.list_scroll + i;
                let Some(v) = self.hist.versions.get(idx) else {
                    break;
                };
                let y = list.1 + i as f32 * 24.0 * sc;
                if self.hist.sel == Some(idx) {
                    rt.FillRectangle(
                        &D2D_RECT_F {
                            left: list.0 + 1.0,
                            top: y,
                            right: list.2 - 1.0,
                            bottom: y + 24.0 * sc,
                        },
                        &br(p.accent, 0.18),
                    );
                    rt.FillRectangle(
                        &D2D_RECT_F {
                            left: list.0 + 1.0,
                            top: y,
                            right: list.0 + 4.0 * sc,
                            bottom: y + 24.0 * sc,
                        },
                        &b_accent,
                    );
                }
                self.ui_text(
                    rt,
                    &local_time(v.id),
                    list.0 + 12.0 * sc,
                    y + 12.0 * sc,
                    &b_text,
                );
                let size = if v.size >= 1024 * 1024 {
                    format!("{:.1} MB", v.size as f64 / 1048576.0)
                } else {
                    format!("{} KB", v.size.div_ceil(1024))
                };
                let w = self.ui_width(&size);
                self.ui_text(rt, &size, list.2 - 12.0 * sc - w, y + 12.0 * sc, &b_muted);
            }
            rt.PopAxisAlignedClip();

            // 右: 要約と差分
            let rx = diff.0;
            rt.PushAxisAlignedClip(
                &D2D_RECT_F {
                    left: rx + 1.0,
                    top: list.1,
                    right: b.2 - 1.0,
                    bottom: bar.1,
                },
                D2D1_ANTIALIAS_MODE_ALIASED,
            );
            self.ui_text(
                rt,
                &self.hist.summary,
                rx + 12.0 * sc,
                list.1 + 15.0 * sc,
                &b_muted,
            );
            let fmt = self.g.fmt.clone().unwrap();
            let (c_add, c_del) = (br(0x2da44e, 0.22), br(0xd1242f, 0.22));
            let lh = self.g.lh;
            let n = ((diff.3 - diff.1) / lh) as usize;
            for i in 0..n {
                let Some(r) = self.hist.rows.get(self.hist.diff_scroll + i) else {
                    break;
                };
                let y = diff.1 + i as f32 * lh;
                if r.skipped > 0 {
                    let t = format!("… {} 行は同じ …", r.skipped);
                    self.ui_text(rt, &t, rx + 12.0 * sc, y + lh / 2.0, &b_muted);
                    continue;
                }
                match r.kind {
                    Kind::Add => rt.FillRectangle(
                        &D2D_RECT_F {
                            left: rx + 1.0,
                            top: y,
                            right: b.2 - 1.0,
                            bottom: y + lh,
                        },
                        &c_add,
                    ),
                    Kind::Del => rt.FillRectangle(
                        &D2D_RECT_F {
                            left: rx + 1.0,
                            top: y,
                            right: b.2 - 1.0,
                            bottom: y + lh,
                        },
                        &c_del,
                    ),
                    Kind::Eq => {}
                }
                let draw =
                    |text: &str, x: f32, right_aligned: bool, brush: &ID2D1SolidColorBrush| {
                        let u: Vec<u16> = text.encode_utf16().collect();
                        let w = if right_aligned {
                            self.g.cw * text.chars().count() as f32
                        } else {
                            0.0
                        };
                        rt.DrawText(
                            &u,
                            &fmt,
                            &D2D_RECT_F {
                                left: x - w,
                                top: y + self.g.ty,
                                right: b.2,
                                bottom: y + lh,
                            },
                            brush,
                            D2D1_DRAW_TEXT_OPTIONS_NONE,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    };
                draw(
                    &r.old_no.map(|n| n.to_string()).unwrap_or_default(),
                    rx + 52.0 * sc,
                    true,
                    &b_muted,
                );
                draw(
                    &r.new_no.map(|n| n.to_string()).unwrap_or_default(),
                    rx + 100.0 * sc,
                    true,
                    &b_muted,
                );
                draw(
                    match r.kind {
                        Kind::Add => "+",
                        Kind::Del => "\u{2212}",
                        Kind::Eq => " ",
                    },
                    rx + 112.0 * sc,
                    false,
                    &b_muted,
                );
                draw(
                    &r.text.replace('\t', "    "),
                    rx + 130.0 * sc,
                    false,
                    &b_text,
                );
            }
            rt.PopAxisAlignedClip();

            // 操作ボタン
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: bar.0 + 1.0,
                    top: bar.1,
                    right: bar.2 - 1.0,
                    bottom: bar.1 + 1.0,
                },
                &b_border,
            );
            let enabled = self.hist.text.is_some();
            let (restore, open) = self.hist_buttons();
            for (cell, label) in [(restore, "この版に戻す"), (open, "別のタブで開く")]
            {
                let r = D2D1_ROUNDED_RECT {
                    rect: cell.d2d(),
                    radiusX: 4.0 * sc,
                    radiusY: 4.0 * sc,
                };
                rt.FillRoundedRectangle(&r, &b_bg);
                rt.DrawRoundedRectangle(&r, &b_border, 1.0, None);
                self.ui_text(
                    rt,
                    label,
                    cell.0 + 14.0 * sc,
                    (cell.1 + cell.3) / 2.0,
                    if enabled { &b_text } else { &b_muted },
                );
            }
        }
    }
}

impl App {
    /// 保存履歴の画面: 左の一覧(`diff` が false)と右の差分(true)のスクロールバー用の情報
    pub(crate) fn hist_bar(&self, diff: bool) -> Option<crate::vscroll::Bar> {
        if !self.hist.open {
            return None;
        }
        let (list, dif, _) = self.hist_areas();
        let sc = self.g.scale;
        let (a, rows, total, off) = if diff {
            (
                (dif.0, dif.1, dif.2, dif.3),
                ((dif.3 - dif.1) / self.g.lh) as usize,
                self.hist.rows.len(),
                self.hist.diff_scroll,
            )
        } else {
            (
                (list.0, list.1, list.2, list.3),
                ((list.3 - list.1) / (24.0 * sc)) as usize,
                self.hist.versions.len(),
                self.hist.list_scroll,
            )
        };
        (total > rows && rows > 0).then_some(crate::vscroll::Bar {
            right: a.2,
            top: a.1,
            bottom: a.3,
            total: total as f32,
            view: rows as f32,
            off: off as f32,
        })
    }

    pub(crate) fn hist_bar_set(&mut self, diff: bool, off: f32) {
        let Some(b) = self.hist_bar(diff) else {
            return;
        };
        let max = (b.total - b.view).max(0.0);
        let v = off.round().clamp(0.0, max) as usize;
        if diff {
            self.hist.diff_scroll = v;
        } else {
            self.hist.list_scroll = v;
        }
        self.invalidate();
    }
}
