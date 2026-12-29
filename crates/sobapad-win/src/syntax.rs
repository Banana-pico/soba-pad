//! シンタックスハイライト(tree-sitter)。ウィンドウ非依存。
//! 文法は現行版と同じ 11 言語。編集は構文木へ差分として伝え、再解析も差分で済む。
//! 色分けは「ハイライトクエリのキャプチャ名 → 色のグループ」に写して行う(クエリは各文法に同梱)。

use std::path::Path;

use ropey::Rope;
use streaming_iterator::StreamingIterator;
use tree_sitter::{
    InputEdit, Language, Node, Parser, Point, Query, QueryCursor, TextProvider, Tree,
};

/// 色のグループ(現行版のテーマの syntax キーと同じ並び)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Group {
    Keyword,
    String,
    Number,
    Comment,
    Function,
    Type,
    Property,
    Variable,
    Operator,
    Tag,
    Attribute,
    Heading,
    Link,
    /// 以下は色のグループを持たない装飾(Markdown のインライン)
    Strong,
    Emph,
}

pub const GROUPS: usize = 13;

impl Group {
    pub fn index(self) -> usize {
        self as usize
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    JavaScript,
    TypeScript,
    Tsx,
    Python,
    Rust,
    Cpp,
    Arduino,
    Html,
    Css,
    Json,
    Markdown,
    Xml,
    Sql,
    Yaml,
    Toml,
    PowerShell,
    Bash,
}

impl Lang {
    /// 手動切替のメニューに並べる言語(表示名の重複は除く)
    pub const MENU: [Lang; 16] = [
        Lang::JavaScript,
        Lang::TypeScript,
        Lang::Python,
        Lang::Rust,
        Lang::Cpp,
        Lang::Arduino,
        Lang::Html,
        Lang::Css,
        Lang::Json,
        Lang::Markdown,
        Lang::Xml,
        Lang::Sql,
        Lang::Yaml,
        Lang::Toml,
        Lang::PowerShell,
        Lang::Bash,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Lang::JavaScript => "JavaScript",
            Lang::TypeScript | Lang::Tsx => "TypeScript",
            Lang::Python => "Python",
            Lang::Rust => "Rust",
            Lang::Cpp => "C/C++",
            Lang::Arduino => "Arduino",
            Lang::Html => "HTML",
            Lang::Css => "CSS",
            Lang::Json => "JSON",
            Lang::Markdown => "Markdown",
            Lang::Xml => "XML",
            Lang::Sql => "SQL",
            Lang::Yaml => "YAML",
            Lang::Toml => "TOML",
            Lang::PowerShell => "PowerShell",
            Lang::Bash => "シェル(Bash)",
        }
    }

    /// 保存するときの既定の拡張子(ドットなし)。`from_path` で同じ言語に戻るものを選ぶ
    pub fn extension(self) -> &'static str {
        match self {
            Lang::JavaScript => "js",
            Lang::TypeScript => "ts",
            Lang::Tsx => "tsx",
            Lang::Python => "py",
            Lang::Rust => "rs",
            Lang::Cpp => "cpp",
            Lang::Arduino => "ino",
            Lang::Html => "html",
            Lang::Css => "css",
            Lang::Json => "json",
            Lang::Markdown => "md",
            Lang::Xml => "xml",
            Lang::Sql => "sql",
            Lang::Yaml => "yaml",
            Lang::Toml => "toml",
            Lang::PowerShell => "ps1",
            Lang::Bash => "sh",
        }
    }

    /// 拡張子から判定する(現行の src/languages.ts と同じ対応表)
    pub fn from_path(path: Option<&Path>) -> Option<Lang> {
        let ext = path?.extension()?.to_string_lossy().to_lowercase();
        Some(match ext.as_str() {
            "js" | "mjs" | "cjs" | "jsx" => Lang::JavaScript,
            "ts" | "mts" | "cts" => Lang::TypeScript,
            "tsx" => Lang::Tsx,
            "py" | "pyw" => Lang::Python,
            "rs" => Lang::Rust,
            "c" | "h" | "cpp" | "cc" | "cxx" | "hpp" | "hh" => Lang::Cpp,
            "ino" => Lang::Arduino,
            "html" | "htm" => Lang::Html,
            "css" => Lang::Css,
            "json" | "jsonc" => Lang::Json,
            "md" | "markdown" => Lang::Markdown,
            "xml" | "svg" | "xaml" | "csproj" => Lang::Xml,
            "sql" => Lang::Sql,
            "yaml" | "yml" => Lang::Yaml,
            "toml" => Lang::Toml,
            "ps1" | "psm1" | "psd1" => Lang::PowerShell,
            "sh" | "bash" | "zsh" => Lang::Bash,
            _ => return None,
        })
    }

    fn language(self) -> Language {
        match self {
            Lang::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
            Lang::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            Lang::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
            Lang::Python => tree_sitter_python::LANGUAGE.into(),
            Lang::Rust => tree_sitter_rust::LANGUAGE.into(),
            Lang::Cpp | Lang::Arduino => tree_sitter_cpp::LANGUAGE.into(),
            Lang::Html => tree_sitter_html::LANGUAGE.into(),
            Lang::Css => tree_sitter_css::LANGUAGE.into(),
            Lang::Json => tree_sitter_json::LANGUAGE.into(),
            Lang::Markdown => tree_sitter_md::LANGUAGE.into(),
            Lang::Xml => tree_sitter_xml::LANGUAGE_XML.into(),
            Lang::Sql => tree_sitter_sequel::LANGUAGE.into(),
            Lang::Yaml => tree_sitter_yaml::LANGUAGE.into(),
            Lang::Toml => tree_sitter_toml_ng::LANGUAGE.into(),
            Lang::PowerShell => tree_sitter_powershell::LANGUAGE.into(),
            Lang::Bash => tree_sitter_bash::LANGUAGE.into(),
        }
    }

    /// ハイライトクエリの候補(うまくいく最初のものを使う。継承元を足した版を先に試す)
    fn queries(self) -> Vec<String> {
        let join = |parts: &[&str]| parts.join("\n");
        match self {
            Lang::JavaScript => vec![
                join(&[
                    tree_sitter_javascript::HIGHLIGHT_QUERY,
                    tree_sitter_javascript::JSX_HIGHLIGHT_QUERY,
                ]),
                tree_sitter_javascript::HIGHLIGHT_QUERY.into(),
            ],
            Lang::TypeScript => vec![
                join(&[
                    tree_sitter_javascript::HIGHLIGHT_QUERY,
                    tree_sitter_typescript::HIGHLIGHTS_QUERY,
                ]),
                tree_sitter_typescript::HIGHLIGHTS_QUERY.into(),
            ],
            Lang::Tsx => vec![
                join(&[
                    tree_sitter_javascript::HIGHLIGHT_QUERY,
                    tree_sitter_javascript::JSX_HIGHLIGHT_QUERY,
                    tree_sitter_typescript::HIGHLIGHTS_QUERY,
                ]),
                join(&[
                    tree_sitter_javascript::HIGHLIGHT_QUERY,
                    tree_sitter_typescript::HIGHLIGHTS_QUERY,
                ]),
                tree_sitter_typescript::HIGHLIGHTS_QUERY.into(),
            ],
            Lang::Python => vec![tree_sitter_python::HIGHLIGHTS_QUERY.into()],
            Lang::Rust => vec![tree_sitter_rust::HIGHLIGHTS_QUERY.into()],
            Lang::Cpp => vec![
                join(&[
                    tree_sitter_c::HIGHLIGHT_QUERY,
                    tree_sitter_cpp::HIGHLIGHT_QUERY,
                ]),
                tree_sitter_cpp::HIGHLIGHT_QUERY.into(),
            ],
            Lang::Arduino => vec![
                join(&[
                    tree_sitter_c::HIGHLIGHT_QUERY,
                    tree_sitter_cpp::HIGHLIGHT_QUERY,
                    ARDUINO_HIGHLIGHT_QUERY,
                ]),
                join(&[tree_sitter_cpp::HIGHLIGHT_QUERY, ARDUINO_HIGHLIGHT_QUERY]),
                tree_sitter_cpp::HIGHLIGHT_QUERY.into(),
            ],
            Lang::Html => vec![tree_sitter_html::HIGHLIGHTS_QUERY.into()],
            Lang::Css => vec![tree_sitter_css::HIGHLIGHTS_QUERY.into()],
            Lang::Json => vec![tree_sitter_json::HIGHLIGHTS_QUERY.into()],
            Lang::Markdown => vec![tree_sitter_md::HIGHLIGHT_QUERY_BLOCK.into()],
            Lang::Xml => vec![tree_sitter_xml::XML_HIGHLIGHT_QUERY.into()],
            Lang::Sql => vec![tree_sitter_sequel::HIGHLIGHTS_QUERY.into()],
            Lang::Yaml => vec![tree_sitter_yaml::HIGHLIGHTS_QUERY.into()],
            Lang::Toml => vec![tree_sitter_toml_ng::HIGHLIGHTS_QUERY.into()],
            Lang::PowerShell => vec![tree_sitter_powershell::HIGHLIGHTS_QUERY.into()],
            Lang::Bash => vec![tree_sitter_bash::HIGHLIGHT_QUERY.into()],
        }
    }
}

/// Arduino スケッチ(.ino)向けの追加ハイライトクエリ(tree-sitter-cpp に重ねて適用)
const ARDUINO_HIGHLIGHT_QUERY: &str = r#"
((identifier) @constant.builtin
  (#match? @constant.builtin "^(HIGH|LOW|INPUT|OUTPUT|INPUT_PULLUP|INPUT_PULLDOWN|LED_BUILTIN|RISING|FALLING|CHANGE|LSBFIRST|MSBFIRST|PI|HALF_PI|TWO_PI|DEG_TO_RAD|RAD_TO_DEG|SERIAL|DISPLAY|DEFAULT|INTERNAL|EXTERNAL|BIN|OCT|DEC|HEX|A[0-9]|A1[0-5])$"))

((type_identifier) @type.builtin
  (#match? @type.builtin "^(byte|word|boolean|String)$"))

((identifier) @type.builtin
  (#match? @type.builtin "^(Serial[0-3]?|SerialUSB|Wire1?|SPI1?|EEPROM|Servo|WiFi|Ethernet|SD|PROGMEM)$"))

((identifier) @function.builtin
  (#match? @function.builtin "^(setup|loop|pinMode|digitalWrite|digitalRead|analogReference|analogRead|analogWrite|analogReadResolution|analogWriteResolution|tone|noTone|shiftOut|shiftIn|pulseIn|pulseInLong|millis|micros|delay|delayMicroseconds|min|max|abs|constrain|map|pow|sq|sqrt|bitRead|bitWrite|bitSet|bitClear|bit|lowByte|highByte|attachInterrupt|detachInterrupt|digitalPinToInterrupt|interrupts|noInterrupts|randomSeed|random|yield|F)$"))
"#;

/// キャプチャ名(`keyword.control`、`string.special` など)を色のグループへ。色を付けないものは None。
pub fn group_of(name: &str) -> Option<Group> {
    let head = name.split('.').next().unwrap_or(name);
    Some(match head {
        "keyword" | "conditional" | "repeat" | "include" | "exception" | "storageclass"
        | "preproc" | "define" => Group::Keyword,
        "boolean" | "number" | "float" | "constant" => Group::Number,
        "string" | "character" | "escape" => {
            if name.contains("url") || name.contains("uri") {
                Group::Link
            } else {
                Group::String
            }
        }
        "comment" => Group::Comment,
        "function" | "method" => Group::Function,
        "type" | "constructor" | "namespace" | "module" => Group::Type,
        "property" | "field" => Group::Property,
        "attribute" => Group::Attribute,
        "tag" => Group::Tag,
        "operator" => Group::Operator,
        "variable" | "parameter" => {
            if name.contains("member") || name.contains("field") {
                Group::Property
            } else {
                Group::Variable
            }
        }
        "markup" | "text" => {
            if name.contains("heading") || name.contains("title") {
                Group::Heading
            } else if name.contains("link") || name.contains("uri") || name.contains("reference") {
                Group::Link
            } else if name.contains("raw") || name.contains("literal") {
                Group::String
            } else {
                return None;
            }
        }
        _ => return None,
    })
}

/// 構文木が使うバイト列の供給元(ロープ)。述語(`#eq?` など)の評価に必要。
struct RopeProvider<'a>(&'a Rope);

impl<'a> TextProvider<&'a [u8]> for RopeProvider<'a> {
    type I = std::iter::Map<ropey::iter::Chunks<'a>, fn(&'a str) -> &'a [u8]>;
    fn text(&mut self, node: Node) -> Self::I {
        self.0
            .byte_slice(node.byte_range())
            .chunks()
            .map(str::as_bytes as fn(&'a str) -> &'a [u8])
    }
}

fn point_of(rope: &Rope, byte: usize) -> Point {
    let line = rope.byte_to_line(byte);
    Point {
        row: line,
        column: byte - rope.line_to_byte(line),
    }
}

pub struct Syntax {
    pub lang: Lang,
    parser: std::cell::RefCell<Parser>,
    query: Query,
    groups: Vec<Option<Group>>,
    /// 折りたたみの判定(&self)からも再解析できるよう、内部可変にしている
    tree: std::cell::RefCell<Option<Tree>>,
    dirty: std::cell::Cell<bool>,
    /// 解析が打ち切られた/危険な入力だった(その文書では構文解析を止める)
    failed: std::cell::Cell<bool>,
}

impl Syntax {
    pub fn new(lang: Lang) -> Option<Syntax> {
        let language = lang.language();
        let mut parser = Parser::new();
        parser.set_language(&language).ok()?;
        let query = lang
            .queries()
            .into_iter()
            .find_map(|q| Query::new(&language, &q).ok())?;
        let groups = query.capture_names().iter().map(|n| group_of(n)).collect();
        Some(Syntax {
            lang,
            parser: std::cell::RefCell::new(parser),
            query,
            groups,
            tree: std::cell::RefCell::new(None),
            dirty: std::cell::Cell::new(true),
            failed: std::cell::Cell::new(false),
        })
    }

    /// 編集を構文木へ伝える。**本文を変更する前に**呼ぶ(変更前の位置が必要なため)。
    pub fn record_edit(&mut self, rope: &Rope, pos: usize, removed: usize, inserted: &str) {
        self.dirty.set(true);
        let mut guard = self.tree.borrow_mut();
        let Some(tree) = guard.as_mut() else {
            return;
        };
        let start = rope.char_to_byte(pos);
        let old_end = rope.char_to_byte(pos + removed);
        let start_pos = point_of(rope, start);
        let new_end_pos = match inserted.rfind('\n') {
            Some(i) => Point {
                row: start_pos.row + inserted.matches('\n').count(),
                column: inserted.len() - i - 1,
            },
            None => Point {
                row: start_pos.row,
                column: start_pos.column + inserted.len(),
            },
        };
        tree.edit(&InputEdit {
            start_byte: start,
            old_end_byte: old_end,
            new_end_byte: start + inserted.len(),
            start_position: start_pos,
            old_end_position: point_of(rope, old_end),
            new_end_position: new_end_pos,
        });
    }

    /// 必要なら(編集があれば)再解析する。古い構文木を渡すので差分だけの解析で済む。
    fn ensure(&self, rope: &Rope) {
        if self.failed.get() || (self.tree.borrow().is_some() && !self.dirty.get()) {
            return;
        }
        // 細工された入力(深すぎる入れ子)は、パーサーのスタックを使い果たして落ちるので、解析しない
        if too_deep(self.lang, rope) {
            self.fail();
            return;
        }
        let start = std::time::Instant::now();
        let mut progress = |_: &tree_sitter::ParseState| {
            if start.elapsed() > PARSE_BUDGET {
                std::ops::ControlFlow::Break(())
            } else {
                std::ops::ControlFlow::Continue(())
            }
        };
        let tree = {
            let old = self.tree.borrow();
            self.parser.borrow_mut().parse_with_options(
                &mut |byte, _| -> &[u8] {
                    if byte >= rope.len_bytes() {
                        return &[];
                    }
                    let (chunk, start, _, _) = rope.chunk_at_byte(byte);
                    &chunk.as_bytes()[byte - start..]
                },
                old.as_ref(),
                Some(tree_sitter::ParseOptions::new().progress_callback(&mut progress)),
            )
        };
        match tree {
            Some(t) => *self.tree.borrow_mut() = Some(t),
            // 時間切れ: この文書は色付け・折りたたみをやめる(UI を止め続けないため)
            None => self.fail(),
        }
        self.dirty.set(false);
    }

    fn fail(&self) {
        self.failed.set(true);
        self.dirty.set(false);
        *self.tree.borrow_mut() = None;
        self.parser.borrow_mut().reset();
    }

    /// その行から始まる、折りたためる構文(ブロック・関数・クラス・配列・要素・節など)の終了行。
    /// 行頭のトークンと行末のトークンから親をたどって探し、いちばん内側のものを使う。
    /// 閉じ括弧だけの最終行は残す(`}` が見えたまま中身だけ畳む)。折りたたむ中身がなければ None。
    pub fn fold_end_line(&self, rope: &Rope, line: usize) -> Option<usize> {
        if line >= rope.len_lines() {
            return None;
        }
        self.ensure(rope);
        let guard = self.tree.borrow();
        let root = guard.as_ref()?.root_node();
        let text = rope.line(line);
        let first = text.chars().position(|c| !c.is_whitespace())?;
        let last = text
            .chars()
            .enumerate()
            .filter(|(_, c)| !c.is_whitespace())
            .last()?
            .0;
        let base = rope.line_to_char(line);
        let at = |c: usize| rope.char_to_byte(base + c);
        let mut best: Option<(usize, usize)> = None; // (範囲の長さ, 終了行)
        for byte in [at(first), at(last)] {
            let mut node = root.descendant_for_byte_range(byte, byte + 1);
            while let Some(n) = node {
                node = n.parent();
                let (s, e) = (n.start_position(), n.end_position());
                if s.row != line || e.row <= line || !is_foldable_kind(n.kind()) {
                    continue;
                }
                let end_row = if e.column == 0 { e.row - 1 } else { e.row };
                if end_row <= line {
                    continue;
                }
                let tail: String = rope.line(end_row).chars().collect();
                let t = tail.trim().trim_end_matches([';', ',']);
                let closer_only = !t.is_empty()
                    && (t.chars().all(|c| matches!(c, '}' | ')' | ']')) || t.starts_with("</"));
                let end_line = if closer_only { end_row - 1 } else { end_row };
                if end_line <= line {
                    continue;
                }
                let len = n.end_byte() - n.start_byte();
                if best.is_none_or(|(l, _)| len < l) {
                    best = Some((len, end_line));
                }
            }
        }
        best.map(|(_, l)| l)
    }

    /// 文字範囲 [start, end) のハイライト。(開始, 終了, グループ) を、後ろに来るほど優先する順で返す。
    pub fn highlights(
        &mut self,
        rope: &Rope,
        start: usize,
        end: usize,
    ) -> Vec<(usize, usize, Group)> {
        self.ensure(rope);
        let guard = self.tree.borrow();
        let Some(tree) = guard.as_ref() else {
            return Vec::new();
        };
        let len = rope.len_chars();
        let (a, b) = (
            rope.char_to_byte(start.min(len)),
            rope.char_to_byte(end.min(len)),
        );
        if a >= b {
            return Vec::new();
        }
        let mut cursor = QueryCursor::new();
        cursor.set_byte_range(a..b);
        let mut found: Vec<(usize, usize, usize, Group)> = Vec::new();
        let mut matches = cursor.matches(&self.query, tree.root_node(), RopeProvider(rope));
        while let Some(m) = matches.next() {
            for c in m.captures() {
                let Some(g) = self.groups.get(c.index as usize).copied().flatten() else {
                    continue;
                };
                let r = c.node.byte_range();
                if r.end > a && r.start < b {
                    found.push((m.pattern_index, r.start.max(a), r.end.min(b), g));
                }
            }
        }
        found.sort_by_key(|f| f.0); // 後のパターンが優先(安定ソートなので同順位は出現順)
        found
            .into_iter()
            .map(|(_, s, e, g)| (rope.byte_to_char(s), rope.byte_to_char(e), g))
            .collect()
    }
}

/// Markdown のインライン記法(`code` / **太字** / *斜体*)を行ごとに拾う。`base` は `text` の先頭の文字位置。
/// コードの中は太字・斜体にしない。ブロック構造(コードフェンス内など)は見ないので、あくまで簡易の強調。
pub fn markdown_inline(text: &str, base: usize) -> Vec<(usize, usize, Group)> {
    use regex::Regex;
    use std::sync::OnceLock;
    static RE: OnceLock<[Regex; 3]> = OnceLock::new();
    let re = RE.get_or_init(|| {
        [
            Regex::new(r"`[^`\n]+`").unwrap(),
            Regex::new(r"\*\*[^*\s](?:[^*\n]*[^*\s])?\*\*|__[^_\s](?:[^_\n]*[^_\s])?__").unwrap(),
            Regex::new(r"\*[^*\s](?:[^*\n]*[^*\s])?\*|\b_[^_\s](?:[^_\n]*[^_\s])?_\b").unwrap(),
        ]
    });
    let kinds = [Group::String, Group::Strong, Group::Emph];
    let mut out = Vec::new();
    let mut off = base;
    for line in text.split('\n') {
        let mut taken: Vec<(usize, usize)> = Vec::new();
        for (r, g) in re.iter().zip(kinds) {
            for m in r.find_iter(line) {
                if taken.iter().any(|&(a, b)| m.start() < b && m.end() > a) {
                    continue;
                }
                taken.push((m.start(), m.end()));
                let s = off + line[..m.start()].chars().count();
                out.push((s, s + m.as_str().chars().count(), g));
            }
        }
        off += line.chars().count() + 1;
    }
    out
}

/// 1 回の構文解析に使える時間(UI スレッドで同期実行するため)
const PARSE_BUDGET: std::time::Duration = std::time::Duration::from_millis(800);
/// これより深い入れ子の入力は解析しない
const MAX_NEST: i64 = 1500;

/// 括弧の入れ子(YAML は「- 」の連続とインデント)が深すぎないか
fn too_deep(lang: Lang, rope: &Rope) -> bool {
    if lang == Lang::Yaml {
        return rope.lines().any(|l| {
            let mut dashes = 0;
            let mut spaces = 0;
            let mut it = l.chars().peekable();
            while let Some(c) = it.next() {
                match c {
                    ' ' => spaces += 1,
                    '-' if it.peek() == Some(&' ') => dashes += 1,
                    _ => break,
                }
            }
            dashes > 100 || spaces > 1000
        });
    }
    let (mut depth, mut max) = (0i64, 0i64);
    for chunk in rope.chunks() {
        for b in chunk.bytes() {
            match b {
                b'{' | b'[' | b'(' => {
                    depth += 1;
                    max = max.max(depth);
                }
                b'}' | b']' | b')' => depth = (depth - 1).max(0),
                _ => {}
            }
        }
        if max > MAX_NEST {
            return true;
        }
    }
    false
}

/// 折りたためる構文の種類か(文法ごとに名前が違うので、名前の一部で判定する)
fn is_foldable_kind(kind: &str) -> bool {
    const SKIP: [&str; 6] = [
        "program",
        "source_file",
        "module",
        "translation_unit",
        "document",
        "stylesheet",
    ];
    const WORDS: [&str; 18] = [
        "block",
        "body",
        "object",
        "array",
        "dictionary",
        "list",
        "function",
        "method",
        "class",
        "struct",
        "enum",
        "impl",
        "trait",
        "element",
        "rule_set",
        "section",
        "statement",
        "table",
    ];
    !SKIP.contains(&kind) && WORDS.iter().any(|w| kind.contains(w))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_inline_finds_code_strong_and_emphasis_without_overlap() {
        let t = "a **b** `c **d**` *e* x_y_z";
        let v: Vec<_> = markdown_inline(t, 0)
            .into_iter()
            .map(|(a, b, g)| (t.chars().skip(a).take(b - a).collect::<String>(), g))
            .collect();
        assert_eq!(
            v,
            [
                ("`c **d**`".to_string(), Group::String),
                ("**b**".to_string(), Group::Strong),
                ("*e*".to_string(), Group::Emph)
            ]
        );
    }

    fn spans(lang: Lang, src: &str) -> Vec<(String, Group)> {
        let rope = Rope::from_str(src);
        let mut s = Syntax::new(lang).expect("grammar");
        s.highlights(&rope, 0, rope.len_chars())
            .into_iter()
            .map(|(a, b, g)| (rope.slice(a..b).to_string(), g))
            .collect()
    }

    fn has(v: &[(String, Group)], text: &str, g: Group) -> bool {
        v.iter().any(|(t, gg)| t == text && *gg == g)
    }

    #[test]
    fn every_language_builds_and_highlights_something() {
        for (lang, src) in [
            (Lang::JavaScript, "const a = 1; // c\n"),
            (Lang::TypeScript, "let x: number = 1;\n"),
            (Lang::Tsx, "const a = <div className=\"x\">hi</div>;\n"),
            (Lang::Python, "def f(x):\n    return x  # c\n"),
            (Lang::Rust, "fn main() { let s = \"a\"; }\n"),
            (Lang::Cpp, "int main() { return 0; }\n"),
            (
                Lang::Arduino,
                "void setup() { pinMode(LED_BUILTIN, OUTPUT); Serial.begin(9600); }\nvoid loop() { byte v = HIGH; digitalWrite(LED_BUILTIN, v); delay(500); }\n",
            ),
            (Lang::Html, "<a href=\"x\">t</a>\n"),
            (Lang::Css, "a { color: red; }\n"),
            (Lang::Json, "{\"a\": [1, true]}\n"),
            (Lang::Markdown, "# Title\n\ntext\n"),
            (Lang::Xml, "<a b=\"c\">d</a>\n"),
            (Lang::Sql, "SELECT a FROM t;\n"),
            (Lang::Yaml, "name: app # c\nitems:\n  - 1\n  - true\n"),
            (Lang::Toml, "[package]\nname = \"a\"\nn = 1\n"),
        ] {
            let v = spans(lang, src);
            assert!(!v.is_empty(), "{lang:?} は何も色分けされなかった");
        }
    }

    #[test]
    fn rust_keywords_strings_comments_and_functions() {
        let v = spans(Lang::Rust, "// note\nfn main() { let s = \"hi\"; }\n");
        assert!(has(&v, "fn", Group::Keyword), "{v:?}");
        assert!(has(&v, "let", Group::Keyword));
        assert!(has(&v, "\"hi\"", Group::String));
        assert!(has(&v, "// note", Group::Comment));
        assert!(has(&v, "main", Group::Function));

        let ino = spans(
            Lang::Arduino,
            "void setup() { byte v = HIGH; pinMode(LED_BUILTIN, OUTPUT); Serial.begin(9600); }\n",
        );
        assert!(has(&ino, "HIGH", Group::Number), "{ino:?}");
        assert!(has(&ino, "LED_BUILTIN", Group::Number), "{ino:?}");
        assert!(has(&ino, "OUTPUT", Group::Number), "{ino:?}");
        assert!(has(&ino, "byte", Group::Type), "{ino:?}");
        assert!(has(&ino, "Serial", Group::Type), "{ino:?}");
        assert!(has(&ino, "pinMode", Group::Function), "{ino:?}");
        assert!(has(&ino, "setup", Group::Function), "{ino:?}");
    }

    #[test]
    fn markdown_heading_and_japanese_offsets_are_in_characters() {
        let src = "# 見出し\n\n本文\n";
        let rope = Rope::from_str(src);
        let mut s = Syntax::new(Lang::Markdown).unwrap();
        let h = s.highlights(&rope, 0, rope.len_chars());
        assert!(
            h.iter()
                .any(|(a, b, g)| *g == Group::Heading && (*a, *b) == (2, 5)),
            "{h:?}"
        ); // 記号「# 」を除く「見出し」(文字位置 2〜5)
    }

    #[test]
    fn incremental_edit_updates_the_highlights() {
        let mut rope = Rope::from_str("let a = 1;\n");
        let mut s = Syntax::new(Lang::JavaScript).unwrap();
        let _ = s.highlights(&rope, 0, rope.len_chars()); // 最初の解析
        // 先頭に「// 」を足してコメントにする
        s.record_edit(&rope, 0, 0, "// ");
        rope.insert(0, "// ");
        let v: Vec<_> = s
            .highlights(&rope, 0, rope.len_chars())
            .into_iter()
            .map(|(a, b, g)| (rope.slice(a..b).to_string(), g))
            .collect();
        assert!(
            v.iter()
                .any(|(t, g)| *g == Group::Comment && t.starts_with("// let")),
            "{v:?}"
        );
        assert!(!v.iter().any(|(_, g)| *g == Group::Keyword));
    }

    #[test]
    fn range_limits_the_result_and_extension_detection_matches_the_old_table() {
        let rope = Rope::from_str("fn a() {}\nfn b() {}\n");
        let mut s = Syntax::new(Lang::Rust).unwrap();
        let second_line = s.highlights(&rope, 10, rope.len_chars());
        assert!(second_line.iter().all(|(a, _, _)| *a >= 10));
        assert_eq!(Lang::from_path(Some(Path::new("A.TSX"))), Some(Lang::Tsx));
        assert_eq!(Lang::from_path(Some(Path::new("x.hpp"))), Some(Lang::Cpp));
        assert_eq!(
            Lang::from_path(Some(Path::new("blink.ino"))),
            Some(Lang::Arduino)
        );
        assert_eq!(
            Lang::from_path(Some(Path::new("BLINK.INO"))),
            Some(Lang::Arduino)
        );
        assert_eq!(Lang::from_path(Some(Path::new("notes.txt"))), None);
        assert_eq!(Lang::from_path(None), None);
    }

    #[test]
    fn save_extension_maps_back_to_the_same_language() {
        let mut all = Lang::MENU.to_vec();
        all.push(Lang::Tsx);
        for lang in all {
            let name = format!("a.{}", lang.extension());
            assert_eq!(
                Lang::from_path(Some(Path::new(&name))),
                Some(lang),
                "{name}"
            );
        }
        assert_eq!(Lang::Html.extension(), "html");
    }

    #[test]
    fn capture_names_map_to_groups() {
        assert_eq!(group_of("keyword.control"), Some(Group::Keyword));
        assert_eq!(group_of("string.special.url"), Some(Group::Link));
        assert_eq!(group_of("function.method"), Some(Group::Function));
        assert_eq!(group_of("markup.heading.1"), Some(Group::Heading));
        assert_eq!(group_of("punctuation.bracket"), None);
    }

    #[test]
    fn syntax_folding_hides_the_inside_of_blocks_and_sections() {
        let end = |lang: Lang, src: &str, line: usize| {
            let rope = Rope::from_str(src);
            Syntax::new(lang).unwrap().fold_end_line(&rope, line)
        };
        // the closing brace stays visible
        assert_eq!(
            end(
                Lang::Rust,
                "fn main() {
    let a = 1;
}
",
                0
            ),
            Some(1)
        );
        // a line that is not the start of any block
        assert_eq!(
            end(
                Lang::Rust,
                "fn main() {
    let a = 1;
}
",
                1
            ),
            None
        );
        // indentation-based languages: through the last statement
        assert_eq!(
            end(
                Lang::Python,
                "def f():
    x = 1
    y = 2
",
                0
            ),
            Some(2)
        );
        // markdown: a heading folds its whole section (including sub-sections)
        assert_eq!(
            end(
                Lang::Markdown,
                "# A

text

## B

more
",
                0
            ),
            Some(6) // a higher heading also folds its sub-sections
        );
        // yaml mapping / toml table
        assert_eq!(end(Lang::Yaml, "a:\n  b: 1\n  c: 2\nd: 3\n", 0), Some(2));
        assert_eq!(end(Lang::Toml, "[t]\na = 1\nb = 2\n", 0), Some(2));
        // json object spanning lines
        assert_eq!(
            end(
                Lang::Json,
                "{
  \"a\": 1
}
",
                0
            ),
            Some(1)
        );
    }

    #[test]
    fn pathological_nesting_is_refused_instead_of_crashing_the_parser() {
        let deep = Rope::from_str(&"a:{".repeat(11_000));
        assert!(too_deep(Lang::JavaScript, &deep));
        assert!(!too_deep(Lang::JavaScript, &Rope::from_str("{a:[1,(2)]}")));
        assert!(too_deep(Lang::Yaml, &Rope::from_str(&"- ".repeat(400))));
        assert!(!too_deep(Lang::Yaml, &Rope::from_str("- a\n- b\n")));
        // 解析を呼んでも落ちず、色付けは空になる
        let mut sy = Syntax::new(Lang::JavaScript).unwrap();
        assert!(sy.highlights(&deep, 0, 10).is_empty());
    }
}
