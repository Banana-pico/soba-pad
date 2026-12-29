//! ユーザー定義の軽量シンタックスハイライト(`<data_dir>/languages/*.json`)。
//!
//! 2 種類の定義を同じ JSON 形式で扱える:
//! 1. 継承型(`base` を指定): 組み込み 16 言語の tree-sitter 文法を流用し、拡張子や追加語彙を上乗せする。
//! 2. 新規言語型(`base` なし): 構文木を持たず、画面に見えている行だけを O(行長) で 1 パス走査する。
//!
//! `languages/` フォルダが空のときは起動・描画ともオーバーヘッドはほぼゼロ。

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use ropey::Rope;
use serde_json::Value;

use crate::syntax::{Group, Lang};

const MAX_FILE_BYTES: u64 = 256 * 1024;
const MAX_USER_LANGS: usize = 64;

/// コンパイル済みのユーザー言語定義(`Arc` で全タブ共有)
#[derive(Debug)]
pub struct UserLang {
    pub name: String,
    pub extensions: Vec<String>,
    pub base: Option<Lang>,
    pub line_comment: Option<String>,
    quotes: Vec<char>,
    numbers: bool,
    case_insensitive: bool,
    keywords: HashSet<String>,
    types: HashSet<String>,
    constants: HashSet<String>,
    functions: HashSet<String>,
}

impl UserLang {
    /// 名前を付けて保存するときの既定拡張子(ドットなし)
    pub fn extension(&self) -> Option<&str> {
        self.extensions.first().map(String::as_str)
    }

    fn from_json(text: &str) -> Result<Self, String> {
        let v: Value = serde_json::from_str(text).map_err(|e| format!("JSON 構文エラー({e})"))?;
        let obj = v
            .as_object()
            .ok_or_else(|| "ルートは JSON オブジェクト({ ... })にしてください".to_string())?;
        let str_field = |k: &str| obj.get(k).and_then(Value::as_str).map(str::trim);
        let str_list = |k: &str| -> Vec<String> {
            obj.get(k)
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect()
                })
                .unwrap_or_default()
        };
        let name = str_field("name").unwrap_or("").to_string();
        if name.is_empty() {
            return Err("name が空です".into());
        }
        let extensions: Vec<String> = str_list("extensions")
            .into_iter()
            .map(|e| e.trim_start_matches('.').to_ascii_lowercase())
            .filter(|e| !e.is_empty())
            .collect();
        let base = match str_field("base").filter(|s| !s.is_empty()) {
            Some(b) => Some(
                parse_base_lang(b)
                    .ok_or_else(|| format!("base \"{b}\" は未知の組み込み言語です"))?,
            ),
            None => None,
        };
        let line_comment = str_field("lineComment")
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let quotes = match obj.get("strings").and_then(Value::as_array) {
            Some(arr) => arr
                .iter()
                .filter_map(Value::as_str)
                .filter_map(|s| s.chars().next())
                .collect::<Vec<_>>(),
            None => vec!['"', '\''],
        };
        let numbers = obj.get("numbers").and_then(Value::as_bool).unwrap_or(true);
        let ci = obj
            .get("caseInsensitive")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let norm = |k: &str| -> HashSet<String> {
            str_list(k)
                .into_iter()
                .map(|s| if ci { s.to_ascii_lowercase() } else { s })
                .collect()
        };
        Ok(Self {
            name,
            extensions,
            base,
            line_comment,
            quotes,
            numbers,
            case_insensitive: ci,
            keywords: norm("keywords"),
            types: norm("types"),
            constants: norm("constants"),
            functions: norm("functions"),
        })
    }

    fn has_extra_words(&self) -> bool {
        !self.keywords.is_empty()
            || !self.types.is_empty()
            || !self.constants.is_empty()
            || !self.functions.is_empty()
    }

    fn classify_word(&self, word: &str) -> Option<Group> {
        let key_owned;
        let key = if self.case_insensitive {
            key_owned = word.to_ascii_lowercase();
            key_owned.as_str()
        } else {
            word
        };
        if self.keywords.contains(key) {
            Some(Group::Keyword)
        } else if self.types.contains(key) {
            Some(Group::Type)
        } else if self.constants.contains(key) {
            Some(Group::Number)
        } else if self.functions.contains(key) {
            Some(Group::Function)
        } else {
            None
        }
    }

    /// 新規言語モード(`base` なし): 可視範囲の行だけを 1 パス走査して色分けを返す
    pub fn scan_highlights(
        &self,
        rope: &Rope,
        start: usize,
        end: usize,
    ) -> Vec<(usize, usize, Group)> {
        let total = rope.len_chars();
        let end = end.min(total);
        let start = start.min(end);
        if start >= end {
            return Vec::new();
        }
        let first_line = rope.char_to_line(start);
        let last_line = rope.char_to_line(end.saturating_sub(1));
        let mut out = Vec::new();
        for line_idx in first_line..=last_line {
            let ls = rope.line_to_char(line_idx);
            let line_str: String = rope.line(line_idx).chars().collect();
            self.scan_line(&line_str, ls, start, end, &mut out);
        }
        out
    }

    fn scan_line(
        &self,
        line: &str,
        line_start_char: usize,
        vis_start: usize,
        vis_end: usize,
        out: &mut Vec<(usize, usize, Group)>,
    ) {
        let chars: Vec<(usize, char)> = line.char_indices().collect();
        let n = chars.len();
        let mut i = 0;
        let comment = self.line_comment.as_deref();
        while i < n {
            let (byte_pos, c) = chars[i];
            if matches!(c, '\n' | '\r') {
                break;
            }
            // 1. 行コメント
            if let Some(cm) = comment
                && line[byte_pos..].starts_with(cm)
            {
                let mut end_i = n;
                while end_i > i && matches!(chars[end_i - 1].1, '\n' | '\r') {
                    end_i -= 1;
                }
                push_clipped(
                    out,
                    line_start_char + i,
                    line_start_char + end_i,
                    vis_start,
                    vis_end,
                    Group::Comment,
                );
                break;
            }
            // 2. 文字列リテラル
            if self.quotes.contains(&c) {
                let q = c;
                let s0 = i;
                i += 1;
                while i < n && !matches!(chars[i].1, '\n' | '\r') {
                    if chars[i].1 == '\\' && i + 1 < n {
                        i += 2;
                        continue;
                    }
                    if chars[i].1 == q {
                        i += 1;
                        break;
                    }
                    i += 1;
                }
                push_clipped(
                    out,
                    line_start_char + s0,
                    line_start_char + i,
                    vis_start,
                    vis_end,
                    Group::String,
                );
                continue;
            }
            // 3. 数値リテラル(識別子の途中を除く)
            if self.numbers && c.is_ascii_digit() && (i == 0 || !is_ident_char(chars[i - 1].1)) {
                let s0 = i;
                i += 1;
                if c == '0' && i < n && matches!(chars[i].1, 'x' | 'X' | 'b' | 'B' | 'o' | 'O') {
                    i += 1;
                    while i < n && (chars[i].1.is_ascii_hexdigit() || chars[i].1 == '_') {
                        i += 1;
                    }
                } else {
                    while i < n
                        && (chars[i].1.is_ascii_digit()
                            || chars[i].1 == '_'
                            || (chars[i].1 == '.' && i + 1 < n && chars[i + 1].1.is_ascii_digit()))
                    {
                        i += 1;
                    }
                }
                push_clipped(
                    out,
                    line_start_char + s0,
                    line_start_char + i,
                    vis_start,
                    vis_end,
                    Group::Number,
                );
                continue;
            }
            // 4. 識別子 → 語彙リスト判定
            if is_ident_start(c) {
                let s0 = i;
                let b0 = byte_pos;
                i += 1;
                while i < n && is_ident_char(chars[i].1) {
                    i += 1;
                }
                let b1 = if i < n { chars[i].0 } else { line.len() };
                if let Some(g) = self.classify_word(&line[b0..b1]) {
                    push_clipped(
                        out,
                        line_start_char + s0,
                        line_start_char + i,
                        vis_start,
                        vis_end,
                        g,
                    );
                }
                continue;
            }
            i += 1;
        }
    }

    /// 継承モード(`base` あり): 既存の tree-sitter ハイライトのコメント・文字列を避けて追加語彙を上乗せする
    pub fn overlay_words(
        &self,
        rope: &Rope,
        start: usize,
        end: usize,
        base_spans: &[(usize, usize, Group)],
    ) -> Vec<(usize, usize, Group)> {
        if !self.has_extra_words() {
            return Vec::new();
        }
        let total = rope.len_chars();
        let end = end.min(total);
        let start = start.min(end);
        if start >= end {
            return Vec::new();
        }
        let blocked: Vec<(usize, usize)> = base_spans
            .iter()
            .filter(|(_, _, g)| matches!(g, Group::Comment | Group::String))
            .map(|(a, b, _)| (*a, *b))
            .collect();
        let is_blocked = |a: usize, b: usize| blocked.iter().any(|(ba, bb)| a < *bb && b > *ba);
        let first_line = rope.char_to_line(start);
        let last_line = rope.char_to_line(end.saturating_sub(1));
        let mut out = Vec::new();
        for line_idx in first_line..=last_line {
            let ls = rope.line_to_char(line_idx);
            let line_str: String = rope.line(line_idx).chars().collect();
            let chars: Vec<(usize, char)> = line_str.char_indices().collect();
            let n = chars.len();
            let mut i = 0;
            while i < n {
                if is_ident_start(chars[i].1) {
                    let s0 = i;
                    let b0 = chars[i].0;
                    i += 1;
                    while i < n && is_ident_char(chars[i].1) {
                        i += 1;
                    }
                    let b1 = if i < n { chars[i].0 } else { line_str.len() };
                    let (ca, cb) = (ls + s0, ls + i);
                    if !is_blocked(ca, cb)
                        && let Some(g) = self.classify_word(&line_str[b0..b1])
                    {
                        push_clipped(&mut out, ca, cb, start, end, g);
                    }
                } else {
                    i += 1;
                }
            }
        }
        out
    }
}

fn is_ident_start(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn push_clipped(
    out: &mut Vec<(usize, usize, Group)>,
    a: usize,
    b: usize,
    vis_start: usize,
    vis_end: usize,
    g: Group,
) {
    let ca = a.max(vis_start);
    let cb = b.min(vis_end);
    if ca < cb {
        out.push((ca, cb, g));
    }
}

/// JSON の `base` 文字列から組み込み言語を引く
pub fn parse_base_lang(s: &str) -> Option<Lang> {
    Some(match s.trim().to_ascii_lowercase().as_str() {
        "javascript" | "js" => Lang::JavaScript,
        "typescript" | "ts" => Lang::TypeScript,
        "tsx" => Lang::Tsx,
        "python" | "py" => Lang::Python,
        "rust" | "rs" => Lang::Rust,
        "cpp" | "c++" | "c/c++" | "c" => Lang::Cpp,
        "arduino" | "ino" => Lang::Arduino,
        "html" => Lang::Html,
        "css" => Lang::Css,
        "json" => Lang::Json,
        "markdown" | "md" => Lang::Markdown,
        "xml" => Lang::Xml,
        "sql" => Lang::Sql,
        "yaml" | "yml" => Lang::Yaml,
        "toml" => Lang::Toml,
        "powershell" | "ps1" => Lang::PowerShell,
        "bash" | "sh" | "shell" => Lang::Bash,
        _ => return None,
    })
}

/// `<data_dir>/languages` のパス
pub fn languages_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("languages")
}

/// 指定パスが `<data_dir>/languages/*.json` に該当するか
pub fn is_user_lang_file(data_dir: &Path, path: &Path) -> bool {
    let dir = languages_dir(data_dir);
    let ext_ok = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("json"));
    ext_ok && path.parent().is_some_and(|p| p == dir)
}

static REGISTRY: RwLock<Vec<Arc<UserLang>>> = RwLock::new(Vec::new());

/// `<data_dir>/languages/*.json` を読み込んでレジストリを更新する。`(件数, エラー一覧)` を返す。
pub fn reload(data_dir: &Path) -> (usize, Vec<String>) {
    let dir = languages_dir(data_dir);
    let mut loaded = Vec::new();
    let mut errors = Vec::new();
    if let Ok(entries) = fs::read_dir(&dir) {
        let mut paths: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case("json"))
            })
            .collect();
        paths.sort();
        for p in paths.into_iter().take(MAX_USER_LANGS) {
            let fname = p
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let Ok(meta) = fs::metadata(&p) else {
                continue;
            };
            if meta.len() > MAX_FILE_BYTES {
                errors.push(format!("{fname}: ファイルが大きすぎます(上限 256KB)"));
                continue;
            }
            match fs::read_to_string(&p) {
                Ok(text) => match UserLang::from_json(&text) {
                    Ok(ul) => loaded.push(Arc::new(ul)),
                    Err(e) => errors.push(format!("{fname}: {e}")),
                },
                Err(e) => errors.push(format!("{fname}: 読み込み失敗({e})")),
            }
        }
    }
    let count = loaded.len();
    if let Ok(mut guard) = REGISTRY.write() {
        *guard = loaded;
    }
    (count, errors)
}

/// 登録されているユーザー言語一覧
pub fn list() -> Vec<Arc<UserLang>> {
    REGISTRY.read().map(|g| g.clone()).unwrap_or_default()
}

/// 拡張子から一致するユーザー言語を返す
pub fn find_by_path(path: Option<&Path>) -> Option<Arc<UserLang>> {
    let ext = path?.extension()?.to_string_lossy().to_ascii_lowercase();
    let guard = REGISTRY.read().ok()?;
    guard
        .iter()
        .find(|u| u.extensions.iter().any(|e| e == &ext))
        .cloned()
}

/// 名前から一致するユーザー言語を返す
pub fn find_by_name(name: &str) -> Option<Arc<UserLang>> {
    let guard = REGISTRY.read().ok()?;
    guard.iter().find(|u| u.name == name).cloned()
}

/// `languages` フォルダ・使い方ガイド・サンプル雛形を用意し、ガイドファイルのパスを返す
pub fn ensure_guide_and_samples(data_dir: &Path) -> std::io::Result<PathBuf> {
    let dir = languages_dir(data_dir);
    fs::create_dir_all(&dir)?;
    let guide = dir.join("_使い方.txt");
    if !guide.exists() {
        fs::write(&guide, GUIDE_TEXT)?;
    }
    let s1 = dir.join("_sample-ini.json.example");
    if !s1.exists() {
        fs::write(&s1, SAMPLE_INI)?;
    }
    let s2 = dir.join("_sample-cpp-ext.json.example");
    if !s2.exists() {
        fs::write(&s2, SAMPLE_CPP_EXT)?;
    }
    Ok(guide)
}

const GUIDE_TEXT: &str = "\
============================================================
  SobaPad ユーザー言語ルール（シンタックスハイライト）の使い方
============================================================

このフォルダに「○○.json」ファイルを置くだけで、
新しい言語や拡張子の色分けルールを追加できます。
SobaPad でこのフォルダ内の .json を保存(Ctrl+S)すると、
再起動なしで即座に全タブへ反映されます。

※ 同梱の .json.example ファイルはサンプルです。
   末尾の「.example」を消して「.json」にすると有効になります。

------------------------------------------------------------
パターン1: 既存の言語を拡張する（base を指定）
------------------------------------------------------------
C/C++ や Arduino などの組み込み文法をそのまま使い、
新しい拡張子や追加キーワードだけを足せます。

例: _sample-cpp-ext.json.example
{
  \"name\": \"C++ Extended\",
  \"base\": \"cpp\",
  \"extensions\": [\"hxx\", \"inl\", \"tpp\"],
  \"constants\": [\"MY_CUSTOM_FLAG\"],
  \"types\": [\"MyHandle\"]
}

[base に指定できる組み込み言語]
  javascript, typescript, tsx, python, rust, cpp, arduino,
  html, css, json, markdown, xml, sql, yaml, toml,
  powershell, bash

------------------------------------------------------------
パターン2: 完全新規の言語を定義する（base を省略）
------------------------------------------------------------
組み込みにない言語（INI, Lua, G-code, 独自ログ等）を
超軽量なスキャナで色分けします。

例: _sample-ini.json.example
{
  \"name\": \"INI / Config\",
  \"extensions\": [\"ini\", \"cfg\", \"conf\"],
  \"lineComment\": \";\",
  \"strings\": [\"\\\"\", \"'\"],
  \"numbers\": true,
  \"caseInsensitive\": true,
  \"keywords\": [\"true\", \"false\", \"yes\", \"no\", \"on\", \"off\"],
  \"types\": [],
  \"constants\": [],
  \"functions\": []
}

------------------------------------------------------------
各項目の意味（name 以外はすべて省略可能）
------------------------------------------------------------
  name            : ステータスバーや言語メニューに表示する名前(必須)
  extensions      : 対応する拡張子の配列(ドット有無どちらでもOK)
  base            : 継承する組み込み言語(省略すると新規言語モード)
  lineComment     : 行コメント記号(例: \"//\", \"#\", \"--\", \";\")
                    ※ Ctrl+/ のコメント切替にも使われます
  strings         : 文字列の引用符(省略時は [\"\\\"\", \"'\"])
  numbers         : 数値を色分けするか(true / false、省略時 true)
  caseInsensitive : 単語の大文字・小文字を区別しないか(省略時 false)
  keywords        : キーワード色で塗る単語リスト
  types           : 型色で塗る単語リスト
  constants       : 定数(数値)色で塗る単語リスト
  functions       : 関数色で塗る単語リスト
";

const SAMPLE_INI: &str = r#"{
  "name": "INI / Config",
  "extensions": ["ini", "cfg", "conf"],
  "lineComment": ";",
  "strings": ["\"", "'"],
  "numbers": true,
  "caseInsensitive": true,
  "keywords": ["true", "false", "yes", "no", "on", "off"],
  "types": [],
  "constants": [],
  "functions": []
}
"#;

const SAMPLE_CPP_EXT: &str = r#"{
  "name": "C++ Extended",
  "base": "cpp",
  "extensions": ["hxx", "inl", "tpp"],
  "constants": ["MY_CUSTOM_FLAG"],
  "types": ["MyHandle"]
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_language_scans_comments_strings_numbers_and_words() {
        let ul = UserLang::from_json(
            r#"{
                "name": "Lua",
                "extensions": [".lua"],
                "lineComment": "--",
                "keywords": ["local", "return"],
                "types": ["table"],
                "constants": ["TRUE"],
                "functions": ["print"]
            }"#,
        )
        .unwrap();
        assert_eq!(ul.extensions, vec!["lua"]);
        let src = "local x = 42 -- comment local\nprint(\"hi\", TRUE)\n";
        let rope = Rope::from_str(src);
        let spans = ul.scan_highlights(&rope, 0, rope.len_chars());
        let has = |word: &str, g: Group| {
            spans
                .iter()
                .any(|(a, b, grp)| *grp == g && rope.slice(*a..*b) == word)
        };
        assert!(has("local", Group::Keyword), "{spans:?}");
        assert!(has("42", Group::Number), "{spans:?}");
        assert!(has("-- comment local", Group::Comment), "{spans:?}");
        assert!(has("print", Group::Function), "{spans:?}");
        assert!(has("\"hi\"", Group::String), "{spans:?}");
        assert!(has("TRUE", Group::Number), "{spans:?}");
        // コメント内の local は Keyword にならないこと
        assert_eq!(
            spans
                .iter()
                .filter(|(_, _, g)| *g == Group::Keyword)
                .count(),
            1
        );
    }

    #[test]
    fn overlay_words_skips_comments_and_strings() {
        let ul = UserLang::from_json(
            r#"{
                "name": "C++ Custom",
                "base": "cpp",
                "extensions": ["hxx"],
                "constants": ["MY_FLAG"]
            }"#,
        )
        .unwrap();
        assert_eq!(ul.base, Some(Lang::Cpp));
        let src = "int x = MY_FLAG; // MY_FLAG\n";
        let rope = Rope::from_str(src);
        let comment_start = src.find("//").unwrap();
        let base_spans = vec![(comment_start, src.len() - 1, Group::Comment)];
        let extra = ul.overlay_words(&rope, 0, rope.len_chars(), &base_spans);
        assert_eq!(extra.len(), 1);
        assert_eq!(rope.slice(extra[0].0..extra[0].1), "MY_FLAG");
        assert_eq!(extra[0].2, Group::Number);
    }

    #[test]
    fn reload_and_guide_generation_work() {
        let tmp =
            std::env::temp_dir().join(format!("sobapad-userlang-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let guide = ensure_guide_and_samples(&tmp).unwrap();
        assert!(guide.exists());
        // .example だけなので読み込み件数は 0
        let (n0, errs0) = reload(&tmp);
        assert_eq!(n0, 0);
        assert!(errs0.is_empty());
        // .json を置くと読み込まれる
        fs::write(languages_dir(&tmp).join("ini.json"), SAMPLE_INI).unwrap();
        let (n1, errs1) = reload(&tmp);
        assert_eq!(n1, 1);
        assert!(errs1.is_empty());
        assert!(find_by_path(Some(Path::new("app.ini"))).is_some());
        let _ = fs::remove_dir_all(&tmp);
    }
}
