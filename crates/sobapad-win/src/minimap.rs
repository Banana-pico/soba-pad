//! ミニマップ(エディタ右端の縮小プレビュー)。
//! 文書全体の輪郭・現在の表示範囲(ビューポート)・ブックマーク行を軽量に描画し、
//! クリック・ドラッグで目的の行へ素早くジャンプできる。

use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::UI::Input::KeyboardAndMouse::SetCapture;

use crate::app::App;
use crate::gfx::{Pal, rgb};

/// ミニマップの幅(論理 px)
const MINIMAP_W: f32 = 72.0;

#[derive(Default)]
pub struct MinimapState {
    pub dragging: bool,
}

/// ミニマップ上の相対位置 `frac`(0.0..=1.0) を先頭論理行へ変換する
pub fn frac_to_top_line(frac: f32, total_lines: usize, visible_lines: usize) -> usize {
    if total_lines <= visible_lines {
        return 0;
    }
    let max_top = total_lines - visible_lines;
    ((frac.clamp(0.0, 1.0) * max_top as f32).round() as usize).min(max_top)
}

impl App {
    pub fn minimap_w(&self) -> f32 {
        if self.settings.minimap && !self.md_active() && !self.csv_active() {
            MINIMAP_W * self.g.scale
        } else {
            0.0
        }
    }

    fn minimap_rect(&self) -> Option<(f32, f32, f32, f32)> {
        let w = self.minimap_w();
        if w <= 0.0 {
            return None;
        }
        let r = self.ed_right() - 12.0 * self.g.scale;
        let l = (r - w).max(self.ed_left());
        Some((l, self.ed_top(), r, self.work_bottom()))
    }

    pub fn minimap_has(&self, x: f32, y: f32) -> bool {
        let Some((l, t, r, b)) = self.minimap_rect() else {
            return false;
        };
        x >= l && x < r && y >= t && y < b
    }

    pub fn toggle_minimap(&mut self) {
        self.settings.minimap = !self.settings.minimap;
        let _ = sobapad_core::settings::write_settings(&self.data_dir, &self.settings);
        self.flash(if self.settings.minimap {
            "ミニマップを表示しました"
        } else {
            "ミニマップを非表示にしました"
        });
        self.invalidate();
    }

    fn minimap_jump_y(&mut self, y: f32) {
        let Some((_, t, _, b)) = self.minimap_rect() else {
            return;
        };
        let h = (b - t).max(1.0);
        let frac = ((y - t) / h).clamp(0.0, 1.0);
        let total = self.doc().line_count();
        let vis = self.page_lines();
        let top = frac_to_top_line(frac, total, vis);
        let d = self.doc_mut();
        d.top = top;
        d.top_sub = 0;
        self.invalidate();
    }

    pub fn minimap_click(&mut self, x: f32, y: f32) -> bool {
        if !self.minimap_has(x, y) {
            return false;
        }
        self.minimap.dragging = true;
        unsafe {
            SetCapture(self.hwnd);
        }
        self.minimap_jump_y(y);
        true
    }

    pub fn minimap_move(&mut self, y: f32) -> bool {
        if !self.minimap.dragging {
            return false;
        }
        self.minimap_jump_y(y);
        true
    }

    pub fn minimap_up(&mut self) {
        self.minimap.dragging = false;
    }

    pub fn draw_minimap(&self, rt: &ID2D1HwndRenderTarget, p: &Pal) {
        let Some((l, t, r, b)) = self.minimap_rect() else {
            return;
        };
        let h = (b - t).max(1.0);
        let w = (r - l).max(1.0);
        let sc = self.g.scale;
        let d = self.doc();
        let total = d.line_count().max(1);
        let vis = self.page_lines().max(1);
        let br = |c: u32, a: f32| unsafe { rt.CreateSolidColorBrush(&rgb(c, a), None).unwrap() };
        let b_bg = br(p.bg, 0.72);
        let b_border = br(p.border, 0.7);
        let b_line = br(p.muted, 0.45);
        let b_vp = br(p.accent, 0.16);
        let b_vp_bd = br(p.accent, 0.45);
        let b_bm = br(p.accent, 0.9);
        unsafe {
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: l,
                    top: t,
                    right: r,
                    bottom: b,
                },
                &b_bg,
            );
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: l,
                    top: t,
                    right: l + 1.0,
                    bottom: b,
                },
                &b_border,
            );

            // 表示範囲(ビューポート)の強調
            let row_px = (h / total as f32).min(2.5 * sc);
            let used_h = (row_px * total as f32).min(h);
            let vp_y0 = t + (d.top.min(total) as f32 / total as f32) * used_h;
            let vp_h = ((vis as f32 / total as f32) * used_h).max(14.0 * sc).min(h);
            let vp_y1 = (vp_y0 + vp_h).min(b);
            let vp_rect = D2D_RECT_F {
                left: l + 1.0,
                top: vp_y0,
                right: r,
                bottom: vp_y1,
            };
            rt.FillRectangle(&vp_rect, &b_vp);
            rt.DrawRectangle(&vp_rect, &b_vp_bd, 1.0, None);

            // 本文の縮小バー(最大 300 本にサンプリングして常に超高速)
            let samples = ((used_h / (2.0 * sc)).floor() as usize)
                .clamp(1, 300)
                .min(total);
            let pad = 4.0 * sc;
            let bar_max = (w - pad * 2.0).max(4.0);
            for s in 0..samples {
                let line = (s * total) / samples;
                let ll = d.line_len(line);
                if ll == 0 {
                    continue;
                }
                let lead = d
                    .rope
                    .line(line)
                    .chars()
                    .take(40)
                    .take_while(|c| matches!(c, ' ' | '\t'))
                    .count();
                let x0 = l + pad + ((lead as f32 / 100.0) * bar_max).min(bar_max * 0.6);
                let len_w = (((ll.saturating_sub(lead)) as f32 / 100.0) * bar_max)
                    .clamp(2.0 * sc, (l + w - pad - x0).max(2.0 * sc));
                let y = t + (s as f32 / samples as f32) * used_h;
                rt.FillRectangle(
                    &D2D_RECT_F {
                        left: x0,
                        top: y,
                        right: (x0 + len_w).min(r - pad),
                        bottom: (y + 1.4 * sc).min(b),
                    },
                    &b_line,
                );
            }

            // ブックマーク行の印
            for &bm in &d.bookmarks {
                if bm < total {
                    let y = t + (bm as f32 / total as f32) * used_h;
                    rt.FillRectangle(
                        &D2D_RECT_F {
                            left: l + 2.0 * sc,
                            top: y,
                            right: r - 2.0 * sc,
                            bottom: (y + 2.0 * sc).min(b),
                        },
                        &b_bm,
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frac_to_top_line_clamps_within_document_bounds() {
        assert_eq!(frac_to_top_line(0.0, 100, 20), 0);
        assert_eq!(frac_to_top_line(0.5, 100, 20), 40);
        assert_eq!(frac_to_top_line(1.0, 100, 20), 80);
        assert_eq!(frac_to_top_line(1.5, 100, 20), 80);
        assert_eq!(frac_to_top_line(0.5, 10, 20), 0);
    }
}
