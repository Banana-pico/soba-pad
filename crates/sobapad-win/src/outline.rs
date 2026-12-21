//! アウトライン(見出し・関数・クラスの一覧)の抽出。現行版(src/outline.ts)と同じ規則。
//! 構文木ではなく行ごとのパターンで拾う(軽く、どの言語でも同じ作り)。誤検出より取りこぼしを許す方針。

use std::sync::LazyLock;

use regex::Regex;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Heading,
    Function,
    Class,
    Type,
}

impl Kind {
    /// 行頭の印(現行の KIND_MARK)
    pub fn mark(self) -> &'static str {
        match self {
            Kind::Heading => "#",
            Kind::Function => "\u{0192}",
            Kind::Class => "\u{25c6}",
            Kind::Type => "T",
        }
    }
    /// ツールチップ用の種類名
    pub fn label(self) -> &'static str {
        match self {
            Kind::Heading => "見出し",
            Kind::Function => "関数",
            Kind::Class => "クラス",
            Kind::Type => "型",
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Item {
    pub title: String,
    /// 1 始まり
    pub line: usize,
    /// 入れ子の深さ(0 始まり)
    pub level: usize,
    pub kind: Kind,
}

/// 走査する最大行数(巨大ファイルで固まらないように。超えた分は目次に出ない)
pub const MAX_SCAN_LINES: usize = 200_000;
const MAX_TITLE: usize = 80;
const MAX_LINE_CHARS: usize = 2000;

const CONTROL_WORDS: [&str; 14] = [
    "if",
    "for",
    "while",
    "switch",
    "catch",
    "return",
    "else",
    "function",
    "do",
    "try",
    "with",
    "sizeof",
    "using",
    "namespace",
];

fn clip(s: &str) -> String {
    if s.chars().count() > MAX_TITLE {
        s.chars().take(MAX_TITLE - 1).collect::<String>() + "\u{2026}"
    } else {
        s.to_string()
    }
}

fn indent_of(line: &str) -> usize {
    let mut w = 0;
    for c in line.chars() {
        match c {
            ' ' => w += 1,
            '\t' => w += 4,
            _ => break,
        }
    }
    w
}

fn re(p: &str) -> Regex {
    Regex::new(p).expect("outline regex")
}

type Hit = (String, usize, Kind); // (題名, 深さ, 種類)

// ---- 抽出器 ----
struct Markdown {
    in_fence: bool,
}

static ATX: LazyLock<Regex> = LazyLock::new(|| re(r"^(#{1,6})[ \t]+(.+?)[ \t#]*$"));
static FENCE: LazyLock<Regex> = LazyLock::new(|| re(r"^\s{0,3}(```|~~~)"));

impl Markdown {
    /// Markdown の見出し。コードブロック(```)の中は除く
    fn next(&mut self, line: &str) -> Option<Hit> {
        if FENCE.is_match(line) {
            self.in_fence = !self.in_fence;
            return None;
        }
        if self.in_fence {
            return None;
        }
        let m = ATX.captures(line)?;
        Some((clip(&m[2]), m[1].len() - 1, Kind::Heading))
    }
}

static MARKED: LazyLock<Regex> = LazyLock::new(|| re(r"^[■□●○◆◇▼▲]\s*(.+?)\s*$"));
static BRACKETED: LazyLock<Regex> = LazyLock::new(|| re(r"^【(.+?)】\s*$"));
static CHAPTER: LazyLock<Regex> =
    LazyLock::new(|| re(r"^(第[0-9０-９一二三四五六七八九十百]+[章節編部].*?)\s*$"));

/// プレーンテキスト: Markdown 風の # 見出しに加え、日本語のメモで使われる ■ 【】 第N章 も見出しとして拾う
fn plain(md: &mut Markdown, line: &str) -> Option<Hit> {
    if let Some(h) = md.next(line) {
        return Some(h);
    }
    for r in [&*MARKED, &*BRACKETED, &*CHAPTER] {
        if let Some(m) = r.captures(line) {
            return Some((clip(&m[1]), 0, Kind::Heading));
        }
    }
    None
}

const ID: &str = r"[A-Za-z_$][A-Za-z0-9_$]*";
static JS_FN: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        r"^\s*(?:export\s+)?(?:default\s+)?(?:async\s+)?function\s*\*?\s*({ID})"
    ))
});
static JS_CLASS: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        r"^\s*(?:export\s+)?(?:default\s+)?(?:abstract\s+)?class\s+({ID})"
    ))
});
static JS_TYPE: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        r"^\s*(?:export\s+)?(?:declare\s+)?(?:interface|type|enum)\s+({ID})"
    ))
});
static JS_ARROW: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        r"^\s*(?:export\s+)?(?:const|let|var)\s+({ID})\s*(?::[^=]+)?=\s*(?:async\s*)?(?:\([^)]*\)|{ID})\s*(?::[^=]+)?=>"
    ))
});
static JS_METHOD: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        r"^\s{{2,}}(?:(?:public|private|protected|static|async|get|set|override|readonly)\s+)*({ID})\s*\([^)]*\)\s*(?::\s*[^{{=]+)?\{{\s*$"
    ))
});

fn js(line: &str) -> Option<Hit> {
    if let Some(m) = JS_CLASS.captures(line) {
        return Some((m[1].to_string(), 0, Kind::Class));
    }
    if let Some(m) = JS_TYPE.captures(line) {
        return Some((m[1].to_string(), 0, Kind::Type));
    }
    if let Some(m) = JS_FN.captures(line).or_else(|| JS_ARROW.captures(line)) {
        return Some((
            format!("{}()", &m[1]),
            (indent_of(line) / 2).min(3),
            Kind::Function,
        ));
    }
    if let Some(m) = JS_METHOD.captures(line)
        && !CONTROL_WORDS.contains(&&m[1])
    {
        return Some((format!("{}()", &m[1]), 1, Kind::Function));
    }
    None
}

static PY: LazyLock<Regex> =
    LazyLock::new(|| re(r"^(\s*)(?:async\s+)?(def|class)\s+([A-Za-z0-9_]+)"));

fn python(line: &str) -> Option<Hit> {
    let m = PY.captures(line)?;
    let is_class = &m[2] == "class";
    Some((
        format!("{}{}", &m[3], if is_class { "" } else { "()" }),
        indent_of(&m[1]) / 4,
        if is_class {
            Kind::Class
        } else {
            Kind::Function
        },
    ))
}

const VIS: &str = r"(?:pub(?:\([^)]*\))?\s+)?";
static RS_FN: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        r#"^(\s*){VIS}(?:const\s+)?(?:async\s+)?(?:unsafe\s+)?(?:extern\s+"[^"]*"\s+)?fn\s+([A-Za-z0-9_]+)"#
    ))
});
static RS_TYPE: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        r"^(\s*){VIS}(struct|enum|trait|mod|union)\s+([A-Za-z0-9_]+)"
    ))
});
static RS_IMPL: LazyLock<Regex> =
    LazyLock::new(|| re(r"^(\s*)(?:unsafe\s+)?impl(?:<[^>]*>)?\s+(.+?)\s*(?:where\b.*)?\{?\s*$"));
static TRAILING_BRACE: LazyLock<Regex> = LazyLock::new(|| re(r"\s*\{$"));

fn rust(line: &str) -> Option<Hit> {
    if let Some(m) = RS_FN.captures(line) {
        return Some((format!("{}()", &m[2]), indent_of(&m[1]) / 4, Kind::Function));
    }
    if let Some(m) = RS_TYPE.captures(line) {
        let kind = if &m[2] == "mod" {
            Kind::Type
        } else {
            Kind::Class
        };
        return Some((format!("{} {}", &m[2], &m[3]), indent_of(&m[1]) / 4, kind));
    }
    if let Some(m) = RS_IMPL.captures(line) {
        let target = TRAILING_BRACE.replace(&m[2], "");
        return Some((
            clip(&format!("impl {target}")),
            indent_of(&m[1]) / 4,
            Kind::Class,
        ));
    }
    None
}

static C_FN: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"^[A-Za-z_][A-Za-z0-9_:<>,*&\s]*?[\s*&]+([A-Za-z_~][A-Za-z0-9_:]*)\s*\([^;]*\)\s*(?:const\s*)?(?:noexcept\s*)?(?:\{.*)?$",
    )
});
static C_CLASS: LazyLock<Regex> =
    LazyLock::new(|| re(r"^(?:typedef\s+)?(?:class|struct|enum|union)\s+([A-Za-z0-9_]+)"));

/// 桁 0 から始まる関数定義と class/struct。制御構文(if/for など)は除く
fn c(line: &str) -> Option<Hit> {
    let ends_semi = line.trim_end().ends_with(';');
    if let Some(m) = C_CLASS.captures(line)
        && !ends_semi
    {
        return Some((m[1].to_string(), 0, Kind::Class));
    }
    if let Some(m) = C_FN.captures(line)
        && !CONTROL_WORDS.contains(&&m[1])
        && !line.contains('=')
        && !ends_semi
    {
        return Some((format!("{}()", &m[1]), 0, Kind::Function));
    }
    None
}

static HTML_H: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)<h([1-6])\b[^>]*>(.*?)</h([1-6])>"));
static HTML_TAG: LazyLock<Regex> = LazyLock::new(|| re(r"<[^>]*>"));

fn html(line: &str) -> Option<Hit> {
    // 後方参照が使えないので、開きと閉じの番号が同じかを後で確かめる
    let m = HTML_H.captures_iter(line).find(|m| m[1] == m[3])?;
    let text = HTML_TAG.replace_all(&m[2], "");
    let text = text.trim();
    (!text.is_empty()).then(|| {
        (
            clip(text),
            m[1].parse::<usize>().unwrap_or(1) - 1,
            Kind::Heading,
        )
    })
}

static SQL: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r#"(?i)^\s*create\s+(?:or\s+replace\s+)?(table|view|function|procedure|index|trigger)\s+(?:if\s+not\s+exists\s+)?([A-Za-z0-9_."`\[\]]+)"#,
    )
});

fn sql(line: &str) -> Option<Hit> {
    let m = SQL.captures(line)?;
    let what = m[1].to_lowercase();
    let kind = if what == "table" || what == "view" {
        Kind::Type
    } else {
        Kind::Function
    };
    Some((format!("{what} {}", &m[2]), 0, kind))
}

/// 行の並びからアウトラインを作る。`language` は言語の表示名(未判定は「テキスト」)。
pub fn extract<I: IntoIterator<Item = String>>(
    language: &str,
    lines: I,
    max_lines: usize,
) -> Vec<Item> {
    // CSS / JSON / XML は目次にできる構造がない(または巨大になりやすい)ので出さない
    if matches!(language, "CSS" | "JSON" | "XML") {
        return Vec::new();
    }
    let mut md = Markdown { in_fence: false };
    let mut out = Vec::new();
    for (i, text) in lines.into_iter().enumerate() {
        let n = i + 1;
        if n > max_lines {
            break;
        }
        if text.chars().take(MAX_LINE_CHARS + 1).count() > MAX_LINE_CHARS {
            continue; // minify 済みなど、極端に長い行は対象にしない
        }
        let hit = match language {
            "Markdown" => md.next(&text),
            "JavaScript" | "TypeScript" => js(&text),
            "Python" => python(&text),
            "Rust" => rust(&text),
            "C/C++" => c(&text),
            "HTML" => html(&text),
            "SQL" => sql(&text),
            _ => plain(&mut md, &text),
        };
        if let Some((title, level, kind)) = hit {
            out.push(Item {
                title,
                line: n,
                level,
                kind,
            });
        }
    }
    out
}

/// カーソルのある行(1 始まり)が属する項目の位置。`lines` は項目の行番号(昇順)。どの項目よりも前なら None。
pub fn current_index(lines: &[usize], line: usize) -> Option<usize> {
    lines.partition_point(|&l| l <= line).checked_sub(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(lang: &str, src: &str) -> Vec<(String, usize, usize, Kind)> {
        extract(lang, src.lines().map(str::to_string), MAX_SCAN_LINES)
            .into_iter()
            .map(|i| (i.title, i.line, i.level, i.kind))
            .collect()
    }

    #[test]
    fn markdown_headings_skip_code_fences() {
        let v = run(
            "Markdown",
            "# A\ntext\n```\n# not a heading\n```\n## B ##\n",
        );
        assert_eq!(
            v,
            vec![
                ("A".into(), 1, 0, Kind::Heading),
                ("B".into(), 6, 1, Kind::Heading)
            ]
        );
    }

    #[test]
    fn plain_text_picks_japanese_memo_headings() {
        let v = run(
            "テキスト",
            "■ 概要\n本文\n【注意】\n第3章 まとめ\n# md 風\n",
        );
        let titles: Vec<_> = v.iter().map(|x| x.0.as_str()).collect();
        assert_eq!(titles, ["概要", "注意", "第3章 まとめ", "md 風"]);
    }

    #[test]
    fn javascript_functions_classes_types_arrows_and_methods() {
        let src = "export async function load() {}\nclass Foo {\n  run(a) {\n  }\n  if (x) {\n}\nconst f = (a) => a;\ninterface I {}\n";
        let v = run("TypeScript", src);
        assert!(v.contains(&("load()".into(), 1, 0, Kind::Function)));
        assert!(v.contains(&("Foo".into(), 2, 0, Kind::Class)));
        assert!(v.contains(&("run()".into(), 3, 1, Kind::Function)));
        assert!(!v.iter().any(|x| x.0 == "if()")); // 制御構文は除く
        assert!(v.contains(&("f()".into(), 7, 0, Kind::Function)));
        assert!(v.contains(&("I".into(), 8, 0, Kind::Type)));
    }

    #[test]
    fn python_nesting_uses_four_space_levels() {
        let v = run(
            "Python",
            "class A:\n    def m(self):\n        pass\nasync def top():\n",
        );
        assert_eq!(
            v,
            vec![
                ("A".into(), 1, 0, Kind::Class),
                ("m()".into(), 2, 1, Kind::Function),
                ("top()".into(), 4, 0, Kind::Function)
            ]
        );
    }

    #[test]
    fn rust_items_and_impl_blocks() {
        let v = run(
            "Rust",
            "pub struct S;\nimpl S {\n    pub fn new() -> S { S }\n}\nmod m {}\npub(crate) async fn run() {}\n",
        );
        assert!(v.contains(&("struct S".into(), 1, 0, Kind::Class)));
        assert!(v.contains(&("impl S".into(), 2, 0, Kind::Class)));
        assert!(v.contains(&("new()".into(), 3, 1, Kind::Function)));
        assert!(v.contains(&("mod m".into(), 5, 0, Kind::Type)));
        assert!(v.contains(&("run()".into(), 6, 0, Kind::Function)));
    }

    #[test]
    fn c_functions_skip_control_statements_and_prototypes() {
        let v = run(
            "C/C++",
            "int main(int argc, char **argv) {\n    if (x) {\n}\nint proto(int);\nstruct P {\n",
        );
        let titles: Vec<_> = v.iter().map(|x| x.0.as_str()).collect();
        assert_eq!(titles, ["main()", "P"]);
    }

    #[test]
    fn html_headings_strip_tags_and_need_matching_levels() {
        let v = run(
            "HTML",
            "<h2 class=\"x\">Hello <b>world</b></h2>\n<h1>bad</h2>\n",
        );
        assert_eq!(v, vec![("Hello world".into(), 1, 1, Kind::Heading)]);
    }

    #[test]
    fn sql_create_statements_and_unsupported_languages() {
        let v = run(
            "SQL",
            "CREATE TABLE IF NOT EXISTS users (id int);\ncreate or replace view v as select 1;\nCREATE FUNCTION f() ...\n",
        );
        assert_eq!(
            v.iter().map(|x| (x.0.as_str(), x.3)).collect::<Vec<_>>(),
            [
                ("table users", Kind::Type),
                ("view v", Kind::Type),
                ("function f", Kind::Function)
            ]
        );
        assert!(run("JSON", "# not an outline\n").is_empty());
    }

    #[test]
    fn long_lines_and_scan_limit_are_respected_and_current_index_is_binary_searched() {
        let long = format!("# {}", "x".repeat(3000));
        assert!(run("Markdown", &long).is_empty());
        let items = extract("Markdown", (1..=10).map(|i| format!("# h{i}")), 3);
        assert_eq!(items.len(), 3);
        let items = extract("Markdown", ["# a", "x", "# b", "y"].map(String::from), 100);
        let lines: Vec<usize> = items.iter().map(|i| i.line).collect();
        assert_eq!(current_index(&lines, 1), Some(0));
        assert_eq!(current_index(&lines, 2), Some(0));
        assert_eq!(current_index(&lines, 4), Some(1));
        assert_eq!(current_index(&[], 1), None);
    }
}
