//! 文字化け警告バー(mojibake)と末尾追従(tail)モード。
//! コア(sobapad-core)の `mojibake` / `tail` をネイティブ UI に接続する。

use std::path::Path;

use sobapad_core::file::{decode_detailed, encoding_for_label, stamp_of};
use sobapad_core::mojibake::{Candidate, rank_candidates};
use sobapad_core::tail::{tail_read_at, unsupported};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;

use crate::app::App;
use crate::doc::Doc;
use crate::gfx::{Pal, rgb};

/// 文字化け候補の試し読み上限(4MB)
const SAMPLE_BYTES: usize = 4 * 1024 * 1024;
/// tail の 1 回あたり読み込み上限(64MB)
const TAIL_READ_CAP: u64 = 64 * 1024 * 1024;

/// 文字化けの疑いがあるときの通知バー情報
#[derive(Debug, Clone)]
pub struct MojibakeInfo {
    pub replacement_chars: usize,
    pub candidates: Vec<Candidate>,
    pub dismissed: bool,
}

impl MojibakeInfo {
    /// デコード結果から警告が必要か判定し、必要なら候補一覧を作る。
    /// 手動指定で読んだ場合は置換文字があるときだけ警告。自動判定なら自信なしでも警告。
    pub fn detect(
        bytes: &[u8],
        current_encoding: &str,
        replacement_chars: usize,
        confident: bool,
        manual: bool,
    ) -> Option<Self> {
        if replacement_chars == 0 && (manual || confident) {
            return None;
        }
        let sample = &bytes[..bytes.len().min(SAMPLE_BYTES)];
        let body = sample
            .strip_prefix(&[0xEF, 0xBB, 0xBF][..])
            .unwrap_or(sample);
        let mut candidates: Vec<Candidate> = rank_candidates(body, None)
            .into_iter()
            .filter(|c| !c.encoding.eq_ignore_ascii_case(current_encoding))
            .take(4)
            .collect();
        if replacement_chars == 0 && candidates.is_empty() {
            return None;
        }
        // 置換文字があるのに別候補がなければ空のままでも警告自体は出す
        candidates.truncate(4);
        Some(MojibakeInfo {
            replacement_chars,
            candidates,
            dismissed: false,
        })
    }

    pub fn visible(&self) -> bool {
        !self.dismissed
    }
}

/// 末尾追従(tail)モードの状態
#[derive(Debug, Clone)]
pub struct TailState {
    pub offset: u64,
    pub missing: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BannerHit {
    Candidate(usize),
    Close,
}

struct BRect {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

impl BRect {
    fn has(&self, x: f32, y: f32) -> bool {
        x >= self.x0 && x < self.x1 && y >= self.y0 && y < self.y1
    }
    fn d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.x0,
            top: self.y0,
            right: self.x1,
            bottom: self.y1,
        }
    }
}

fn last_newline_end(bytes: &[u8]) -> usize {
    bytes.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1)
}

impl App {
    /// 現在の文書が末尾追従中(読み取り専用)か
    pub fn is_readonly(&self) -> bool {
        self.doc().tail.is_some()
    }

    /// 読み取り専用ならフラッシュを出して true を返す
    pub fn reject_if_readonly(&mut self) -> bool {
        if self.is_readonly() {
            self.flash("末尾追従中は編集できません(ステータスバーの「追従中」で解除)");
            true
        } else {
            false
        }
    }

    /// 文字化け警告バーの高さ(非表示なら 0)
    pub fn banner_h(&self) -> f32 {
        if self.doc().mojibake.as_ref().is_some_and(|m| m.visible()) {
            32.0 * self.g.scale
        } else {
            0.0
        }
    }

    fn banner_message(&self) -> String {
        let Some(m) = self.doc().mojibake.as_ref() else {
            return String::new();
        };
        if m.replacement_chars > 0 {
            format!(
                "\u{26a0} 文字化けの可能性があります(読めない文字 {} 件)  開き直す:",
                m.replacement_chars
            )
        } else {
            "\u{26a0} 文字コードの判定に自信がありません  開き直す:".to_string()
        }
    }

    fn banner_layout(&self) -> Vec<(BannerHit, BRect, String)> {
        let mut out = Vec::new();
        let Some(m) = self.doc().mojibake.as_ref().filter(|m| m.visible()) else {
            return out;
        };
        let sc = self.g.scale;
        let y0 = self.g.top_px;
        let h = self.banner_h();
        let msg = self.banner_message();
        let mut x = self.ed_left() + 12.0 * sc + self.ui_width(&msg) + 10.0 * sc;
        let right_lim = self.ed_right() - 36.0 * sc;
        let by0 = y0 + 4.0 * sc;
        let by1 = y0 + h - 4.0 * sc;
        for (i, c) in m.candidates.iter().enumerate() {
            let label = c.encoding.clone();
            let w = self.ui_width(&label) + 14.0 * sc;
            if x + w > right_lim {
                break;
            }
            out.push((
                BannerHit::Candidate(i),
                BRect {
                    x0: x,
                    y0: by0,
                    x1: x + w,
                    y1: by1,
                },
                label,
            ));
            x += w + 6.0 * sc;
        }
        out.push((
            BannerHit::Close,
            BRect {
                x0: self.ed_right() - 32.0 * sc,
                y0: by0,
                x1: self.ed_right() - 8.0 * sc,
                y1: by1,
            },
            "\u{00d7}".into(),
        ));
        out
    }

    pub fn banner_hover(&self, x: f32, y: f32) -> Option<BannerHit> {
        if self.banner_h() <= 0.0 || y < self.g.top_px || y >= self.g.top_px + self.banner_h() {
            return None;
        }
        self.banner_layout()
            .into_iter()
            .find(|(_, r, _)| r.has(x, y))
            .map(|(h, _, _)| h)
    }

    pub fn banner_click(&mut self, x: f32, y: f32) -> bool {
        if self.banner_h() <= 0.0 || y < self.g.top_px || y >= self.g.top_px + self.banner_h() {
            return false;
        }
        let hit = self.banner_hover(x, y);
        match hit {
            Some(BannerHit::Close) => {
                if let Some(m) = self.doc_mut().mojibake.as_mut() {
                    m.dismissed = true;
                }
                self.reveal();
            }
            Some(BannerHit::Candidate(i)) => {
                let enc = self
                    .doc()
                    .mojibake
                    .as_ref()
                    .and_then(|m| m.candidates.get(i))
                    .map(|c| c.encoding.clone());
                if let Some(enc) = enc {
                    self.reopen_as_str(&enc);
                }
            }
            None => {}
        }
        true
    }

    pub fn draw_banner(&self, rt: &ID2D1HwndRenderTarget, p: &Pal) {
        let h = self.banner_h();
        if h <= 0.0 {
            return;
        }
        let sc = self.g.scale;
        let y0 = self.g.top_px;
        let y1 = y0 + h;
        let x0 = self.ed_left();
        let x1 = self.ed_right();
        let br = |c: D2D1_COLOR_F| unsafe { rt.CreateSolidColorBrush(&c, None).unwrap() };
        let bg = if self.dark {
            D2D1_COLOR_F {
                r: 0.25,
                g: 0.19,
                b: 0.08,
                a: 1.0,
            }
        } else {
            D2D1_COLOR_F {
                r: 1.0,
                g: 0.96,
                b: 0.84,
                a: 1.0,
            }
        };
        let btn_bg = if self.dark {
            D2D1_COLOR_F {
                r: 0.34,
                g: 0.26,
                b: 0.12,
                a: 1.0,
            }
        } else {
            D2D1_COLOR_F {
                r: 0.97,
                g: 0.89,
                b: 0.68,
                a: 1.0,
            }
        };
        let b_bg = br(bg);
        let b_btn = br(btn_bg);
        let b_hov = br(rgb(p.accent, 0.25));
        let b_fg = br(rgb(p.text, 1.0));
        let b_border = br(rgb(p.border, 1.0));
        unsafe {
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: x0,
                    top: y0,
                    right: x1,
                    bottom: y1,
                },
                &b_bg,
            );
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: x0,
                    top: y1 - 1.0,
                    right: x1,
                    bottom: y1,
                },
                &b_border,
            );
            let yc = (y0 + y1) / 2.0;
            let msg = self.banner_message();
            self.ui_text(rt, &msg, x0 + 12.0 * sc, yc, &b_fg);
            for (hit, r, label) in self.banner_layout() {
                let hot = self.hover == crate::hover::Hover::Banner(hit);
                let rr = D2D1_ROUNDED_RECT {
                    rect: r.d2d(),
                    radiusX: 4.0 * sc,
                    radiusY: 4.0 * sc,
                };
                if hit != BannerHit::Close || hot {
                    rt.FillRoundedRectangle(&rr, if hot { &b_hov } else { &b_btn });
                }
                let tw = self.ui_width(&label);
                self.ui_text(rt, &label, (r.x0 + r.x1 - tw) / 2.0, yc, &b_fg);
            }
        }
    }

    // ---- 末尾追従(tail)モード ----

    /// 末尾追従(tail)モードを切り替える
    pub fn toggle_tail(&mut self) {
        if self.doc().tail.is_some() {
            self.doc_mut().tail = None;
            self.flash("末尾追従を終了しました");
            self.invalidate();
            return;
        }
        let Some(path) = self.doc().path.clone() else {
            self.flash("保存されたファイルでのみ末尾追従できます");
            return;
        };
        if self.doc().dirty {
            self.flash("未保存の変更があります。保存してから末尾追従を開始してください");
            return;
        }
        let enc_name = self.doc().meta.encoding.clone();
        let Some(enc) = encoding_for_label(&enc_name) else {
            self.flash("この文字コードでは末尾追従できません");
            return;
        };
        if unsupported(enc) {
            self.flash("UTF-16 / ISO-2022-JP では末尾追従できません");
            return;
        }
        match start_tail(&path, &enc_name) {
            Ok((text, meta, offset)) => {
                let d = self.doc_mut();
                d.replace_for_tail(&text, meta, stamp_of(&path));
                d.tail = Some(TailState {
                    offset,
                    missing: false,
                });
                let end = d.len_chars();
                d.caret = end;
                d.anchor = end;
                self.reveal();
                self.flash("末尾追従を開始しました(読み取り専用)");
            }
            Err(e) => self.flash(&format!("末尾追従を開始できませんでした: {e}")),
        }
    }

    /// 1 秒ごとに呼ばれ、末尾追従中のタブに追記があれば取り込む
    pub fn tail_tick(&mut self) {
        let mut active_changed = false;
        let page = self.page_lines();
        for i in 0..self.docs.len() {
            let (Some(path), Some(ts)) = (self.docs[i].path.clone(), self.docs[i].tail.clone())
            else {
                continue;
            };
            let enc_name = self.docs[i].meta.encoding.clone();
            let Some(enc) = encoding_for_label(&enc_name) else {
                continue;
            };
            let Ok((chunk, text)) = tail_read_at(&path, ts.offset, enc, TAIL_READ_CAP) else {
                continue;
            };
            match chunk.status {
                "appended" => {
                    let at_bottom = self.docs[i].top + page + 2 >= self.docs[i].line_count().max(1);
                    let d = &mut self.docs[i];
                    d.append_tail(&text, chunk.stamp);
                    if let Some(t) = d.tail.as_mut() {
                        t.offset = chunk.offset;
                        t.missing = false;
                    }
                    if at_bottom {
                        let end = d.len_chars();
                        d.caret = end;
                        d.anchor = end;
                        d.top = d.line_count().saturating_sub(page);
                        d.top_sub = 0;
                    }
                    if i == self.active {
                        active_changed = true;
                    }
                }
                "truncated" => {
                    if let Ok((whole, meta, offset)) = start_tail(&path, &enc_name) {
                        let d = &mut self.docs[i];
                        d.replace_for_tail(&whole, meta, stamp_of(&path));
                        d.tail = Some(TailState {
                            offset,
                            missing: false,
                        });
                        let end = d.len_chars();
                        d.caret = end;
                        d.anchor = end;
                        d.top = d.line_count().saturating_sub(page);
                        d.top_sub = 0;
                        if i == self.active {
                            active_changed = true;
                        }
                    }
                }
                "missing" => {
                    if let Some(t) = self.docs[i].tail.as_mut()
                        && !t.missing
                    {
                        t.missing = true;
                        if i == self.active {
                            active_changed = true;
                        }
                    }
                }
                _ => {}
            }
        }
        if active_changed {
            self.invalidate();
        }
    }
}

fn start_tail(
    path: &Path,
    encoding: &str,
) -> Result<(String, sobapad_core::file::FileMeta, u64), sobapad_core::file::FileError> {
    let bytes = std::fs::read(path)?;
    let cut = last_newline_end(&bytes);
    let whole = decode_detailed(&bytes, Some(encoding))?;
    let text = if cut == 0 {
        String::new()
    } else {
        decode_detailed(&bytes[..cut], Some(&whole.meta.encoding))?.text
    };
    Ok((text, whole.meta, cut as u64))
}

impl Doc {
    /// 末尾追従の開始・ローテーション時の本文差し替え(Undo/dirty を汚さない)
    pub fn replace_for_tail(
        &mut self,
        text: &str,
        meta: sobapad_core::file::FileMeta,
        stamp: Option<sobapad_core::file::FileStamp>,
    ) {
        self.rope = ropey::Rope::from_str(text);
        self.meta = meta;
        self.stamp = stamp;
        self.undo.clear();
        self.redo.clear();
        self.extra.clear();
        self.folds.clear();
        self.hidden.clear();
        self.dirty = false;
        self.rev += 1;
        self.detect_language();
    }

    /// 末尾追従で追記されたテキストを末尾へ追加(Undo/dirty を汚さない)
    pub fn append_tail(&mut self, text: &str, stamp: Option<sobapad_core::file::FileStamp>) {
        if text.is_empty() {
            return;
        }
        let end = self.rope.len_chars();
        if let Some(sy) = self.syntax.as_mut() {
            sy.record_edit(&self.rope, end, 0, text);
        }
        self.rope.insert(end, text);
        self.stamp = stamp;
        self.rev += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sobapad_core::file::{FileMeta, LineEnding, count_replacement, encode};

    #[test]
    fn mojibake_detected_when_sjis_read_as_utf8() {
        let meta = FileMeta {
            encoding: "Shift_JIS".into(),
            bom: false,
            line_ending: LineEnding::Lf,
            mixed_line_endings: false,
        };
        let sjis = encode("日本語のテスト文章です。文字化けを検出します。", &meta).unwrap();
        let dec = decode_detailed(&sjis, Some("UTF-8")).unwrap();
        let repl = count_replacement(&dec.text);
        assert!(repl > 0);
        let info = MojibakeInfo::detect(&sjis, &dec.meta.encoding, repl, dec.confident, true)
            .expect("文字化け警告が出るべき");
        assert!(info.visible());
        assert_eq!(info.candidates[0].encoding, "Shift_JIS");
    }

    #[test]
    fn no_mojibake_for_clean_utf8() {
        let bytes = "きれいな UTF-8 の日本語テキストです。".as_bytes();
        let dec = decode_detailed(bytes, None).unwrap();
        let repl = count_replacement(&dec.text);
        assert_eq!(repl, 0);
        assert!(dec.confident);
        assert!(
            MojibakeInfo::detect(bytes, &dec.meta.encoding, repl, dec.confident, false).is_none()
        );
    }

    #[test]
    fn doc_append_tail_preserves_clean_state() {
        let mut d = Doc::with_text("line1\n", None, crate::doc::default_meta(), None);
        assert!(!d.dirty);
        d.append_tail("line2\n", None);
        assert!(!d.dirty);
        assert!(d.undo.is_empty());
        assert_eq!(d.rope.to_string(), "line1\nline2\n");
    }
}
