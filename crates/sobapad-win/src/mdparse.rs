//! Markdown のブロック解析(UI・Direct2D 非依存の純粋ロジック)。
//! `pulldown-cmark` のイベント列から、閲覧ビュー用のブロック構造 (`Blk`) を構築する。

use pulldown_cmark::{Alignment, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

use crate::syntax::Lang;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sty {
    Bold,
    Italic,
    Strike,
    Code,
    Link,
    Muted,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Kind {
    Para,
    Head(u8),
    /// コードブロック(言語名)
    Code(Option<String>),
    TableRow {
        head: bool,
    },
    Rule,
}

#[derive(Clone, Debug)]
pub struct Blk {
    pub kind: Kind,
    pub text: String,
    /// UTF-16 単位の (開始, 終了, 種類)
    pub spans: Vec<(u32, u32, Sty)>,
    pub links: Vec<(u32, u32, String)>,
    pub src_line: usize,
    pub quote: u8,
    pub list_depth: u8,
    pub marker: Option<String>,
    pub table_align: Vec<Alignment>,
    /// `text` の UTF-16 長(追加のたびに数え直さず、足していく)
    u16len: u32,
}

impl Blk {
    fn new(kind: Kind, src_line: usize, quote: u8, list_depth: u8) -> Blk {
        Blk {
            kind,
            text: String::new(),
            spans: Vec::new(),
            links: Vec::new(),
            src_line,
            quote,
            list_depth,
            marker: None,
            table_align: Vec::new(),
            u16len: 0,
        }
    }
    fn len16(&self) -> u32 {
        self.u16len
    }
}

enum Open {
    Style(Sty),
    Link(String),
}

struct Builder<'a> {
    out: Vec<Blk>,
    cur: Option<Blk>,
    inl: Vec<(Open, u32)>,
    quote: u8,
    lists: Vec<Option<u64>>,
    marker: Option<String>,
    nl: &'a [usize],
}

impl Builder<'_> {
    fn line_of(&self, byte: usize) -> usize {
        self.nl.partition_point(|&p| p < byte)
    }

    fn flush(&mut self) {
        if let Some(mut b) = self.cur.take() {
            // 末尾の改行は表示しない
            while b.text.ends_with('\n') && !matches!(b.kind, Kind::Code(_)) {
                b.text.pop();
            }
            if matches!(b.kind, Kind::Code(_)) && b.text.ends_with('\n') {
                b.text.pop();
            }
            if b.marker.is_some() || !b.text.is_empty() || matches!(b.kind, Kind::Code(_)) {
                self.out.push(b);
            }
        }
        self.inl.clear();
    }

    fn begin(&mut self, kind: Kind, byte: usize) {
        self.flush();
        let line = self.line_of(byte);
        let mut b = Blk::new(kind, line, self.quote, self.lists.len() as u8);
        b.marker = self.marker.take();
        self.cur = Some(b);
    }

    fn ensure(&mut self, byte: usize) -> &mut Blk {
        if self.cur.is_none() {
            self.begin(Kind::Para, byte);
        }
        self.cur.as_mut().unwrap()
    }

    fn push(&mut self, s: &str, byte: usize, sty: Option<Sty>) {
        let b = self.ensure(byte);
        let start = b.len16();
        b.text.push_str(s);
        b.u16len += s.encode_utf16().count() as u32;
        let end = b.len16();
        if let Some(t) = sty {
            b.spans.push((start, end, t));
        }
    }

    fn open(&mut self, o: Open, byte: usize) {
        let at = self.ensure(byte).len16();
        self.inl.push((o, at));
    }

    fn close(&mut self) {
        let Some((o, start)) = self.inl.pop() else {
            return;
        };
        let Some(b) = self.cur.as_mut() else {
            return;
        };
        let end = b.len16();
        if end <= start {
            return;
        }
        match o {
            Open::Style(s) => b.spans.push((start, end, s)),
            Open::Link(url) => {
                b.spans.push((start, end, Sty::Link));
                b.links.push((start, end, url));
            }
        }
    }
}

/// Markdown を表示用のブロックの並びにする
pub fn parse_blocks(src: &str) -> Vec<Blk> {
    let nl: Vec<usize> = src
        .bytes()
        .enumerate()
        .filter(|(_, c)| *c == b'\n')
        .map(|(i, _)| i)
        .collect();
    let mut b = Builder {
        out: Vec::new(),
        cur: None,
        inl: Vec::new(),
        quote: 0,
        lists: Vec::new(),
        marker: None,
        nl: &nl,
    };
    let opts = Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS;
    let mut in_head = false;
    let mut table_align = Vec::new();
    for (ev, range) in Parser::new_ext(src, opts).into_offset_iter() {
        let at = range.start;
        match ev {
            Event::Start(Tag::Heading { level, .. }) => b.begin(Kind::Head(level as u8), at),
            Event::Start(Tag::Paragraph) => b.begin(Kind::Para, at),
            Event::Start(Tag::CodeBlock(k)) => {
                let lang = match k {
                    CodeBlockKind::Fenced(s) => s
                        .split_whitespace()
                        .next()
                        .map(str::to_string)
                        .filter(|s| !s.is_empty()),
                    CodeBlockKind::Indented => None,
                };
                b.begin(Kind::Code(lang), at);
            }
            Event::End(TagEnd::Heading(_) | TagEnd::Paragraph | TagEnd::CodeBlock) => b.flush(),
            Event::Start(Tag::BlockQuote(_)) => {
                b.flush();
                b.quote += 1;
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                b.flush();
                b.quote = b.quote.saturating_sub(1);
            }
            Event::Start(Tag::List(n)) => {
                b.flush();
                b.lists.push(n);
            }
            Event::End(TagEnd::List(_)) => {
                b.flush();
                b.lists.pop();
            }
            Event::Start(Tag::Item) => {
                b.flush();
                let depth = b.lists.len();
                b.marker = Some(match b.lists.last_mut() {
                    Some(Some(n)) => {
                        let m = format!("{n}.");
                        *n += 1;
                        m
                    }
                    _ => ["•", "◦", "▪"][depth.saturating_sub(1).min(2)].to_string(),
                });
            }
            Event::End(TagEnd::Item) => b.flush(),
            Event::TaskListMarker(done) => {
                b.marker = Some(if done { "☑\u{fe0e}" } else { "☐\u{fe0e}" }.to_string());
                if let Some(c) = b.cur.as_mut() {
                    c.marker = b.marker.take();
                }
            }
            Event::Start(Tag::Emphasis) => b.open(Open::Style(Sty::Italic), at),
            Event::Start(Tag::Strong) => b.open(Open::Style(Sty::Bold), at),
            Event::Start(Tag::Strikethrough) => b.open(Open::Style(Sty::Strike), at),
            Event::Start(Tag::Link { dest_url, .. }) => {
                b.open(Open::Link(dest_url.to_string()), at)
            }
            Event::Start(Tag::Image { dest_url, .. }) => {
                b.open(Open::Link(dest_url.to_string()), at);
                b.push("🖼 ", at, None);
            }
            Event::End(
                TagEnd::Emphasis
                | TagEnd::Strong
                | TagEnd::Strikethrough
                | TagEnd::Link
                | TagEnd::Image,
            ) => b.close(),
            Event::Code(s) => b.push(&s, at, Some(Sty::Code)),
            Event::Text(s) => b.push(&s, at, None),
            Event::SoftBreak => b.push(" ", at, None),
            Event::HardBreak => b.push("\n", at, None),
            Event::Html(s) | Event::InlineHtml(s) => b.push(&s, at, Some(Sty::Muted)),
            Event::FootnoteReference(s) => b.push(&format!("[{s}]"), at, Some(Sty::Muted)),
            Event::Rule => {
                b.flush();
                let line = b.line_of(at);
                let (q, d) = (b.quote, b.lists.len() as u8);
                b.out.push(Blk::new(Kind::Rule, line, q, d));
            }
            Event::Start(Tag::Table(alignments)) => {
                table_align = alignments;
                b.flush();
            }
            Event::End(TagEnd::Table) => {
                b.flush();
                table_align.clear();
            }
            Event::Start(Tag::TableHead) => {
                in_head = true;
                b.begin(Kind::TableRow { head: true }, at);
                b.cur.as_mut().expect("table row").table_align = table_align.clone();
            }
            Event::End(TagEnd::TableHead) => {
                if let Some(c) = b.cur.as_mut() {
                    let n = c.len16();
                    c.spans.push((0, n, Sty::Bold));
                }
                b.flush();
                in_head = false;
            }
            Event::Start(Tag::TableRow) => {
                b.begin(Kind::TableRow { head: false }, at);
                b.cur.as_mut().expect("table row").table_align = table_align.clone();
            }
            Event::End(TagEnd::TableRow) => b.flush(),
            Event::Start(Tag::TableCell) => {
                if b.cur.as_ref().is_some_and(|c| !c.text.is_empty()) {
                    b.push("\u{001f}", at, None);
                } else if b.cur.is_none() {
                    b.begin(Kind::Para, at);
                }
            }
            _ => {}
        }
    }
    let _ = in_head;
    b.flush();
    b.out
}

/// コードブロックの言語名(```rust など)から言語を決める
pub fn lang_of_fence(name: &str) -> Option<Lang> {
    let ext = match name.to_ascii_lowercase().as_str() {
        "javascript" | "js" | "node" => "js",
        "typescript" | "ts" => "ts",
        "python" | "py" => "py",
        "rust" | "rs" => "rs",
        "c" | "cpp" | "c++" | "h" => "cpp",
        "arduino" | "ino" => "ino",
        "html" => "html",
        "css" => "css",
        "json" | "jsonc" => "json",
        "markdown" | "md" => "md",
        "xml" | "svg" => "xml",
        "sql" => "sql",
        "yaml" | "yml" => "yaml",
        "toml" => "toml",
        "tsx" | "jsx" => "tsx",
        _ => return None,
    };
    Lang::from_path(Some(std::path::Path::new(&format!("x.{ext}"))))
}

/// GitHub 風の見出し slug。閲覧ビュー内のページ内リンク専用で、外部へは出ない。
pub fn md_slug(text: &str) -> String {
    text.trim()
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == ' ' || *c == '-')
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join("-")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(src: &str) -> Vec<(Kind, String)> {
        parse_blocks(src)
            .into_iter()
            .map(|b| (b.kind, b.text))
            .collect()
    }

    #[test]
    fn headings_paragraphs_and_inline_styles() {
        let v = parse_blocks("# 題\n\n本文 **太字** と `code` と [リンク](http://x)\n");
        assert_eq!(v[0].kind, Kind::Head(1));
        assert_eq!(v[0].text, "題");
        assert_eq!(v[1].text, "本文 太字 と code と リンク");
        let sty: Vec<Sty> = v[1].spans.iter().map(|s| s.2).collect();
        assert_eq!(sty, [Sty::Bold, Sty::Code, Sty::Link]);
        assert_eq!(v[1].links[0].2, "http://x");
        // UTF-16 の範囲(「本文 」は 3 単位)
        assert_eq!(v[1].spans[0].0, 3);
    }

    #[test]
    fn lists_quotes_code_and_rules() {
        let v = parse_blocks(
            "- a\n  - b\n1. c\n\n> q\n\n```rust\nfn x() {}\n```\n\n---\n\n- [x] done\n",
        );
        let texts: Vec<&str> = v.iter().map(|b| b.text.as_str()).collect();
        assert_eq!(texts, ["a", "b", "c", "q", "fn x() {}", "", "done"]);
        assert_eq!(v[0].marker.as_deref(), Some("•"));
        assert_eq!(v[1].marker.as_deref(), Some("◦"));
        assert_eq!(v[1].list_depth, 2);
        assert_eq!(v[2].marker.as_deref(), Some("1."));
        assert_eq!(v[3].quote, 1);
        assert_eq!(v[4].kind, Kind::Code(Some("rust".into())));
        assert_eq!(v[5].kind, Kind::Rule);
        assert_eq!(v[6].marker.as_deref(), Some("☑\u{fe0e}"));
    }

    #[test]
    fn source_lines_and_tables() {
        let v = parse_blocks("a\n\nb\n\n| x | y |\n|---|---|\n| 1 | 2 |\n");
        assert_eq!((v[0].src_line, v[1].src_line), (0, 2));
        let table = parse_blocks("| x | y |\n|:---|---:|\n| 1 | 2 |\n");
        assert_eq!(table[0].kind, Kind::TableRow { head: true });
        assert_eq!(table[0].text, "x\u{001f}y");
        assert_eq!(table[0].table_align, [Alignment::Left, Alignment::Right]);
        assert_eq!(
            kinds("| x | y |\n|---|---|\n| 1 | 2 |\n")[0].1,
            "x\u{001f}y"
        );
        assert!(lang_of_fence("rust").is_some() && lang_of_fence("nope").is_none());
    }
}
