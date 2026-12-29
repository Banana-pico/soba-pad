//! 簡易 CSV / TSV 表ビュー(閲覧モード)。元ファイルを書き換えずに列幅を揃えて罫線付きで表示する。
//! 縦スクロール(ホイール / ↑↓ / PageUp・PageDown)・横スクロール(Shift+ホイール / ←→)・Esc で編集ビューへ戻る。

use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

use crate::app::App;
use crate::gfx::{Pal, rgb};

/// 表ビューで解析する最大行数(巨大ファイルでも固まらない上限)
const MAX_CSV_ROWS: usize = 50_000;
/// 1 列の最大表示桁幅(半角換算)
const MAX_COL_CHARS: usize = 48;

/// 先頭数行から区切り文字(タブ or カンマ)を推定する
pub fn detect_delimiter(text: &str) -> char {
    let mut tabs = 0usize;
    let mut commas = 0usize;
    for line in text.lines().take(20) {
        tabs += line.chars().filter(|&c| c == '\t').count();
        commas += line.chars().filter(|&c| c == ',').count();
    }
    if tabs > commas { '\t' } else { ',' }
}

/// 1 行を区切り文字で分割する(RFC 4180 のダブルクォート・"" エスケープ対応)
pub fn parse_row(line: &str, delim: char) -> Vec<String> {
    let mut cells = Vec::new();
    let mut cur = String::new();
    let mut chars = line.chars().peekable();
    let mut in_quote = false;
    while let Some(c) = chars.next() {
        if in_quote {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    cur.push('"');
                } else {
                    in_quote = false;
                }
            } else {
                cur.push(c);
            }
        } else if c == '"' && cur.is_empty() {
            in_quote = true;
        } else if c == delim {
            cells.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    cells.push(cur);
    cells
}

/// 全角 2 桁・半角 1 桁での表示幅
fn display_cols(s: &str) -> usize {
    s.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum()
}

/// 表ビュー用のキャッシュ済みデータ(文書 ID・版が変わったら再構築)
#[derive(Default)]
pub struct CsvCache {
    doc_id: u32,
    rev: u64,
    pub forced_delim: Option<char>,
    pub delim: char,
    pub rows: Vec<Vec<String>>,
    /// 各列の最大桁幅(半角換算)
    pub col_widths: Vec<usize>,
    pub truncated: bool,
    /// 選択中のセル (row, col)
    pub sel: Option<(usize, usize)>,
}

impl CsvCache {
    pub fn build(doc_id: u32, rev: u64, text: &str, forced_delim: Option<char>) -> Self {
        let delim = forced_delim.unwrap_or_else(|| detect_delimiter(text));
        let mut rows = Vec::new();
        let mut col_widths: Vec<usize> = Vec::new();
        let mut truncated = false;
        for (idx, line) in text.lines().enumerate() {
            if idx >= MAX_CSV_ROWS {
                truncated = true;
                break;
            }
            let cells = parse_row(line, delim);
            for (ci, cell) in cells.iter().enumerate() {
                let w = display_cols(cell).clamp(3, MAX_COL_CHARS);
                if ci >= col_widths.len() {
                    col_widths.push(w);
                } else if w > col_widths[ci] {
                    col_widths[ci] = w;
                }
            }
            rows.push(cells);
        }
        CsvCache {
            doc_id,
            rev,
            forced_delim,
            delim,
            rows,
            col_widths,
            truncated,
            sel: None,
        }
    }
}

impl App {
    pub fn csv_active(&self) -> bool {
        self.doc().csv_view
    }

    pub fn toggle_csv_view(&mut self) {
        let on = !self.doc().csv_view;
        let d = self.doc_mut();
        d.csv_view = on;
        if on {
            d.md_view = false;
            d.csv_scroll_y = 0;
            d.csv_scroll_x = 0;
        }
        self.ensure_csv_cache();
        self.flash(if on {
            "CSV/TSV 表ビューに切り替えました(Esc で編集に戻る)"
        } else {
            "編集ビューに戻りました"
        });
        self.invalidate();
    }

    fn ensure_csv_cache(&self) {
        let d = self.doc();
        if !d.csv_view {
            return;
        }
        let mut cache = self.csv.borrow_mut();
        if cache.doc_id == d.id && cache.rev == d.rev {
            return;
        }
        let forced = if cache.doc_id == d.id {
            cache.forced_delim
        } else {
            None
        };
        let text = d.rope.to_string();
        *cache = CsvCache::build(d.id, d.rev, &text, forced);
    }

    /// 区切り文字を 自動 → , → TAB → ; の順に切り替える
    pub fn csv_cycle_delim(&mut self) {
        let next = match self.csv.borrow().forced_delim {
            None => Some(','),
            Some(',') => Some('\t'),
            Some('\t') => Some(';'),
            Some(_) => None,
        };
        let d = self.doc();
        let text = d.rope.to_string();
        *self.csv.borrow_mut() = CsvCache::build(d.id, d.rev, &text, next);
        let label = match next {
            None => "自動判定",
            Some(',') => "カンマ (,)",
            Some('\t') => "タブ (TAB)",
            Some(_) => "セミコロン (;)",
        };
        self.flash(&format!("区切り文字: {label}"));
        self.invalidate();
    }

    /// 表ビュー内のクリック(上部バーの区切り切替ボタン / セル選択)
    pub fn csv_click(&mut self, x: f32, y: f32) -> bool {
        if !self.csv_active() {
            return false;
        }
        let (x0, y0, x1, y1) = (
            self.ed_left(),
            self.ed_top(),
            self.ed_right(),
            self.work_bottom(),
        );
        if x < x0 || x >= x1 || y < y0 || y >= y1 {
            return false;
        }
        self.ensure_csv_cache();
        let sc = self.g.scale;
        let info_h = 26.0 * sc;
        if y < y0 + info_h {
            if x >= x1 - 140.0 * sc {
                self.csv_cycle_delim();
            }
            return true;
        }
        let rh = (self.g.lh + 6.0 * sc).max(22.0 * sc);
        let num_w = 54.0 * sc;
        let pad = 8.0 * sc;
        let row_idx = self.doc().csv_scroll_y + ((y - (y0 + info_h)) / rh) as usize;
        let scroll_x = self.doc().csv_scroll_x as f32;
        let mut cache = self.csv.borrow_mut();
        if row_idx < cache.rows.len() && x >= x0 + num_w {
            let mut cx = x0 + num_w - scroll_x;
            for (ci, &w) in cache.col_widths.iter().enumerate() {
                let cw = (w as f32 * self.g.cw + pad * 2.0).max(48.0 * sc);
                if x >= cx && x < cx + cw {
                    cache.sel = Some((row_idx, ci));
                    drop(cache);
                    self.invalidate();
                    return true;
                }
                cx += cw;
            }
        }
        true
    }

    pub fn csv_copy_cell(&mut self) -> bool {
        if !self.csv_active() {
            return false;
        }
        let cell = {
            let cache = self.csv.borrow();
            cache
                .sel
                .and_then(|(r, c)| cache.rows.get(r).and_then(|row| row.get(c)))
                .cloned()
        };
        if let Some(text) = cell {
            self.set_clipboard(&text);
            self.flash("選択中のセルをコピーしました");
        }
        true
    }

    pub fn csv_wheel(&mut self, rows: isize, shift: bool) -> bool {
        if !self.csv_active() {
            return false;
        }
        self.ensure_csv_cache();
        let total = self.csv.borrow().rows.len();
        let d = self.doc_mut();
        if shift {
            d.csv_scroll_x = (d.csv_scroll_x as isize + rows * 40).max(0) as usize;
        } else {
            let max = total.saturating_sub(1);
            d.csv_scroll_y = (d.csv_scroll_y as isize + rows).clamp(0, max as isize) as usize;
        }
        self.invalidate();
        true
    }

    pub fn csv_key(&mut self, vk: u16, ctrl: bool) -> bool {
        if !self.csv_active() {
            return false;
        }
        let page = self.page_lines() as isize;
        match VIRTUAL_KEY(vk) {
            VK_C if ctrl => self.csv_copy_cell(),
            VK_ESCAPE => {
                self.toggle_csv_view();
                true
            }
            VK_DOWN => self.csv_wheel(1, false),
            VK_UP => self.csv_wheel(-1, false),
            VK_NEXT => self.csv_wheel(page, false),
            VK_PRIOR => self.csv_wheel(-page, false),
            VK_RIGHT => self.csv_wheel(2, true),
            VK_LEFT => self.csv_wheel(-2, true),
            VK_HOME => {
                self.doc_mut().csv_scroll_y = 0;
                self.doc_mut().csv_scroll_x = 0;
                self.invalidate();
                true
            }
            _ => false,
        }
    }

    pub fn draw_csv(&self, rt: &ID2D1HwndRenderTarget, p: &Pal) {
        if !self.csv_active() {
            return;
        }
        self.ensure_csv_cache();
        let cache = self.csv.borrow();
        let sc = self.g.scale;
        let (x0, y0, x1, y1) = (
            self.ed_left(),
            self.ed_top(),
            self.ed_right(),
            self.work_bottom(),
        );
        let br = |c: u32, a: f32| unsafe { rt.CreateSolidColorBrush(&rgb(c, a), None).unwrap() };
        let (b_bg, b_surf, b_border, b_text, b_muted, b_accent) = (
            br(p.bg, 1.0),
            br(p.surface, 1.0),
            br(p.border, 1.0),
            br(p.text, 1.0),
            br(p.muted, 1.0),
            br(p.accent, 0.14),
        );
        let b_zebra = br(p.border, 0.22);
        let fmt = self.g.fmt.clone().unwrap();
        let rh = (self.g.lh + 6.0 * sc).max(22.0 * sc);
        let num_w = 54.0 * sc;
        let pad = 8.0 * sc;
        let scroll_x = self.doc().csv_scroll_x as f32;
        let scroll_y = self.doc().csv_scroll_y;
        let col_px: Vec<f32> = cache
            .col_widths
            .iter()
            .map(|&w| (w as f32 * self.g.cw + pad * 2.0).max(48.0 * sc))
            .collect();

        unsafe {
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: x0,
                    top: y0,
                    right: x1,
                    bottom: y1,
                },
                &b_surf,
            );
            // 上部情報バー
            let info_h = 26.0 * sc;
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: x0,
                    top: y0,
                    right: x1,
                    bottom: y0 + info_h,
                },
                &b_bg,
            );
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: x0,
                    top: y0 + info_h - 1.0,
                    right: x1,
                    bottom: y0 + info_h,
                },
                &b_border,
            );
            let kind = match cache.delim {
                '\t' => "TSV",
                ';' => "CSV(;)",
                _ => "CSV",
            };
            let trunc = if cache.truncated {
                " (先頭 50,000 行のみ表示)"
            } else {
                ""
            };
            let info = format!(
                "{kind} 表ビュー — {} 行 × {} 列{trunc}   [クリック+Ctrl+C: セルコピー / Esc: 編集]",
                cache.rows.len(),
                cache.col_widths.len()
            );
            self.ui_text(rt, &info, x0 + 10.0 * sc, y0 + info_h / 2.0, &b_muted);
            let delim_btn = match cache.forced_delim {
                None => "区切り: 自動 ▾",
                Some(',') => "区切り: , ▾",
                Some('\t') => "区切り: TAB ▾",
                Some(_) => "区切り: ; ▾",
            };
            let bw = self.ui_width(delim_btn);
            self.ui_text(
                rt,
                delim_btn,
                x1 - bw - 12.0 * sc,
                y0 + info_h / 2.0,
                &b_text,
            );

            let table_top = y0 + info_h;
            rt.PushAxisAlignedClip(
                &D2D_RECT_F {
                    left: x0,
                    top: table_top,
                    right: x1,
                    bottom: y1,
                },
                D2D1_ANTIALIAS_MODE_ALIASED,
            );
            let vis = (((y1 - table_top) / rh).ceil() as usize).max(1);
            for i in 0..vis {
                let row_idx = scroll_y + i;
                let Some(cells) = cache.rows.get(row_idx) else {
                    break;
                };
                let y = table_top + i as f32 * rh;
                if row_idx == 0 {
                    rt.FillRectangle(
                        &D2D_RECT_F {
                            left: x0,
                            top: y,
                            right: x1,
                            bottom: y + rh,
                        },
                        &b_accent,
                    );
                } else if row_idx % 2 == 1 {
                    rt.FillRectangle(
                        &D2D_RECT_F {
                            left: x0,
                            top: y,
                            right: x1,
                            bottom: y + rh,
                        },
                        &b_zebra,
                    );
                }
                // 行番号
                let num = (row_idx + 1).to_string();
                let u_num: Vec<u16> = num.encode_utf16().collect();
                rt.DrawText(
                    &u_num,
                    &fmt,
                    &D2D_RECT_F {
                        left: x0 + 6.0 * sc,
                        top: y + (rh - self.g.lh) / 2.0 + self.g.ty,
                        right: x0 + num_w - 6.0 * sc,
                        bottom: y + rh,
                    },
                    &b_muted,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
                // セル
                let mut cx = x0 + num_w - scroll_x;
                for (ci, cw) in col_px.iter().enumerate() {
                    let next_x = cx + *cw;
                    if next_x >= x0 + num_w && cx <= x1 {
                        let draw_l = cx.max(x0 + num_w);
                        if let Some(cell) = cells.get(ci) {
                            let shown: String = cell.chars().take(MAX_COL_CHARS).collect();
                            let u: Vec<u16> = shown.encode_utf16().collect();
                            rt.DrawText(
                                &u,
                                &fmt,
                                &D2D_RECT_F {
                                    left: draw_l + pad,
                                    top: y + (rh - self.g.lh) / 2.0 + self.g.ty,
                                    right: (next_x - pad).max(draw_l + pad),
                                    bottom: y + rh,
                                },
                                &b_text,
                                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                                DWRITE_MEASURING_MODE_NATURAL,
                            );
                        }
                        // 縦罫線
                        rt.FillRectangle(
                            &D2D_RECT_F {
                                left: next_x - 1.0,
                                top: y,
                                right: next_x,
                                bottom: y + rh,
                            },
                            &b_border,
                        );
                        if cache.sel == Some((row_idx, ci)) {
                            rt.DrawRectangle(
                                &D2D_RECT_F {
                                    left: draw_l + 1.0,
                                    top: y + 1.0,
                                    right: (next_x - 1.0).max(draw_l + 1.0),
                                    bottom: y + rh - 1.0,
                                },
                                &br(p.accent, 0.9),
                                1.5 * sc,
                                None,
                            );
                        }
                    }
                    cx = next_x;
                }
                // 横罫線
                rt.FillRectangle(
                    &D2D_RECT_F {
                        left: x0,
                        top: y + rh - 1.0,
                        right: x1,
                        bottom: y + rh,
                    },
                    &b_border,
                );
            }
            // 行番号の右罫線
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: x0 + num_w - 1.0,
                    top: table_top,
                    right: x0 + num_w,
                    bottom: y1,
                },
                &b_border,
            );
            rt.PopAxisAlignedClip();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_and_tsv_parsing_handles_quotes_and_escapes() {
        assert_eq!(detect_delimiter("a,b,c\n1,2,3\n"), ',');
        assert_eq!(detect_delimiter("a\tb\tc\n1\t2\t3\n"), '\t');
        assert_eq!(
            parse_row(r#"1,"hello, ""world""",日本語"#, ','),
            vec!["1", r#"hello, "world""#, "日本語"]
        );
    }

    #[test]
    fn csv_cache_computes_column_widths_with_fullwidth() {
        let c = CsvCache::build(1, 1, "id,name\n1,そばメモ\n", None);
        assert_eq!(c.rows.len(), 2);
        assert_eq!(c.col_widths, vec![3, 8]); // "そばメモ" = 4 fullwidth = 8 cols
        let semi = CsvCache::build(1, 1, "a;b\n1;2\n", Some(';'));
        assert_eq!(semi.rows[0], vec!["a", "b"]);
    }
}
