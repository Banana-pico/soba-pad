//! 制御文字・見えない文字の札と、空白・タブ・改行の可視化(現行 marks.ts と同じ規則)。
//! 札の幅は DirectWrite の「文字ごとの最小幅」で確保する(文字数は変えないので、位置計算はそのまま使える)。

use sobapad_core::file::LineEnding;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;

use crate::app::App;
use crate::gfx::{Pal, rgb};
use crate::layout::RowRef;

const CTRL_NAMES: [&str; 32] = [
    "NUL", "SOH", "STX", "ETX", "EOT", "ENQ", "ACK", "BEL", "BS", "HT", "LF", "VT", "FF", "CR",
    "SO", "SI", "DLE", "DC1", "DC2", "DC3", "DC4", "NAK", "SYN", "ETB", "CAN", "EM", "SUB", "ESC",
    "FS", "GS", "RS", "US",
];

/// 名前付きの札で表示する文字(常に表示。タブは空白の可視化側で扱うので除く)
pub fn label(c: char) -> Option<&'static str> {
    match c as u32 {
        9 => None,
        n if n < 32 => Some(CTRL_NAMES[n as usize]),
        127 => Some("DEL"),
        0x3000 => Some("全角空白"),
        0xa0 => Some("NBSP"),
        0xfeff => Some("BOM"),
        0x200b => Some("ZWSP"),
        0x200d => Some("ZWJ"),
        // 表示順を入れ替える制御文字(Trojan Source)は、見えないままにしない
        0x200c => Some("ZWNJ"),
        0x200e => Some("LRM"),
        0x200f => Some("RLM"),
        0x202a => Some("LRE"),
        0x202b => Some("RLE"),
        0x202c => Some("PDF"),
        0x202d => Some("LRO"),
        0x202e => Some("RLO"),
        0x2060 => Some("WJ"),
        0x2066 => Some("LRI"),
        0x2067 => Some("RLI"),
        0x2068 => Some("FSI"),
        0x2069 => Some("PDI"),
        _ => None,
    }
}

fn eol_text(e: LineEnding) -> &'static str {
    match e {
        LineEnding::Crlf => "CRLF",
        LineEnding::Lf => "LF",
        LineEnding::Cr => "CR",
    }
}

/// 論理行の末尾に出す札の文字: 改行のある行は改行コード名、最終行は EOF。
/// 末尾が改行で終わる文書では、EOF は最後の空行に出る(末尾改行の有無が見分けられる)
fn end_text(line: usize, line_count: usize, e: LineEnding) -> &'static str {
    if line + 1 < line_count {
        eol_text(e)
    } else {
        "EOF"
    }
}

/// 表示文字列 `shown` は `plain` のどこかに IME の未確定文字を差し込んだもの。
/// 差し込み位置(UTF-16 単位)と差し込んだ長さを返す。差し込みがなければ None。
/// 札・点・矢印を未確定文字の後ろへずらして、入力中の文字と重ならないようにするため
fn comp_shift(plain: &str, shown: &str) -> Option<(u32, u32)> {
    let (p, s): (Vec<u16>, Vec<u16>) = (
        plain.encode_utf16().collect(),
        shown.encode_utf16().collect(),
    );
    if s.len() <= p.len() {
        return None;
    }
    let at = p.iter().zip(&s).take_while(|(a, b)| a == b).count();
    Some((at as u32, (s.len() - p.len()) as u32))
}

impl App {
    fn tiny_layout(&self, s: &str) -> IDWriteTextLayout {
        let u: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            self.g
                .dw
                .as_ref()
                .unwrap()
                .CreateTextLayout(&u, self.g.tiny_fmt.as_ref().unwrap(), 10000.0, 100.0)
                .unwrap()
        }
    }

    pub(crate) fn tiny_width(&self, s: &str) -> f32 {
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe {
            let _ = self.tiny_layout(s).GetMetrics(&mut m);
        }
        m.width
    }

    fn tiny_text(
        &self,
        rt: &ID2D1HwndRenderTarget,
        s: &str,
        x: f32,
        yc: f32,
        b: &ID2D1SolidColorBrush,
    ) {
        let l = self.tiny_layout(s);
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe {
            let _ = l.GetMetrics(&mut m);
            rt.DrawTextLayout(
                windows_numerics::Vector2 {
                    X: x,
                    Y: yc - m.height / 2.0,
                },
                &l,
                b,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }
    }

    /// 札の幅(余白込み)。この幅を、その文字の最小幅として確保する
    pub(crate) fn badge_width(&self, label: &str) -> f32 {
        self.tiny_width(label) + 6.0 * self.g.scale
    }

    /// 1 つの表示行の可視化: 札・空白の点・タブの矢印・行末の改行コード名。
    /// `plain` は本文だけ、`shown` は IME の未確定文字を含む表示どおりの文字列
    pub fn draw_marks(
        &self,
        rt: &ID2D1HwndRenderTarget,
        r: &RowRef,
        y: f32,
        tx: f32,
        (plain, shown): (&str, &str),
        p: &Pal,
    ) {
        let (sc, lh) = (self.g.scale, self.g.lh);
        let yc = y + lh / 2.0;
        // 未確定文字がある行は、未確定文字を含む表示どおりの位置に描く(重なって透けないように)
        let shift = comp_shift(plain, shown);
        let layout = self.layout(if shift.is_some() { shown } else { plain });
        let x_at = |u16idx: u32| -> f32 {
            let u16idx = match shift {
                Some((at, n)) if u16idx >= at => u16idx + n,
                _ => u16idx,
            };
            let (mut x, mut yy) = (0f32, 0f32);
            let mut m = DWRITE_HIT_TEST_METRICS::default();
            unsafe {
                let _ = layout.HitTestTextPosition(u16idx, false, &mut x, &mut yy, &mut m);
            }
            tx + x
        };
        unsafe {
            let br = |c: u32, a: f32| rt.CreateSolidColorBrush(&rgb(c, a), None).unwrap();
            let (b_badge, b_white, b_muted, b_border) = (
                br(0xc42b1c, 1.0),
                br(0xffffff, 1.0),
                br(p.muted, 1.0),
                br(p.border, 1.0),
            );
            let mut u = 0u32;
            for c in plain.chars() {
                let n = c.len_utf16() as u32;
                if let Some(lab) = label(c) {
                    let (x0, x1) = (x_at(u), x_at(u + n));
                    let rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: x0 + 1.0,
                            top: yc - 7.0 * sc,
                            right: x1 - 1.0,
                            bottom: yc + 6.0 * sc,
                        },
                        radiusX: 3.0 * sc,
                        radiusY: 3.0 * sc,
                    };
                    rt.FillRoundedRectangle(&rr, &b_badge);
                    self.tiny_text(rt, lab, x0 + 3.0 * sc, yc, &b_white);
                } else if self.show_marks && c == ' ' {
                    // 空白は中央の小さな点(現行: radial-gradient の点)
                    let cx = (x_at(u) + x_at(u + n)) / 2.0;
                    let dot = D2D1_ELLIPSE {
                        point: windows_numerics::Vector2 {
                            X: cx,
                            Y: yc + 1.0 * sc,
                        },
                        radiusX: 1.1 * sc,
                        radiusY: 1.1 * sc,
                    };
                    rt.FillEllipse(&dot, &b_muted);
                } else if self.show_marks && c == '\t' {
                    // タブは幅の右端に寄せた矢印
                    let (x0, x1) = (x_at(u), x_at(u + n));
                    let (a, b) = ((x0 + 2.0 * sc).min(x1), (x1 - 2.0 * sc).max(x0));
                    if b - a > 4.0 * sc {
                        let v = |x: f32, y: f32| windows_numerics::Vector2 { X: x, Y: y };
                        rt.DrawLine(v(a, yc), v(b, yc), &b_muted, 1.0, None);
                        rt.DrawLine(
                            v(b - 3.0 * sc, yc - 3.0 * sc),
                            v(b, yc),
                            &b_muted,
                            1.0,
                            None,
                        );
                        rt.DrawLine(
                            v(b - 3.0 * sc, yc + 3.0 * sc),
                            v(b, yc),
                            &b_muted,
                            1.0,
                            None,
                        );
                    }
                }
                u += n;
            }
            // 行末の改行コード名。最終行には改行がないので、代わりにファイル終端(EOF)を示す
            let d = self.doc();
            if self.show_marks && r.last {
                let text = end_text(r.line, d.line_count(), d.meta.line_ending);
                let x0 = x_at(plain.encode_utf16().count() as u32) + 4.0 * sc;
                let w = self.tiny_width(text) + 6.0 * sc;
                let rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: x0,
                        top: yc - 6.0 * sc,
                        right: x0 + w,
                        bottom: yc + 6.0 * sc,
                    },
                    radiusX: 3.0 * sc,
                    radiusY: 3.0 * sc,
                };
                rt.DrawRoundedRectangle(&rr, &b_border, 1.0, None);
                self.tiny_text(rt, text, x0 + 3.0 * sc, yc, &b_muted);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn special_characters_have_names_and_ordinary_text_does_not() {
        assert_eq!(label('\u{0}'), Some("NUL"));
        assert_eq!(label('\u{1b}'), Some("ESC"));
        assert_eq!(label('\u{7f}'), Some("DEL"));
        assert_eq!(label('\u{3000}'), Some("全角空白"));
        assert_eq!(label('\u{a0}'), Some("NBSP"));
        assert_eq!(label('\t'), None); // タブは空白の可視化で扱う
        assert_eq!(label('a'), None);
        assert_eq!(label(' '), None);
    }

    #[test]
    fn last_line_shows_eof_and_other_lines_show_the_line_ending() {
        assert_eq!(end_text(0, 3, LineEnding::Crlf), "CRLF");
        assert_eq!(end_text(1, 3, LineEnding::Lf), "LF");
        assert_eq!(end_text(2, 3, LineEnding::Lf), "EOF");
        // 空の文書(1 行)でも終端が分かる
        assert_eq!(end_text(0, 1, LineEnding::Cr), "EOF");
    }

    #[test]
    fn composition_shift_finds_where_the_ime_text_was_inserted() {
        assert_eq!(comp_shift("abc", "abc"), None);
        assert_eq!(comp_shift("", "あい"), Some((0, 2)));
        assert_eq!(comp_shift("ab cd", "ab かcd"), Some((3, 1)));
        // 行末の差し込み: EOF の札は未確定文字の後ろへ
        assert_eq!(comp_shift("ab", "abにほん"), Some((2, 3)));
    }
}
