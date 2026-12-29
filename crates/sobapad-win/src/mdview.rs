//! Markdown の閲覧ビュー(編集ビューとの切り替え)。pulldown-cmark で解析し、DirectWrite で組んで描く。
//! 見出し・段落・強調・インラインコード・コードブロック(色付き)・リスト・引用・水平線・リンクに対応。
//! 表は「 │ 」で区切った行、画像は代替文のリンクとして出す(第 2 段階で本格対応)。

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};

use pulldown_cmark::Alignment;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::core::{BOOL, Interface, PCWSTR};

use crate::app::App;
use crate::gfx::{Pal, rgb, text_format};
use crate::hover::CursorKind;
use crate::mdparse::{Kind, Sty, lang_of_fence, md_slug, parse_blocks};
use crate::syntax::Syntax;

/// これより大きい文書は閲覧ビューにしない(全ブロックを組むため)
pub const MAX_CHARS: usize = 1_000_000;

// ---------------- 組版と描画 ----------------

pub struct Item {
    pub y: f32,
    pub h: f32,
    /// 本文の左端(欄の左端からの距離)と幅
    pub x: f32,
    pub w: f32,
    pub layout: Option<IDWriteTextLayout>,
    pub marker: Option<(IDWriteTextLayout, f32)>,
    pub quote: u8,
    pub code: bool,
    pub rule: bool,
    /// 見出し 1・2 の下線
    pub underline: bool,
    pub src_line: usize,
    pub links: Vec<(u32, u32, String)>,
    pub table_cols: Vec<f32>,
    pub table_head: bool,
    pub table_cells: Vec<TableCell>,
    pub image_path: Option<PathBuf>,
}

pub struct TableCell {
    pub layout: IDWriteTextLayout,
    pub x: f32,
}

enum ImageState {
    Pending,
    Ready(ID2D1Bitmap),
    Failed,
}

/// 画像ファイルの大きさの上限(バイト)と、画素数の上限
const MAX_IMAGE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_IMAGE_PIXELS: u64 = 16_000_000;
/// 読み込み済み画像(展開後)の画素数の合計の上限。超えたら他の画像を捨てる
const IMAGE_PIXEL_BUDGET: u64 = 64_000_000;

/// 通常のファイルだけを、上限つきで読む(デバイス名・パイプ・巨大ファイルを読まない)
fn read_image_limited(path: &std::path::Path) -> Option<Vec<u8>> {
    use std::io::Read;
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_IMAGE_BYTES {
        return None;
    }
    let mut buf = Vec::with_capacity(meta.len() as usize);
    std::fs::File::open(path)
        .ok()?
        .take(MAX_IMAGE_BYTES)
        .read_to_end(&mut buf)
        .ok()?;
    Some(buf)
}

/// Markdown の画像 URL を、文書のフォルダからの相対パスにする。
/// 絶対パス・UNC(`//host/share`)・ドライブ指定・`file:` などのスキーム・画像以外の拡張子は拒否する
/// (開いただけで外部のサーバーへ接続したり、任意のファイルを読んだりしないため)。
pub fn image_path_of(base: Option<&std::path::Path>, url: &str) -> Option<PathBuf> {
    let rel = url.split(['#', '?']).next().unwrap_or("").trim();
    if rel.is_empty()
        || rel.contains(':')
        || rel.starts_with("//")
        || rel.starts_with('\\')
        || rel.starts_with('/')
    {
        return None;
    }
    let p = std::path::Path::new(rel);
    if p.is_absolute() || p.has_root() {
        return None;
    }
    let ext = p.extension()?.to_string_lossy().to_ascii_lowercase();
    if !matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "tif" | "tiff"
    ) {
        return None;
    }
    Some(base?.join(p))
}

fn local_image_bytes(rt: &ID2D1HwndRenderTarget, bytes: &[u8]) -> Option<ID2D1Bitmap> {
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let stream = factory.CreateStream().ok()?;
        stream.InitializeFromMemory(bytes).ok()?;
        let decoder = factory
            .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnLoad)
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h).ok()?;
        if u64::from(w) * u64::from(h) > MAX_IMAGE_PIXELS {
            return None; // 展開すると巨大になる画像は読まない
        }
        let converter = factory.CreateFormatConverter().ok()?;
        converter
            .Initialize(
                &frame,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
            .ok()?;
        rt.CreateBitmapFromWicBitmap(&converter, None).ok()
    }
}

#[derive(Default)]
pub struct MdCache {
    key: u64,
    pub items: Vec<Item>,
    pub total_h: f32,
    /// 欄の左端(ウィンドウ座標)
    pub col_x: f32,
    pub top: f32,
    pub selection: Option<(usize, usize)>,
    /// `selection` が指す文書と版。変わったら選択を捨てる(古い範囲でコピーして落ちないように)
    sel_for: (u32, u64),
    pub selecting: bool,
    images: HashMap<PathBuf, ImageState>,
    image_rx: Option<Receiver<(PathBuf, Option<Vec<u8>>)>>,
    image_tx: Option<Sender<(PathBuf, Option<Vec<u8>>)>>,
}

fn key_of(parts: &[u64]) -> u64 {
    parts.iter().fold(0xcbf29ce484222325u64, |h, p| {
        (h ^ p).wrapping_mul(0x100000001b3)
    })
}

impl App {
    /// 閲覧ビュー(全画面)が有効か(Markdown の文書で、切り替えがオン)
    pub fn md_active(&self) -> bool {
        // 大きすぎる文書(切り替え後に巨大化した場合も含む)は、全ブロックを組まないよう閲覧ビューにしない
        self.doc().md_view
            && self.doc().lang_name() == "Markdown"
            && self.doc().len_chars() <= MAX_CHARS
    }

    /// 閲覧ビュー(全画面または副ペインのプレビュー)が画面上に表示中か
    pub fn md_visible(&self) -> bool {
        self.md_active() || self.md_split_active()
    }

    /// 編集ビューと閲覧ビューの切り替え
    pub fn toggle_md_view(&mut self) {
        if self.md_active() {
            // 見えている先頭のブロックの行へカーソルを移す
            let line = {
                let c = self.md.borrow();
                let y = self.doc().md_scroll.get();
                c.items
                    .iter()
                    .find(|it| it.y + it.h > y)
                    .map(|it| it.src_line)
            };
            let d = self.doc_mut();
            d.md_view = false;
            if let Some(l) = line {
                let p = d.lc_to_pos(l.min(d.line_count().saturating_sub(1)), 0);
                d.move_to(p, false);
            }
            self.reveal();
        } else {
            if self.doc().lang_name() != "Markdown" {
                self.flash("Markdown の文書で使えます(言語を Markdown にしてください)");
                return;
            }
            if self.doc().len_chars() > MAX_CHARS {
                self.flash("文書が大きいため、閲覧ビューにできません");
                return;
            }
            let (line, _) = self.doc().pos_to_lc(self.doc().caret);
            let d = self.doc_mut();
            d.md_view = true;
            d.md_goto.set(Some(line));
        }
        self.invalidate();
    }

    fn md_main_area(&self) -> (f32, f32, f32, f32) {
        (
            self.ed_left(),
            self.ed_top(),
            self.ed_right(),
            self.work_bottom(),
        )
    }

    fn md_area(&self) -> (f32, f32, f32, f32) {
        if self.md_active() {
            return self.md_main_area();
        }
        if let Some(r) = self.split_md_body_rect() {
            return r;
        }
        self.md_main_area()
    }

    pub(crate) fn md_max_scroll(&self) -> f32 {
        let (_, t, _, b) = self.md_area();
        (self.md.borrow().total_h - (b - t) + 24.0 * self.g.scale).max(0.0)
    }

    /// 現在の閲覧ビュー先頭に見えているブロックのソース行番号(0始まり)
    pub(crate) fn md_top_src_line(&self) -> Option<usize> {
        let c = self.md.borrow();
        let y = self.doc().md_scroll.get();
        c.items
            .iter()
            .find(|it| it.y + it.h > y)
            .or_else(|| c.items.last())
            .map(|it| it.src_line)
    }

    /// 閲覧ビューのスクロール位置を、同期対象の編集ペイン(主または副)へ反映する
    pub(crate) fn md_sync_peer(&mut self) {
        if self.split.mode == crate::split::SplitMode::Off || !self.split.sync_scroll {
            return;
        }
        let Some(line) = self.md_top_src_line() else {
            return;
        };
        let max = self.doc().line_count().saturating_sub(1);
        let clamped = line.min(max);
        if self.md_split_active() && !self.md_active() {
            // 副ペイン(閲覧) → 主ペイン(編集)
            let d = self.doc_mut();
            d.top = clamped;
            d.top_sub = 0;
        } else if self.md_active() && !self.md_split_active() {
            // 主ペイン(閲覧) → 副ペイン(編集)
            self.split.top = clamped;
        }
    }

    pub fn md_scroll_by(&mut self, px: f32) {
        let max = self.md_max_scroll();
        let d = self.doc();
        d.md_scroll.set((d.md_scroll.get() + px).clamp(0.0, max));
        self.md_sync_peer();
        self.invalidate();
    }

    fn md_request_image(&self, path: PathBuf) {
        let mut c = self.md.borrow_mut();
        if c.images.contains_key(&path) {
            return;
        }
        if c.images.len() >= 48
            && let Some(old) = c.images.keys().next().cloned()
        {
            c.images.remove(&old);
        }
        let tx = match &c.image_tx {
            Some(tx) => tx.clone(),
            None => {
                let (tx, rx) = mpsc::channel();
                c.image_tx = Some(tx.clone());
                c.image_rx = Some(rx);
                tx
            }
        };
        c.images.insert(path.clone(), ImageState::Pending);
        std::thread::spawn(move || {
            let bytes = read_image_limited(&path);
            let _ = tx.send((path, bytes));
        });
    }

    fn md_poll_images(&self, rt: &ID2D1HwndRenderTarget) {
        let mut changed = false;
        let mut c = self.md.borrow_mut();
        let Some(rx) = c.image_rx.as_ref() else {
            return;
        };
        let results: Vec<_> = rx.try_iter().collect();
        for (path, bytes) in results {
            let state = bytes
                .as_deref()
                .and_then(|b| local_image_bytes(rt, b))
                .map_or(ImageState::Failed, ImageState::Ready);
            c.images.insert(path.clone(), state);
            changed = true;
            // 展開後の大きさの合計を抑える(新しい画像以外から捨てる)
            let px = |s: &ImageState| match s {
                ImageState::Ready(b) => {
                    let z = unsafe { b.GetPixelSize() };
                    u64::from(z.width) * u64::from(z.height)
                }
                _ => 0,
            };
            let mut total: u64 = c.images.values().map(px).sum();
            if total > IMAGE_PIXEL_BUDGET {
                let olds: Vec<PathBuf> = c
                    .images
                    .iter()
                    .filter(|(k, v)| **k != path && px(v) > 0)
                    .map(|(k, _)| k.clone())
                    .collect();
                for k in olds {
                    if total <= IMAGE_PIXEL_BUDGET {
                        break;
                    }
                    if let Some(v) = c.images.remove(&k) {
                        total -= px(&v);
                    }
                }
            }
        }
        if changed {
            c.key = 0;
        }
        drop(c);
        if changed {
            self.invalidate();
        }
    }

    /// 閲覧ビュー中のキー。スクロールだけを受け付け、編集につながるキーは捨てる
    pub fn md_key(&mut self, vk: u16, ctrl: bool, shift: bool) -> bool {
        use windows::Win32::UI::Input::KeyboardAndMouse::*;
        if !self.md_active() {
            return false;
        }
        let k = VIRTUAL_KEY(vk);
        let (_, t, _, b) = self.md_area();
        let (page, line) = ((b - t) * 0.9, 40.0 * self.g.scale);
        match k {
            VK_UP => self.md_scroll_by(-line),
            VK_DOWN => self.md_scroll_by(line),
            VK_PRIOR => self.md_scroll_by(-page),
            VK_NEXT => self.md_scroll_by(page),
            VK_SPACE => self.md_scroll_by(if shift { -page } else { page }),
            VK_HOME => self.md_scroll_by(-1.0e9),
            VK_END => self.md_scroll_by(1.0e9),
            // 全体の操作は通す
            VK_A if ctrl => {
                self.md.borrow_mut().selection = Some((0, self.doc().len_chars()));
                self.invalidate();
            }
            VK_C if ctrl => self.md_copy(),
            // 全体操作は既存の経路を使う。
            VK_N | VK_O | VK_S | VK_W | VK_TAB if ctrl => return false,
            VK_Y if ctrl && shift => return false,
            VK_F10 => return false,
            _ => {}
        }
        true
    }

    pub fn md_wheel(&mut self, rows: isize) -> bool {
        if !self.md_active() {
            return false;
        }
        self.md_scroll_by(rows as f32 * 24.0 * self.g.scale);
        true
    }

    pub(crate) fn md_in_area(&self, x: f32, y: f32) -> bool {
        let hit = |(l, t, r, b): (f32, f32, f32, f32)| x >= l && x < r && y >= t && y < b;
        (self.md_active() && hit(self.md_main_area())) || self.split_md_body_rect().is_some_and(hit)
    }

    /// クリック: リンクなら開く。閲覧ビュー中のエディタ領域のクリックは、すべて処理済みにする
    pub fn md_click(&mut self, x: f32, y: f32) -> bool {
        if !self.md_visible() || !self.md_in_area(x, y) {
            return false;
        }
        if let Some(url) = self.md_link_at(x, y) {
            self.md_open_link(&url);
        } else if let Some(pos) = self.md_pos_at(x, y) {
            let mut c = self.md.borrow_mut();
            c.selection = Some((pos, pos));
            c.selecting = true;
        }
        true
    }

    pub fn md_is_selecting(&self) -> bool {
        self.md.borrow().selecting
    }

    pub fn md_drag_to(&mut self, x: f32, y: f32) {
        let Some(pos) = self.md_pos_at(x, y) else {
            return;
        };
        let mut c = self.md.borrow_mut();
        if let Some((start, _)) = c.selection {
            c.selection = Some((start, pos));
        }
        self.invalidate();
    }

    pub fn md_finish_drag(&mut self) {
        self.md.borrow_mut().selecting = false;
    }

    pub(crate) fn md_copy(&self) {
        let Some((a, b)) = self.md.borrow().selection else {
            return;
        };
        // 文書が縮んでいても落ちないよう、範囲を文字数に収める
        let n = self.doc().len_chars();
        let (a, b) = (a.min(n), b.min(n));
        if a != b {
            self.set_clipboard(&self.doc().rope.slice(a.min(b)..a.max(b)).to_string());
        }
    }

    pub fn md_cursor(&self, x: f32, y: f32) -> Option<CursorKind> {
        if !self.md_visible() || !self.md_in_area(x, y) {
            return None;
        }
        Some(if self.md_link_at(x, y).is_some() {
            CursorKind::Hand
        } else {
            CursorKind::Arrow
        })
    }

    pub(crate) fn md_link_at(&self, x: f32, y: f32) -> Option<String> {
        let c = self.md.borrow();
        let doc_y = y - c.top + self.doc().md_scroll.get();
        let it = c
            .items
            .iter()
            .find(|it| doc_y >= it.y && doc_y < it.y + it.h && !it.links.is_empty())?;
        let l = it.layout.as_ref()?;
        let (lx, ly) = (x - c.col_x - it.x, doc_y - it.y);
        let (mut trailing, mut inside) = (BOOL(0), BOOL(0));
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        unsafe {
            l.HitTestPoint(lx, ly, &mut trailing, &mut inside, &mut m)
                .ok()?;
        }
        if !inside.as_bool() {
            return None;
        }
        it.links
            .iter()
            .find(|(s, e, _)| m.textPosition >= *s && m.textPosition < *e)
            .map(|(_, _, u)| u.clone())
    }

    fn md_pos_at(&self, x: f32, y: f32) -> Option<usize> {
        let c = self.md.borrow();
        let doc_y = y - c.top + self.doc().md_scroll.get();
        let it = c
            .items
            .iter()
            .find(|it| doc_y >= it.y && doc_y < it.y + it.h)?;
        let layout = it.layout.as_ref()?;
        let (mut trailing, mut inside) = (BOOL(0), BOOL(0));
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        unsafe {
            layout
                .HitTestPoint(
                    x - c.col_x - it.x,
                    doc_y - it.y,
                    &mut trailing,
                    &mut inside,
                    &mut m,
                )
                .ok()?;
        }
        let line = it.src_line.min(self.doc().line_count().saturating_sub(1));
        let start = self.doc().rope.line_to_char(line);
        let line_text = self.doc().rope.line(line).to_string();
        let col = utf16_to_char_col(&line_text, m.textPosition);
        Some(start + col)
    }

    /// リンクを開く。http(s)・mailto はブラウザ等へ、相対パスは文書からの位置で解決する(画像・PDF は既定のアプリ、そのほかはこのエディタ)
    pub(crate) fn md_open_link(&mut self, url: &str) {
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        let shell = |target: &str| {
            let t: Vec<u16> = target.encode_utf16().chain(Some(0)).collect();
            unsafe {
                ShellExecuteW(
                    None,
                    windows::core::w!("open"),
                    PCWSTR(t.as_ptr()),
                    None,
                    None,
                    SW_SHOWNORMAL,
                );
            }
        };
        let lower = url.to_ascii_lowercase();
        if lower.starts_with("http://")
            || lower.starts_with("https://")
            || lower.starts_with("mailto:")
        {
            shell(url);
            return;
        }
        if url.starts_with('#') {
            let wanted = url.trim_start_matches('#');
            let line = parse_blocks(&self.doc().rope.to_string())
                .into_iter()
                .find(|b| matches!(b.kind, Kind::Head(_)) && md_slug(&b.text) == wanted)
                .map(|b| b.src_line);
            if let Some(line) = line {
                self.doc().md_goto.set(Some(line));
                self.invalidate();
            }
            return;
        }
        let rel = url.split(['#', '?']).next().unwrap_or("");
        // UNC・デバイスパスは開かない(確認しただけで外部へ接続してしまうため)
        if rel.starts_with("//") || rel.starts_with("\\\\") {
            self.flash(&format!("開けません: {url}"));
            return;
        }
        let base = self
            .doc()
            .path
            .as_ref()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()));
        let path = match base {
            Some(b) => b.join(rel),
            None => std::path::PathBuf::from(rel),
        };
        if !path.is_file() {
            self.flash(&format!("開けません: {url}"));
            return;
        }
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if matches!(
            ext.as_str(),
            "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "pdf"
        ) {
            shell(&path.to_string_lossy());
        } else {
            self.open_path(&path);
        }
    }

    /// 組み直しが必要なら作り直す
    fn md_ensure(&self, rt: &ID2D1HwndRenderTarget, p: &Pal, area_w: f32) {
        let d = self.doc();
        {
            let mut c = self.md.borrow_mut();
            if c.sel_for != (d.id, d.rev) {
                c.selection = None;
                c.sel_for = (d.id, d.rev);
            }
        }
        let key = key_of(&[
            d.id as u64,
            d.rev,
            area_w.to_bits() as u64,
            self.g.scale.to_bits() as u64,
            self.g.cfg.size.to_bits() as u64,
            rt.as_raw() as usize as u64,
            p.ed_fg as u64 | (p.accent as u64) << 24,
            p.syn
                .iter()
                .fold(0u64, |a, c| a.wrapping_mul(31).wrapping_add(*c as u64)),
            p.border as u64 | (p.muted as u64) << 24,
        ]);
        if self.md.borrow().key == key {
            return;
        }
        let items = self.md_build(rt, p, area_w);
        let mut c = self.md.borrow_mut();
        c.total_h = items.last().map_or(0.0, |i| i.y + i.h) + 24.0 * self.g.scale;
        c.items = items;
        c.key = key;
    }

    fn md_build(&self, rt: &ID2D1HwndRenderTarget, p: &Pal, area_w: f32) -> Vec<Item> {
        let sc = self.g.scale;
        let Some(dw) = self.g.dw.as_ref() else {
            return Vec::new();
        };
        let br = |c: u32| unsafe { rt.CreateSolidColorBrush(&rgb(c, 1.0), None).unwrap() };
        let syn: Vec<ID2D1SolidColorBrush> = p.syn.iter().map(|c| br(*c)).collect();
        let (link_b, muted_b, code_b) = (br(p.accent), br(p.muted), br(p.syn[1]));
        let base = self.g.cfg.size * sc * 1.1;
        let body = text_format(dw, &self.g.ui_family, "", base);
        let mono = text_format(dw, &self.g.mono_family, &self.g.cfg.fallback, base * 0.92);
        let col_w = (area_w - 48.0 * sc).clamp(100.0 * sc, 860.0 * sc);
        let blocks = parse_blocks(&self.doc().rope.to_string());
        let measure_cell = |text: &str| {
            let u: Vec<u16> = text.encode_utf16().collect();
            let Ok(layout) = (unsafe { dw.CreateTextLayout(&u, &body, 10_000.0, 10_000.0) }) else {
                return 24.0 * sc;
            };
            let mut metrics = DWRITE_TEXT_METRICS::default();
            unsafe {
                let _ = layout.GetMetrics(&mut metrics);
            }
            metrics.widthIncludingTrailingWhitespace + 24.0 * sc
        };
        let mut items: Vec<Item> = Vec::with_capacity(blocks.len());
        let mut y = 18.0 * sc;
        let mut prev_listy = false;
        // 表の列幅は行ごとに決めず、連続する表全体で共有する。これにより
        // 見出し行と本文行の列境界が揃い、内容が短い行でも表が崩れない。
        let mut table_widths: Vec<Option<Vec<f32>>> = vec![None; blocks.len()];
        let mut bi = 0usize;
        while bi < blocks.len() {
            if !matches!(blocks[bi].kind, Kind::TableRow { .. }) {
                bi += 1;
                continue;
            }
            let start = bi;
            let mut max_cols = 0usize;
            while bi < blocks.len() && matches!(blocks[bi].kind, Kind::TableRow { .. }) {
                max_cols = max_cols.max(blocks[bi].text.split('\u{001f}').count());
                bi += 1;
            }
            let mut widths = vec![24.0 * sc; max_cols];
            for block in &blocks[start..bi] {
                for (col, cell) in block.text.split('\u{001f}').enumerate() {
                    if let Some(width) = widths.get_mut(col) {
                        *width = (*width).max(measure_cell(cell));
                    }
                }
            }
            let indent = blocks[start].list_depth as f32 * 26.0 * sc
                + blocks[start].quote as f32 * 18.0 * sc;
            let avail = (col_w - indent).max(60.0 * sc);
            let total: f32 = widths.iter().sum();
            if total > avail && total > 0.0 {
                let scale = (avail / total).clamp(0.45, 1.0);
                for width in &mut widths {
                    *width *= scale;
                }
            }
            for row in table_widths.iter_mut().take(bi).skip(start) {
                *row = Some(widths.clone());
            }
        }
        for (block_index, b) in blocks.into_iter().enumerate() {
            let indent = b.list_depth as f32 * 26.0 * sc + b.quote as f32 * 18.0 * sc;
            let avail = (col_w - indent).max(60.0 * sc);
            if b.kind == Kind::Rule {
                items.push(Item {
                    y: y + 8.0 * sc,
                    h: 2.0 * sc,
                    x: indent,
                    w: avail,
                    layout: None,
                    marker: None,
                    quote: b.quote,
                    code: false,
                    rule: true,
                    underline: false,
                    src_line: b.src_line,
                    links: Vec::new(),
                    table_cols: Vec::new(),
                    table_head: false,
                    table_cells: Vec::new(),
                    image_path: None,
                });
                y += 18.0 * sc;
                continue;
            }
            let is_code = matches!(b.kind, Kind::Code(_));
            let is_table = matches!(b.kind, Kind::TableRow { .. });
            let table_head = matches!(b.kind, Kind::TableRow { head: true });
            let pad = if is_code { 10.0 * sc } else { 0.0 };
            let (fmt, size_k) = match b.kind {
                Kind::Head(n) => (
                    &body,
                    [2.0, 1.6, 1.3, 1.15, 1.05, 1.0][(n as usize - 1).min(5)],
                ),
                Kind::Code(_) => (&mono, 1.0),
                _ => (&body, 1.0),
            };
            let (shown_text, table_map) = if is_table {
                let widths = table_widths[block_index].as_ref();
                let mut shown = String::new();
                let mut map = vec![0u32; b.text.encode_utf16().count() + 1];
                let mut source_at = 0usize;
                let mut display_at = 0usize;
                let cells: Vec<&str> = b.text.split('\u{001f}').collect();
                for (col, cell) in cells.iter().enumerate() {
                    let target = widths
                        .and_then(|ws| ws.get(col).copied())
                        .map(|w| ((w - 20.0 * sc) / (base * 0.52)).floor().max(1.0) as usize)
                        .unwrap_or_else(|| cell.chars().count());
                    let pad = target.saturating_sub(cell.chars().count()) + 2;
                    for ch in cell.chars() {
                        map[source_at] = display_at as u32;
                        shown.push(ch);
                        let n = ch.len_utf16();
                        source_at += n;
                        display_at += n;
                    }
                    map[source_at] = display_at as u32;
                    if col + 1 < cells.len() {
                        shown.push_str(&" ".repeat(pad));
                        display_at += pad;
                        source_at += 1; // 元のセル区切り(UTF-16 1 単位)
                        map[source_at] = display_at as u32;
                    }
                }
                map[source_at] = display_at as u32;
                (shown, map)
            } else {
                (b.text.clone(), Vec::new())
            };
            let u: Vec<u16> = shown_text.encode_utf16().collect();
            let Ok(l) = (unsafe {
                dw.CreateTextLayout(&u, fmt, (avail - pad * 2.0).max(40.0 * sc), 1.0e7)
            }) else {
                continue;
            };
            let full = DWRITE_TEXT_RANGE {
                startPosition: 0,
                length: u.len() as u32,
            };
            unsafe {
                if let Kind::Head(_) = b.kind {
                    let _ = l.SetFontSize(base * size_k, full);
                    let _ = l.SetFontWeight(DWRITE_FONT_WEIGHT_BOLD, full);
                }
                for (s, e, sty) in &b.spans {
                    let (s, e) = if is_table {
                        (
                            *table_map.get(*s as usize).unwrap_or(&0),
                            *table_map.get(*e as usize).unwrap_or(&0),
                        )
                    } else {
                        (*s, *e)
                    };
                    let r = DWRITE_TEXT_RANGE {
                        startPosition: s,
                        length: e.saturating_sub(s),
                    };
                    match sty {
                        Sty::Bold => {
                            let _ = l.SetFontWeight(DWRITE_FONT_WEIGHT_BOLD, r);
                        }
                        Sty::Italic => {
                            let _ = l.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, r);
                        }
                        Sty::Strike => {
                            let _ = l.SetStrikethrough(true, r);
                        }
                        Sty::Code => {
                            let name: Vec<u16> =
                                self.g.mono_family.encode_utf16().chain(Some(0)).collect();
                            let _ = l.SetFontFamilyName(PCWSTR(name.as_ptr()), r);
                            let _ = l.SetDrawingEffect(&code_b, r);
                        }
                        Sty::Link => {
                            let _ = l.SetUnderline(true, r);
                            let _ = l.SetDrawingEffect(&link_b, r);
                        }
                        Sty::Muted => {
                            let _ = l.SetDrawingEffect(&muted_b, r);
                        }
                    }
                }
                // コードブロックは言語に合わせて色を付ける
                if let Kind::Code(Some(name)) = &b.kind
                    && let Some(mut sy) = lang_of_fence(name).and_then(Syntax::new)
                {
                    let rope = ropey::Rope::from_str(&b.text);
                    let mut off16 = Vec::with_capacity(rope.len_chars() + 1);
                    let mut acc = 0u32;
                    for ch in b.text.chars() {
                        off16.push(acc);
                        acc += ch.len_utf16() as u32;
                    }
                    off16.push(acc);
                    for (s, e, g) in sy.highlights(&rope, 0, rope.len_chars()) {
                        let (a, z) = (off16[s.min(off16.len() - 1)], off16[e.min(off16.len() - 1)]);
                        if z > a && g.index() < syn.len() {
                            let _ = l.SetDrawingEffect(
                                &syn[g.index()],
                                DWRITE_TEXT_RANGE {
                                    startPosition: a,
                                    length: z - a,
                                },
                            );
                        }
                    }
                }
            }
            let mut m = DWRITE_TEXT_METRICS::default();
            unsafe {
                let _ = l.GetMetrics(&mut m);
            }
            let (top_gap, bottom_gap) = match b.kind {
                Kind::Head(_) => (if items.is_empty() { 0.0 } else { 16.0 * sc }, 8.0 * sc),
                Kind::Code(_) => (2.0 * sc, 12.0 * sc),
                _ if is_table => (0.0, 0.0),
                _ if b.marker.is_some() || b.list_depth > 0 => (0.0, 5.0 * sc),
                _ => (0.0, 11.0 * sc),
            };
            let listy = b.marker.is_some() || b.list_depth > 0;
            if prev_listy && !listy {
                y += 6.0 * sc;
            }
            prev_listy = listy;
            y += top_gap;
            let marker = b.marker.as_ref().and_then(|t| {
                let u: Vec<u16> = t.encode_utf16().collect();
                let ml = unsafe { dw.CreateTextLayout(&u, &body, 100.0 * sc, 100.0 * sc) }.ok()?;
                unsafe {
                    let _ = ml.SetDrawingEffect(
                        &muted_b,
                        DWRITE_TEXT_RANGE {
                            startPosition: 0,
                            length: u.len() as u32,
                        },
                    );
                }
                let mut mm = DWRITE_TEXT_METRICS::default();
                unsafe {
                    let _ = ml.GetMetrics(&mut mm);
                }
                Some((ml, mm.widthIncludingTrailingWhitespace + 6.0 * sc))
            });
            let mut h = m.height + pad * 2.0;
            let image_path = if b.text.starts_with("🖼 ") {
                b.links.first().and_then(|(_, _, url)| {
                    image_path_of(self.doc().path.as_ref().and_then(|p| p.parent()), url)
                })
            } else {
                None
            };
            let table_cols = if is_table {
                let mut cols = Vec::new();
                let mut x = 0.0;
                let widths = table_widths[block_index].as_ref();
                for (col, cell) in b.text.split('\u{001f}').enumerate() {
                    cols.push(x);
                    let cw = widths
                        .and_then(|ws| ws.get(col).copied())
                        .unwrap_or_else(|| cell.chars().count() as f32 * base * 0.52 + 20.0 * sc);
                    x += cw;
                }
                cols.push(x.min(avail));
                cols
            } else {
                Vec::new()
            };
            let mut table_cells = Vec::new();
            if is_table {
                let mut source_start = 0u32;
                for (col, cell) in b.text.split('\u{001f}').enumerate() {
                    let source_end = source_start + cell.encode_utf16().count() as u32;
                    let left = table_cols.get(col).copied().unwrap_or(0.0);
                    let right = table_cols.get(col + 1).copied().unwrap_or(left + 24.0 * sc);
                    let cell_w = (right - left).max(24.0 * sc);
                    let cell_u: Vec<u16> = cell.encode_utf16().collect();
                    let Ok(cell_layout) = (unsafe {
                        dw.CreateTextLayout(
                            &cell_u,
                            fmt,
                            (cell_w - 16.0 * sc).max(12.0 * sc),
                            1.0e7,
                        )
                    }) else {
                        source_start = source_end + 1;
                        continue;
                    };
                    unsafe {
                        let full_cell = DWRITE_TEXT_RANGE {
                            startPosition: 0,
                            length: cell_u.len() as u32,
                        };
                        if table_head {
                            let _ = cell_layout.SetFontWeight(DWRITE_FONT_WEIGHT_BOLD, full_cell);
                        }
                        let text_alignment =
                            match b.table_align.get(col).copied().unwrap_or(Alignment::None) {
                                Alignment::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                                Alignment::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
                                Alignment::Left | Alignment::None => DWRITE_TEXT_ALIGNMENT_LEADING,
                            };
                        let _ = cell_layout.SetTextAlignment(text_alignment);
                        for (s, e, sty) in &b.spans {
                            let start = (*s).max(source_start);
                            let end = (*e).min(source_end);
                            if end <= start {
                                continue;
                            }
                            let range = DWRITE_TEXT_RANGE {
                                startPosition: start - source_start,
                                length: end - start,
                            };
                            match sty {
                                Sty::Bold => {
                                    let _ =
                                        cell_layout.SetFontWeight(DWRITE_FONT_WEIGHT_BOLD, range);
                                }
                                Sty::Italic => {
                                    let _ =
                                        cell_layout.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, range);
                                }
                                Sty::Strike => {
                                    let _ = cell_layout.SetStrikethrough(true, range);
                                }
                                Sty::Code => {
                                    let name: Vec<u16> =
                                        self.g.mono_family.encode_utf16().chain(Some(0)).collect();
                                    let _ =
                                        cell_layout.SetFontFamilyName(PCWSTR(name.as_ptr()), range);
                                    let _ = cell_layout.SetDrawingEffect(&code_b, range);
                                }
                                Sty::Link => {
                                    let _ = cell_layout.SetUnderline(true, range);
                                    let _ = cell_layout.SetDrawingEffect(&link_b, range);
                                }
                                Sty::Muted => {
                                    let _ = cell_layout.SetDrawingEffect(&muted_b, range);
                                }
                            }
                        }
                    }
                    table_cells.push(TableCell {
                        layout: cell_layout,
                        x: left,
                    });
                    source_start = source_end + 1;
                }
                for cell in &table_cells {
                    let mut cell_metrics = DWRITE_TEXT_METRICS::default();
                    unsafe {
                        let _ = cell.layout.GetMetrics(&mut cell_metrics);
                    }
                    h = h.max(cell_metrics.height + 4.0 * sc);
                }
            }
            let heading_line = matches!(b.kind, Kind::Head(1 | 2));
            items.push(Item {
                y,
                h,
                x: indent + pad,
                w: avail,
                layout: Some(l),
                marker,
                quote: b.quote,
                code: is_code,
                rule: false,
                underline: heading_line,
                src_line: b.src_line,
                links: b.links,
                table_cols,
                table_head,
                table_cells,
                image_path,
            });
            y += h + bottom_gap;
        }
        items
    }

    pub fn draw_md(&self, rt: &ID2D1HwndRenderTarget, p: &Pal) {
        self.draw_md_in(rt, p, self.md_main_area());
    }

    pub fn draw_md_in(&self, rt: &ID2D1HwndRenderTarget, p: &Pal, area: (f32, f32, f32, f32)) {
        let (l, t, r, b) = area;
        let sc = self.g.scale;
        let br = |c: u32, a: f32| unsafe { rt.CreateSolidColorBrush(&rgb(c, a), None).unwrap() };
        unsafe {
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: l,
                    top: t,
                    right: r,
                    bottom: b,
                },
                &br(p.ed_bg, 1.0),
            );
        }
        self.md_poll_images(rt);
        self.md_ensure(rt, p, r - l);
        let d = self.doc();
        let c = self.md.borrow();
        let col_w = ((r - l) - 48.0 * sc).clamp(100.0 * sc, 860.0 * sc);
        let col_x = l + ((r - l) - col_w) / 2.0;
        drop(c);
        {
            let mut c = self.md.borrow_mut();
            c.col_x = col_x;
            c.top = t;
        }
        let c = self.md.borrow();
        // 編集ビューのカーソル行から開いた場合の位置合わせ
        if let Some(line) = d.md_goto.take() {
            let y = c
                .items
                .iter()
                .find(|it| it.src_line >= line)
                .or(c.items.last())
                .map_or(0.0, |it| it.y);
            d.md_scroll
                .set((y - 12.0 * sc).clamp(0.0, ((c.total_h - (b - t)).max(0.0)) + 24.0 * sc));
        }
        let scroll = d
            .md_scroll
            .get()
            .min((c.total_h - (b - t) + 24.0 * sc).max(0.0));
        d.md_scroll.set(scroll);
        let visible_images: Vec<PathBuf> = c
            .items
            .iter()
            .filter(|it| {
                let y = t + it.y - scroll;
                y + it.h >= t - 4.0 && y <= b
            })
            .filter_map(|it| it.image_path.clone())
            .collect();
        drop(c);
        for path in visible_images {
            self.md_request_image(path);
        }
        let c = self.md.borrow();
        let (b_fg, b_bar, b_code, b_rule) = (
            br(p.ed_fg, 1.0),
            br(p.accent, 0.55),
            br(p.border, 0.45),
            br(p.border, 1.0),
        );
        let b_sel = br(p.sel, 0.45);
        unsafe {
            rt.PushAxisAlignedClip(
                &D2D_RECT_F {
                    left: l,
                    top: t,
                    right: r,
                    bottom: b,
                },
                D2D1_ANTIALIAS_MODE_ALIASED,
            );
            for it in &c.items {
                let y = t + it.y - scroll;
                if y + it.h < t - 4.0 || y > b {
                    continue;
                }
                let x = col_x + it.x;
                if let Some((sa, sb)) = c.selection {
                    let lo = sa.min(sb);
                    let hi = sa.max(sb);
                    let row_start = d
                        .rope
                        .line_to_char(it.src_line.min(d.line_count().saturating_sub(1)));
                    let row_end =
                        row_start + d.line_len(it.src_line.min(d.line_count().saturating_sub(1)));
                    if hi > row_start && lo < row_end {
                        rt.FillRectangle(
                            &D2D_RECT_F {
                                left: x,
                                top: y,
                                right: x + it.w,
                                bottom: y + it.h,
                            },
                            &b_sel,
                        );
                    }
                }
                if it.quote > 0 {
                    for q in 0..it.quote {
                        let bx = col_x + q as f32 * 18.0 * sc + 2.0 * sc;
                        rt.FillRectangle(
                            &D2D_RECT_F {
                                left: bx,
                                top: y - 4.0 * sc,
                                right: bx + 3.0 * sc,
                                bottom: y + it.h + 4.0 * sc,
                            },
                            &b_bar,
                        );
                    }
                }
                if it.rule {
                    rt.FillRectangle(
                        &D2D_RECT_F {
                            left: x,
                            top: y,
                            right: x + it.w,
                            bottom: y + it.h,
                        },
                        &b_rule,
                    );
                    continue;
                }
                if it.code {
                    let rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: x - 10.0 * sc,
                            top: y,
                            right: x - 10.0 * sc + it.w,
                            bottom: y + it.h,
                        },
                        radiusX: 6.0 * sc,
                        radiusY: 6.0 * sc,
                    };
                    rt.FillRoundedRectangle(&rr, &b_code);
                }
                if !it.table_cols.is_empty() {
                    let right = x + it.w;
                    let y2 = y + it.h;
                    // 背景は罫線より先に塗る。後から塗ると縦罫線を覆ってしまう。
                    if it.table_head {
                        rt.FillRectangle(
                            &D2D_RECT_F {
                                left: x,
                                top: y,
                                right,
                                bottom: y2,
                            },
                            &br(p.accent, 0.08),
                        );
                    }
                }
                if let Some((ml, w)) = &it.marker {
                    rt.DrawTextLayout(
                        windows_numerics::Vector2 { X: x - w, Y: y },
                        ml,
                        &b_fg,
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                    );
                }
                if let Some(path) = &it.image_path {
                    if let Some(ImageState::Ready(bitmap)) = c.images.get(path) {
                        let sz = bitmap.GetSize();
                        let scale = (it.w / sz.width).min(1.0);
                        let iw = sz.width * scale;
                        let ih = sz.height * scale;
                        rt.DrawBitmap(
                            bitmap,
                            Some(&D2D_RECT_F {
                                left: x,
                                top: y,
                                right: x + iw,
                                bottom: y + ih,
                            }),
                            1.0,
                            D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                            None,
                        );
                    } else if let Some(lay) = &it.layout {
                        rt.DrawTextLayout(
                            windows_numerics::Vector2 {
                                X: x,
                                Y: y + if it.code { 10.0 * sc } else { 0.0 },
                            },
                            lay,
                            &b_fg,
                            D2D1_DRAW_TEXT_OPTIONS_NONE,
                        );
                    }
                } else if !it.table_cells.is_empty() {
                    for cell in &it.table_cells {
                        rt.DrawTextLayout(
                            windows_numerics::Vector2 {
                                X: x + cell.x + 8.0 * sc,
                                Y: y + 2.0 * sc,
                            },
                            &cell.layout,
                            &b_fg,
                            D2D1_DRAW_TEXT_OPTIONS_NONE,
                        );
                    }
                } else if let Some(lay) = &it.layout {
                    rt.DrawTextLayout(
                        windows_numerics::Vector2 {
                            X: x,
                            Y: y + if it.code { 10.0 * sc } else { 0.0 },
                        },
                        lay,
                        &b_fg,
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                    );
                }
                if it.underline {
                    rt.FillRectangle(
                        &D2D_RECT_F {
                            left: x,
                            top: y + it.h + 3.0 * sc,
                            right: x + it.w,
                            bottom: y + it.h + 4.0 * sc,
                        },
                        &b_rule,
                    );
                }
                // 本文が罫線を上書きしないよう、表の罫線はセル本文の後に描く。
                if !it.table_cols.is_empty() {
                    let right = x + it.w;
                    let y2 = y + it.h;
                    let rule_w = 2.0 * sc;
                    for (n, col) in it.table_cols.iter().enumerate() {
                        let xx = if n + 1 == it.table_cols.len() {
                            right
                        } else {
                            x + *col
                        };
                        rt.FillRectangle(
                            &D2D_RECT_F {
                                left: xx,
                                top: y,
                                right: (xx + rule_w).min(right),
                                bottom: y2,
                            },
                            &b_rule,
                        );
                    }
                    if it.table_head {
                        rt.FillRectangle(
                            &D2D_RECT_F {
                                left: x,
                                top: y,
                                right,
                                bottom: (y + rule_w).min(y2),
                            },
                            &b_rule,
                        );
                    }
                    rt.FillRectangle(
                        &D2D_RECT_F {
                            left: x,
                            top: (y2 - rule_w).max(y),
                            right,
                            bottom: y2,
                        },
                        &b_rule,
                    );
                }
            }
            rt.PopAxisAlignedClip();
        }
    }
}

fn utf16_to_char_col(text: &str, units: u32) -> usize {
    let mut used = 0u32;
    for (i, ch) in text.chars().enumerate() {
        let next = used + ch.len_utf16() as u32;
        if units < next {
            return i;
        }
        used = next;
    }
    text.chars().count()
}

pub type MdState = RefCell<MdCache>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_hit_positions_keep_surrogate_pairs_as_one_character() {
        assert_eq!(utf16_to_char_col("a😀b", 0), 0);
        assert_eq!(utf16_to_char_col("a😀b", 1), 1);
        assert_eq!(utf16_to_char_col("a😀b", 2), 1);
        assert_eq!(utf16_to_char_col("a😀b", 3), 2);
        assert_eq!(utf16_to_char_col("a😀b", 4), 3);
    }

    #[test]
    fn image_paths_are_relative_to_the_document_and_never_unc_or_absolute() {
        let base = std::path::Path::new(r"C:\docs\notes");
        let ok = |u: &str| image_path_of(Some(base), u);
        assert_eq!(ok("img/a.png").unwrap(), base.join("img/a.png"));
        assert!(ok("../a.JPG?x=1#y").is_some());
        // 外部へ接続・任意のファイルを読む形は拒否
        assert!(ok("//evil/share/a.png").is_none());
        assert!(ok(r"\\evil\share\a.png").is_none());
        assert!(ok("/abs/a.png").is_none());
        assert!(ok("C:/Windows/a.png").is_none());
        assert!(ok("file:///C:/a.png").is_none());
        assert!(ok("http://x/a.png").is_none());
        assert!(ok("img/a.svg").is_none() && ok("img/a.exe").is_none() && ok("img/CON").is_none());
        assert!(image_path_of(None, "a.png").is_none());
    }
}
