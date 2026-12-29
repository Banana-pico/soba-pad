//! 設定画面(Ctrl+,)。項目は現行の設定画面のうち、ネイティブ版で実際に効くものだけ。変更はその場で反映・保存する。

use sobapad_core::file::LineEnding;
use sobapad_core::settings::{Settings, write_settings};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;

use crate::app::App;
use crate::gfx::{FontCfg, Pal, rgb};
use crate::menu::{Cmd, ENCODINGS, Item};

type Options = fn() -> Vec<(String, String)>;

enum Kind {
    Header,
    Check(fn(&Settings) -> bool, fn(&mut Settings, bool)),
    Select(Options, fn(&Settings) -> String, fn(&mut Settings, &str)),
    Number {
        min: f32,
        max: f32,
        step: f32,
        dec: usize,
        unit: &'static str,
        get: fn(&Settings) -> f32,
        set: fn(&mut Settings, f32),
    },
    Button(&'static str, Cmd),
}

struct Row {
    label: &'static str,
    note: &'static str,
    kind: Kind,
}

fn pairs(v: &[(&str, &str)]) -> Vec<(String, String)> {
    v.iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

fn eol_name(e: LineEnding) -> &'static str {
    match e {
        LineEnding::Crlf => "Crlf",
        LineEnding::Lf => "Lf",
        LineEnding::Cr => "Cr",
    }
}

fn rows() -> Vec<Row> {
    let r = |label, note, kind| Row { label, note, kind };
    vec![
        r("表示", "", Kind::Header),
        r(
            "配色テーマ",
            "テーマはプレビュー画面で実際の見え方を確認しながら変更します",
            Kind::Button("テーマをプレビューしながら変更…", Cmd::ToggleTheme),
        ),
        r(
            "フォント",
            "フォント・サイズ・行間・合字もプレビュー画面で変更します",
            Kind::Button("フォントをプレビューしながら変更…", Cmd::FontPanel),
        ),
        r(
            "単語補完",
            "入力中に候補を表示(Tab / Enter で確定)",
            Kind::Select(
                || pairs(&[("auto", "自動"), ("on", "オン"), ("off", "オフ")]),
                |s| s.complete_mode.clone(),
                |s, v| s.complete_mode = v.to_string(),
            ),
        ),
        r(
            "括弧の自動補完",
            "自動はプレーンテキスト以外でオン",
            Kind::Select(
                || pairs(&[("auto", "自動"), ("on", "オン"), ("off", "オフ")]),
                |s| s.brackets_mode.clone(),
                |s, v| s.brackets_mode = v.to_string(),
            ),
        ),
        r(
            "折り返し",
            "Alt+Z でも切り替えられます",
            Kind::Select(
                || {
                    pairs(&[
                        ("off", "折り返さない"),
                        ("window", "ウィンドウ幅で折り返す"),
                        ("column", "指定桁で折り返す"),
                    ])
                },
                |s| s.wrap_mode.clone(),
                |s, v| s.wrap_mode = v.to_string(),
            ),
        ),
        r(
            "桁数",
            "折り返しで使います。全角は 2 桁",
            Kind::Number {
                min: 20.0,
                max: 400.0,
                step: 10.0,
                dec: 0,
                unit: "桁",
                get: |s| s.column as f32,
                set: |s, v| s.column = v as u32,
            },
        ),
        r(
            "桁ガイド(縦線)を表示",
            "指定した桁数の位置にガイド線を表示します",
            Kind::Check(|s| s.ruler, |s, v| s.ruler = v),
        ),
        r(
            "ミニマップを表示",
            "エディタ右端に文書全体の縮小プレビューを表示します",
            Kind::Check(|s| s.minimap, |s, v| s.minimap = v),
        ),
        r(
            "差分比較の表示位置",
            "差分パネルの既定の表示位置(パネル内でも切り替えられます)",
            Kind::Select(
                || {
                    pairs(&[
                        ("bottom", "画面の下 (パネル)"),
                        ("right", "画面の右 (パネル)"),
                        ("popup", "別ウィンドウ"),
                    ])
                },
                |s| s.compare_layout.clone(),
                |s, v| s.compare_layout = v.to_string(),
            ),
        ),
        r(
            "タブ幅",
            "タブ文字の表示幅とインデント幅(1〜16)",
            Kind::Number {
                min: 1.0,
                max: 16.0,
                step: 1.0,
                dec: 0,
                unit: "桁",
                get: |s| s.tab_size as f32,
                set: |s, v| s.tab_size = v as u8,
            },
        ),
        r(
            "Tab キーでスペースを挿入",
            "オフにするとタブ文字(\\t)を挿入します",
            Kind::Check(|s| s.insert_spaces, |s, v| s.insert_spaces = v),
        ),
        r(
            "ファイルからインデントを自動判定",
            "開いたファイルの内容からタブ幅とスペース/タブを推定します",
            Kind::Check(|s| s.auto_indent_detect, |s, v| s.auto_indent_detect = v),
        ),
        r("新規ファイルの既定", "", Kind::Header),
        r(
            "文字コード",
            "",
            Kind::Select(
                || {
                    ENCODINGS
                        .iter()
                        .map(|e| (e.to_string(), e.to_string()))
                        .collect()
                },
                |s| s.new_encoding.clone(),
                |s, v| s.new_encoding = v.to_string(),
            ),
        ),
        r(
            "BOM を付ける",
            "",
            Kind::Check(|s| s.new_bom, |s, v| s.new_bom = v),
        ),
        r(
            "改行コード",
            "",
            Kind::Select(
                || {
                    pairs(&[
                        ("Crlf", "CRLF (Windows)"),
                        ("Lf", "LF (Unix)"),
                        ("Cr", "CR (旧 Mac)"),
                    ])
                },
                |s| eol_name(s.new_line_ending).to_string(),
                |s, v| {
                    s.new_line_ending = match v {
                        "Lf" => LineEnding::Lf,
                        "Cr" => LineEnding::Cr,
                        _ => LineEnding::Crlf,
                    }
                },
            ),
        ),
        r(
            "新規文書の言語を内容から自動で判定",
            "ファイル名のない文書に、コードなどを書いたり貼り付けたりしたとき、色分けの言語を推定します",
            Kind::Check(|s| s.auto_language, |s, v| s.auto_language = v),
        ),
        r("ウィンドウ", "", Kind::Header),
        r(
            "ファイルは起動済みのウィンドウのタブで開く",
            "エクスプローラーなどから開いたとき、新しいウィンドウを作りません",
            Kind::Check(|s| s.single_instance, |s, v| s.single_instance = v),
        ),
        r(
            "常に他のウィンドウの手前に表示",
            "Ctrl+Shift+Q でも切り替えられます",
            Kind::Check(|s| s.always_on_top, |s, v| s.always_on_top = v),
        ),
        r(
            "透明度",
            "100 で不透明。20 未満にはできません",
            Kind::Number {
                min: 20.0,
                max: 100.0,
                step: 5.0,
                dec: 0,
                unit: "%",
                get: |s| s.opacity as f32,
                set: |s, v| s.opacity = v as u8,
            },
        ),
        r("キーボード", "", Kind::Header),
        r(
            "ショートカット",
            "コマンドごとにキーを割り当てられます",
            Kind::Button("ショートカットを確認・変更…", Cmd::Shortcuts),
        ),
        r("エクスプローラー連携", "", Kind::Header),
        r(
            "「SobaPad で開く」",
            "現在のユーザーのみ(管理者権限は不要)。Windows 11 では「その他のオプションを確認」の中に出ます",
            Kind::Button("右クリックメニューに登録する", Cmd::ExplorerRegister),
        ),
        r(
            "登録の解除",
            "解除でもとに戻ります",
            Kind::Button("登録を解除する", Cmd::ExplorerUnregister),
        ),
        r(
            "既定のアプリ",
            "「既定のアプリ」の一覧と「プログラムから開く」に SobaPad を出します。実際の既定は、開く画面で拡張子ごとに選びます",
            Kind::Button("既定のアプリに登録して、設定を開く…", Cmd::AssocRegister),
        ),
        r(
            "既定のアプリの登録解除",
            "",
            Kind::Button("関連付けの登録を解除する", Cmd::AssocUnregister),
        ),
        r("保存履歴", "", Kind::Header),
        r(
            "履歴を残す",
            "保存のたびに、上書き前の版を残します。パスワードなど機密のファイルを扱うときはオフにできます",
            Kind::Check(|s| s.history_enabled, |s, v| s.history_enabled = v),
        ),
        r(
            "履歴の削除",
            "残っている保存履歴をすべて削除します(元に戻せません)",
            Kind::Button("保存履歴をすべて削除…", Cmd::ClearHistory),
        ),
        r("詳細", "", Kind::Header),
        r(
            "設定ファイル",
            "直接編集して保存すると、次回の起動で反映されます",
            Kind::Button("settings.json を開く…", Cmd::OpenSettingsFile),
        ),
    ]
}

#[derive(Default)]
pub struct SettingsUi {
    pub open: bool,
    scroll: f32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Hit {
    Close,
    Toggle(usize),
    Pick(usize),
    Dec(usize),
    Inc(usize),
    Press(usize),
}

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

fn fmt_num(v: f32, dec: usize) -> String {
    format!("{v:.dec$}")
}

impl App {
    pub fn open_settings(&mut self) {
        self.sui.open = true;
        self.sui.scroll = 0.0;
        self.invalidate();
    }

    pub fn close_settings(&mut self) {
        self.sui.open = false;
        self.invalidate();
    }

    /// 設定の変更を保存して、画面・ウィンドウへ反映する
    pub(crate) fn settings_changed(&mut self) {
        let _ = write_settings(&self.data_dir, &self.settings);
        let s = &self.settings;
        self.g.cfg = FontCfg {
            family: s.font_family.clone(),
            fallback: s.fallback_family.clone(),
            size: s.font_size,
            line_height: s.line_height,
        };
        self.g.rt = None; // フォント・行高を作り直す(次の描画で再作成)
        self.apply_theme();
        self.apply_look();
        self.invalidate();
    }

    fn box_rect(&self) -> Cell {
        let sc = self.g.scale;
        let w = (620.0 * sc).min(self.client_width() * 0.92);
        let x0 = (self.client_width() - w) / 2.0;
        let y0 = self.client_height() * 0.08;
        Cell(x0, y0, x0 + w, y0 + self.client_height() * 0.84)
    }

    /// 項目ごとの当たり領域(スクロール適用済み)と、内容全体の高さ
    fn sui_layout(&self) -> (Vec<(Cell, Hit)>, f32) {
        let (b, sc) = (self.box_rect(), self.g.scale);
        let top = b.1 + 44.0 * sc;
        let mut y = top - self.sui.scroll;
        let mut hits = vec![(
            Cell(
                b.2 - 36.0 * sc,
                b.1 + 8.0 * sc,
                b.2 - 8.0 * sc,
                b.1 + 36.0 * sc,
            ),
            Hit::Close,
        )];
        for (i, row) in rows().iter().enumerate() {
            let h = match row.kind {
                Kind::Header => 32.0 * sc,
                _ => (34.0 + if row.note.is_empty() { 0.0 } else { 16.0 }) * sc,
            };
            let cy = y + 17.0 * sc;
            let right = b.2 - 16.0 * sc;
            let c = |x0: f32, x1: f32| Cell(x0, cy - 12.0 * sc, x1, cy + 12.0 * sc);
            match &row.kind {
                Kind::Check(..) => hits.push((c(right - 24.0 * sc, right), Hit::Toggle(i))),
                Kind::Select(..) => hits.push((c(right - 220.0 * sc, right), Hit::Pick(i))),
                Kind::Number { .. } => {
                    hits.push((c(right - 28.0 * sc, right), Hit::Inc(i)));
                    hits.push((
                        c(
                            right - 28.0 * sc - 76.0 * sc - 28.0 * sc,
                            right - 28.0 * sc - 76.0 * sc,
                        ),
                        Hit::Dec(i),
                    ));
                }
                Kind::Button(text, _) => hits.push((
                    c(right - self.ui_width(text) - 24.0 * sc, right),
                    Hit::Press(i),
                )),
                Kind::Header => {}
            }
            y += h;
        }
        (hits, y + self.sui.scroll - top)
    }

    pub fn settings_click(&mut self, x: f32, y: f32) -> bool {
        if !self.sui.open {
            return false;
        }
        let b = self.box_rect();
        if !b.has(x, y) {
            self.close_settings();
            return true;
        }
        let (hits, _) = self.sui_layout();
        let Some((cell, hit)) = hits.into_iter().find(|(c, _)| {
            c.has(x, y) && (y >= b.1 + 44.0 * self.g.scale || c.1 < b.1 + 44.0 * self.g.scale)
        }) else {
            return true;
        };
        let all = rows();
        match hit {
            Hit::Close => self.close_settings(),
            Hit::Toggle(i) => {
                if let Kind::Check(get, set) = &all[i].kind {
                    let v = !get(&self.settings);
                    set(&mut self.settings, v);
                    self.settings_changed();
                }
            }
            Hit::Inc(i) | Hit::Dec(i) => {
                if let Kind::Number {
                    min,
                    max,
                    step,
                    get,
                    set,
                    ..
                } = &all[i].kind
                {
                    let d = if matches!(hit, Hit::Inc(_)) {
                        *step
                    } else {
                        -*step
                    };
                    let v = ((get(&self.settings) + d) / step).round() * step; // 刻みに揃える
                    set(&mut self.settings, v.clamp(*min, *max));
                    self.settings_changed();
                }
            }
            Hit::Pick(i) => {
                if let Kind::Select(opts, get, _) = &all[i].kind {
                    let cur = get(&self.settings);
                    let items: Vec<Item> = opts()
                        .into_iter()
                        .enumerate()
                        .map(|(k, (val, label))| Item::Cmd {
                            label: label.replace('&', "&&"),
                            cmd: Cmd::SetOpt(i as u8, k as u16),
                            checked: val == cur,
                            enabled: true,
                        })
                        .collect();
                    if let Some(c) = self.popup(cell.0, cell.3, items, false) {
                        self.exec(c);
                    }
                }
            }
            Hit::Press(i) => {
                if let Kind::Button(_, cmd) = &all[i].kind {
                    let c = *cmd;
                    // ショートカットの画面は設定画面を閉じてから開く(配色・フォントのパネルは、設定画面を開いたまま重ねて開く)
                    if matches!(c, Cmd::Shortcuts) {
                        self.close_settings();
                    }
                    self.exec(c);
                }
            }
        }
        true
    }

    /// 選択肢のメニューで選ばれたとき
    pub fn settings_pick(&mut self, row: u8, opt: u16) {
        let all = rows();
        if let Some(Row {
            kind: Kind::Select(opts, _, set),
            ..
        }) = all.get(row as usize)
            && let Some((val, _)) = opts().get(opt as usize)
        {
            set(&mut self.settings, val);
            self.settings_changed();
        }
    }

    pub fn settings_wheel(&mut self, rows_delta: isize) -> bool {
        if !self.sui.open {
            return false;
        }
        let (_, total) = self.sui_layout();
        let view = self.box_rect().3 - self.box_rect().1 - 52.0 * self.g.scale;
        let max = (total - view).max(0.0);
        self.sui.scroll =
            (self.sui.scroll + rows_delta as f32 * 24.0 * self.g.scale).clamp(0.0, max);
        self.invalidate();
        true
    }

    pub fn draw_settings(&self, rt: &ID2D1HwndRenderTarget, p: &Pal) {
        if !self.sui.open {
            return;
        }
        let (b, sc) = (self.box_rect(), self.g.scale);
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
            self.ui_text(rt, "設定", b.0 + 16.0 * sc, b.1 + 22.0 * sc, &b_text);
            let cl = Cell(
                b.2 - 36.0 * sc,
                b.1 + 8.0 * sc,
                b.2 - 8.0 * sc,
                b.1 + 36.0 * sc,
            );
            if self.hover == crate::hover::Hover::SettingsClose {
                let (cx, cy) = ((cl.0 + cl.2) / 2.0, (cl.1 + cl.3) / 2.0);
                rt.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: cx - 11.0 * sc,
                            top: cy - 9.0 * sc,
                            right: cx + 11.0 * sc,
                            bottom: cy + 9.0 * sc,
                        },
                        radiusX: 4.0 * sc,
                        radiusY: 4.0 * sc,
                    },
                    &b_border,
                );
            }
            self.ui_text(
                rt,
                "\u{00d7}",
                (cl.0 + cl.2) / 2.0 - 4.0 * sc,
                (cl.1 + cl.3) / 2.0,
                &b_muted,
            );
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: b.0 + 1.0,
                    top: b.1 + 43.0 * sc,
                    right: b.2 - 1.0,
                    bottom: b.1 + 44.0 * sc,
                },
                &b_border,
            );
            rt.PushAxisAlignedClip(
                &D2D_RECT_F {
                    left: b.0 + 1.0,
                    top: b.1 + 44.0 * sc,
                    right: b.2 - 1.0,
                    bottom: b.3 - 4.0 * sc,
                },
                D2D1_ANTIALIAS_MODE_ALIASED,
            );
            let mut y = b.1 + 44.0 * sc - self.sui.scroll;
            let (right, s) = (b.2 - 16.0 * sc, &self.settings);
            let b_hover = br(p.border, 0.55);
            let boxed = |c: &Cell, on: bool, hov: bool| {
                let r = D2D1_ROUNDED_RECT {
                    rect: c.d2d(),
                    radiusX: 4.0 * sc,
                    radiusY: 4.0 * sc,
                };
                rt.FillRoundedRectangle(&r, if hov { &b_hover } else { &b_bg });
                rt.DrawRoundedRectangle(
                    &r,
                    if on || hov { &b_accent } else { &b_border },
                    1.0,
                    None,
                );
            };
            let hv = |i: usize, k: u8| self.hover == crate::hover::Hover::SettingsItem(i, k);
            for (ri, row) in rows().into_iter().enumerate() {
                if matches!(row.kind, Kind::Header) {
                    self.ui_text(rt, row.label, b.0 + 16.0 * sc, y + 18.0 * sc, &b_accent);
                    y += 32.0 * sc;
                    continue;
                }
                let h = (34.0 + if row.note.is_empty() { 0.0 } else { 16.0 }) * sc;
                let cy = y + 17.0 * sc;
                self.ui_text(rt, row.label, b.0 + 16.0 * sc, cy, &b_text);
                if !row.note.is_empty() {
                    self.small_text(rt, row.note, b.0 + 16.0 * sc, cy + 15.0 * sc, &b_muted);
                }
                let c = |x0: f32, x1: f32| Cell(x0, cy - 12.0 * sc, x1, cy + 12.0 * sc);
                match &row.kind {
                    Kind::Check(get, _) => {
                        let cell = c(right - 24.0 * sc, right);
                        boxed(&cell, get(s), hv(ri, 0));
                        if get(s) {
                            rt.FillRoundedRectangle(
                                &D2D1_ROUNDED_RECT {
                                    rect: cell.d2d(),
                                    radiusX: 4.0 * sc,
                                    radiusY: 4.0 * sc,
                                },
                                &b_accent,
                            );
                            self.ui_text(
                                rt,
                                "\u{2713}",
                                cell.0 + 6.0 * sc,
                                (cell.1 + cell.3) / 2.0,
                                &b_surface,
                            );
                        }
                    }
                    Kind::Select(opts, get, _) => {
                        let cell = c(right - 220.0 * sc, right);
                        boxed(&cell, false, hv(ri, 0));
                        let cur = get(s);
                        let label = opts()
                            .into_iter()
                            .find(|(v, _)| *v == cur)
                            .map(|(_, l)| l)
                            .unwrap_or(cur);
                        rt.PushAxisAlignedClip(
                            &D2D_RECT_F {
                                left: cell.0,
                                top: cell.1,
                                right: cell.2 - 22.0 * sc,
                                bottom: cell.3,
                            },
                            D2D1_ANTIALIAS_MODE_ALIASED,
                        );
                        self.ui_text(
                            rt,
                            &label,
                            cell.0 + 8.0 * sc,
                            (cell.1 + cell.3) / 2.0,
                            &b_text,
                        );
                        rt.PopAxisAlignedClip();
                        self.ui_text(
                            rt,
                            "\u{25be}",
                            cell.2 - 16.0 * sc,
                            (cell.1 + cell.3) / 2.0,
                            &b_muted,
                        );
                    }
                    Kind::Number { dec, unit, get, .. } => {
                        let (inc, dec_c) = (
                            c(right - 28.0 * sc, right),
                            c(right - 132.0 * sc, right - 104.0 * sc),
                        );
                        boxed(&inc, false, hv(ri, 1));
                        boxed(&dec_c, false, hv(ri, 2));
                        self.ui_text(rt, "+", inc.0 + 9.0 * sc, (inc.1 + inc.3) / 2.0, &b_text);
                        self.ui_text(
                            rt,
                            "\u{2212}",
                            dec_c.0 + 9.0 * sc,
                            (dec_c.1 + dec_c.3) / 2.0,
                            &b_text,
                        );
                        let text = format!("{} {unit}", fmt_num(get(s), *dec));
                        let w = self.ui_width(&text);
                        self.ui_text(
                            rt,
                            &text,
                            right - 28.0 * sc - 38.0 * sc - w / 2.0,
                            cy,
                            &b_text,
                        );
                    }
                    Kind::Button(text, _) => {
                        let cell = c(right - self.ui_width(text) - 24.0 * sc, right);
                        boxed(&cell, false, hv(ri, 0));
                        self.ui_text(
                            rt,
                            text,
                            cell.0 + 12.0 * sc,
                            (cell.1 + cell.3) / 2.0,
                            &b_text,
                        );
                    }
                    Kind::Header => {}
                }
                y += h;
            }
            rt.PopAxisAlignedClip();
        }
    }
}

impl App {
    /// 設定画面のスクロールバー用の情報(単位は px)
    pub(crate) fn settings_bar(&self) -> Option<crate::vscroll::Bar> {
        if !self.sui.open {
            return None;
        }
        let (_, total) = self.sui_layout();
        let b = self.box_rect();
        let view = b.3 - b.1 - 52.0 * self.g.scale;
        (total > view + 1.0).then_some(crate::vscroll::Bar {
            right: b.2,
            top: b.1 + 44.0 * self.g.scale,
            bottom: b.3 - 8.0 * self.g.scale,
            total,
            view,
            off: self.sui.scroll,
        })
    }

    pub(crate) fn settings_bar_set(&mut self, off: f32) {
        let (_, total) = self.sui_layout();
        let b = self.box_rect();
        let view = b.3 - b.1 - 52.0 * self.g.scale;
        self.sui.scroll = off.clamp(0.0, (total - view).max(0.0));
        self.invalidate();
    }
}

impl App {
    /// 設定画面の項目(行番号と、0=本体 1=＋ 2=−)の上か
    pub(crate) fn settings_item_at(&self, x: f32, y: f32) -> Option<(usize, u8)> {
        if !self.sui.open {
            return None;
        }
        let (b, sc) = (self.box_rect(), self.g.scale);
        if y < b.1 + 44.0 * sc || y >= b.3 - 4.0 * sc {
            return None;
        }
        self.sui_layout().0.into_iter().find_map(|(c, h)| {
            if !c.has(x, y) {
                return None;
            }
            match h {
                Hit::Toggle(i) | Hit::Pick(i) | Hit::Press(i) => Some((i, 0)),
                Hit::Inc(i) => Some((i, 1)),
                Hit::Dec(i) => Some((i, 2)),
                Hit::Close => None,
            }
        })
    }

    /// 設定画面の右上の × の上か
    pub(crate) fn settings_close_has(&self, x: f32, y: f32) -> bool {
        if !self.sui.open {
            return false;
        }
        let (b, sc) = (self.box_rect(), self.g.scale);
        Cell(
            b.2 - 36.0 * sc,
            b.1 + 8.0 * sc,
            b.2 - 8.0 * sc,
            b.1 + 36.0 * sc,
        )
        .has(x, y)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_setting_row_reads_and_writes_the_same_field() {
        let mut s = Settings::default();
        for row in rows() {
            match row.kind {
                Kind::Check(get, set) => {
                    let v = !get(&s);
                    set(&mut s, v);
                    assert_eq!(get(&s), v, "{}", row.label);
                }
                Kind::Number {
                    min, max, get, set, ..
                } => {
                    set(&mut s, max);
                    assert_eq!(get(&s), max, "{}", row.label);
                    set(&mut s, min);
                    assert_eq!(get(&s), min, "{}", row.label);
                }
                Kind::Select(opts, get, set) => {
                    for (val, _) in opts().into_iter().take(3) {
                        set(&mut s, &val);
                        assert_eq!(get(&s), val, "{}", row.label);
                    }
                }
                Kind::Header | Kind::Button(..) => {}
            }
        }
    }
}
