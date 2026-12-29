//! 簡易テキスト印刷(Win32 標準 PrintDlgW + GDI)。外部依存なしで現在の文書を複数ページ印刷する。

use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::Xps::*;
use windows::Win32::UI::Controls::Dialogs::*;
use windows::core::PCWSTR;

use crate::app::App;

/// 長い行を指定桁数(半角換算)で折り返して印刷用行リストを作る
pub fn wrap_for_print(text: &str, max_cols: usize) -> Vec<String> {
    let limit = max_cols.max(20);
    let mut out = Vec::new();
    for raw in text.split('\n') {
        let line = raw.trim_end_matches('\r');
        if line.is_empty() {
            out.push(String::new());
            continue;
        }
        let mut cur = String::new();
        let mut cols = 0usize;
        for c in line.chars() {
            let w = if c == '\t' {
                4
            } else if c.is_ascii() {
                1
            } else {
                2
            };
            if cols + w > limit && !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
                cols = 0;
            }
            if c == '\t' {
                cur.push_str("    ");
            } else {
                cur.push(c);
            }
            cols += w;
        }
        out.push(cur);
    }
    out
}

impl App {
    /// 現在の文書を Win32 標準印刷ダイアログから印刷する
    pub fn print_current_doc(&mut self) {
        let mut pd = PRINTDLGW {
            lStructSize: std::mem::size_of::<PRINTDLGW>() as u32,
            hwndOwner: self.hwnd,
            Flags: PD_RETURNDC | PD_NOPAGENUMS | PD_NOSELECTION,
            nCopies: 1,
            ..Default::default()
        };
        let ok = unsafe { PrintDlgW(&mut pd) };
        if !ok.as_bool() || pd.hDC.is_invalid() {
            return;
        }
        let hdc = pd.hDC;
        let title = self.doc().title();
        let text = self.doc().rope.to_string();
        let font_family = self.settings.fallback_family.clone();

        unsafe {
            let dpi_y = GetDeviceCaps(Some(hdc), LOGPIXELSY).max(72);
            let dpi_x = GetDeviceCaps(Some(hdc), LOGPIXELSX).max(72);
            let page_w = GetDeviceCaps(Some(hdc), HORZRES).max(100);
            let page_h = GetDeviceCaps(Some(hdc), VERTRES).max(100);
            let margin_x = dpi_x / 2; // 0.5 inch
            let margin_y = dpi_y / 2;
            let body_w = (page_w - margin_x * 2).max(100);
            let body_h = (page_h - margin_y * 2).max(100);

            // 10pt 等幅フォント
            let font_h = -(10 * dpi_y / 72);
            let mut lf = LOGFONTW {
                lfHeight: font_h,
                lfPitchAndFamily: FIXED_PITCH.0 | FF_MODERN.0,
                ..Default::default()
            };
            for (dst, src) in lf
                .lfFaceName
                .iter_mut()
                .zip(font_family.encode_utf16().chain(Some(0)))
            {
                *dst = src;
            }
            let hfont = CreateFontIndirectW(&lf);
            let old_font = SelectObject(hdc, HGDIOBJ(hfont.0));

            let mut tm = TEXTMETRICW::default();
            let _ = GetTextMetricsW(hdc, &mut tm);
            let char_w = tm.tmAveCharWidth.max(1);
            let line_h = ((tm.tmHeight + tm.tmExternalLeading) as f32 * 1.25).round() as i32;
            let line_h = line_h.max(1);
            let max_cols = (body_w / char_w) as usize;
            let lines_per_page = ((body_h - line_h * 2) / line_h).max(1) as usize;
            let lines = wrap_for_print(&text, max_cols);

            let doc_name: Vec<u16> = title.encode_utf16().chain(Some(0)).collect();
            let di = DOCINFOW {
                cbSize: std::mem::size_of::<DOCINFOW>() as i32,
                lpszDocName: PCWSTR(doc_name.as_ptr()),
                ..Default::default()
            };

            let mut started = false;
            if StartDocW(hdc, &di) > 0 {
                started = true;
                let total_pages = lines.len().div_ceil(lines_per_page).max(1);
                for (page_idx, chunk) in lines.chunks(lines_per_page).enumerate() {
                    if StartPage(hdc) <= 0 {
                        break;
                    }
                    // ヘッダ(ファイル名とページ番号)
                    let header = format!("{title}  ({}/{total_pages})", page_idx + 1);
                    let hu: Vec<u16> = header.encode_utf16().collect();
                    let _ = TextOutW(hdc, margin_x, margin_y, &hu);
                    let mut y = margin_y + line_h * 2;
                    for line in chunk {
                        if !line.is_empty() {
                            let u: Vec<u16> = line.encode_utf16().collect();
                            let _ = TextOutW(hdc, margin_x, y, &u);
                        }
                        y += line_h;
                    }
                    let _ = EndPage(hdc);
                }
                let _ = EndDoc(hdc);
            }

            let _ = SelectObject(hdc, old_font);
            let _ = DeleteObject(HGDIOBJ(hfont.0));
            let _ = DeleteDC(hdc);
            if started {
                self.flash("印刷ジョブを送信しました");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_for_print_splits_long_lines_and_expands_tabs() {
        let lines = wrap_for_print("1234567890123456789012345\n\tok", 20);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0], "12345678901234567890");
        assert_eq!(lines[1], "12345");
        assert_eq!(lines[2], "    ok");
    }
}
