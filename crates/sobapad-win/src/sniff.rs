//! 本文の内容から言語を推定する(ファイル名のない新規文書用)。
//! 方針: 迷うときは None(テキスト)のままにする。普通のメモをコード扱いするより、見逃すほうを選ぶ。

use crate::syntax::Lang;

/// これより短い本文は判定しない(目印が足りない)
const MIN_CHARS: usize = 12;

fn count(lines: &[&str], f: impl Fn(&str) -> bool) -> usize {
    lines.iter().filter(|l| f(l)).count()
}

/// 本文(先頭の一部)から言語を推定する
pub fn sniff(text: &str) -> Option<Lang> {
    let trimmed = text.trim();
    if trimmed.chars().count() < MIN_CHARS {
        return None;
    }
    let lines: Vec<&str> = text.lines().take(200).map(str::trim_start).collect();
    let first = lines.iter().find(|l| !l.is_empty()).copied().unwrap_or("");
    let lower_first = first.to_lowercase();
    let non_empty = lines.iter().filter(|l| !l.is_empty()).count();

    // 1. 先頭の目印
    if let Some(rest) = first.strip_prefix("#!") {
        let r = rest.to_lowercase();
        if r.contains("python") {
            return Some(Lang::Python);
        }
        if r.contains("node") || r.contains("deno") {
            return Some(Lang::JavaScript);
        }
        if ["/sh", "bash", "zsh", " sh", "ksh"]
            .iter()
            .any(|k| r.contains(k) || r.ends_with(k))
        {
            return Some(Lang::Bash);
        }
        return None;
    }
    if lower_first.starts_with("<?xml") {
        return Some(Lang::Xml);
    }
    if lower_first.starts_with("<!doctype html") || lower_first.starts_with("<html") {
        return Some(Lang::Html);
    }
    // JSON: 実際に読めるものだけ
    if (trimmed.starts_with('{') && trimmed.ends_with('}')
        || trimmed.starts_with('[') && trimmed.ends_with(']'))
        && serde_json::from_str::<serde_json::Value>(trimmed)
            .is_ok_and(|v| v.is_object() || v.is_array())
        && (trimmed.contains(':') || trimmed.contains(','))
    {
        return Some(Lang::Json);
    }
    if non_empty < 2 {
        return None;
    }

    // 2. タグで囲まれた文書(HTML / XML)
    let closers = count(&lines, |l| l.contains("</"));
    if first.starts_with('<') && closers >= 2 {
        let html = count(&lines, |l| {
            let l = l.to_lowercase();
            [
                "<div", "<p>", "<p ", "<body", "<head", "<span", "<a ", "<ul", "<li", "<br", "<h1",
            ]
            .iter()
            .any(|t| l.contains(t))
        });
        return Some(if html >= 1 { Lang::Html } else { Lang::Xml });
    }

    // PowerShell・シェル(特有の書き方が複数あるとき)
    const VERBS: [&str; 18] = [
        "Get", "Set", "New", "Write", "Remove", "Start", "Stop", "Add", "Test", "Invoke", "Out",
        "Select", "Where", "Import", "Export", "Copy", "Move", "Join",
    ];
    let ps = count(&lines, |l| {
        (l.starts_with('$') && l.contains(" = "))
            || l.split(|c: char| !c.is_alphanumeric() && c != '-')
                .any(|w| {
                    w.split_once('-').is_some_and(|(v, n)| {
                        VERBS.contains(&v) && n.chars().next().is_some_and(char::is_uppercase)
                    })
                })
            || l.starts_with("param(")
            || l.contains("-ErrorAction")
            || l.starts_with("[void]")
    });
    if ps >= 2 {
        return Some(Lang::PowerShell);
    }
    let shell = count(&lines, |l| {
        l.starts_with("echo ")
            || l == "fi"
            || l == "done"
            || l == "then"
            || l == "esac"
            || l.starts_with("if [")
            || l.starts_with("set -e")
            || (l.starts_with("export ") && l.contains('='))
            || l.contains("$(")
    });
    if shell >= 2 {
        return Some(Lang::Bash);
    }

    // 3. プログラミング言語(特有の書き方の数で決める)
    let rust = count(&lines, |l| {
        l.starts_with("fn ")
            || l.starts_with("pub fn ")
            || l.starts_with("use std::")
            || l.starts_with("let mut ")
            || l.starts_with("impl ")
            || l.starts_with("#[derive")
            || l.starts_with("pub struct ")
            || l.contains("println!(")
            || l.contains("::new(")
    });
    let python = count(&lines, |l| {
        (l.starts_with("def ") && l.trim_end().ends_with(':'))
            || (l.starts_with("class ") && l.trim_end().ends_with(':'))
            || l.starts_with("elif ")
            || l.starts_with("if __name__")
            || l.starts_with("from ") && l.contains(" import ")
            || l.starts_with("import ")
                && !l.contains(" from ")
                && !l.contains('{')
                && !l.contains(';')
            || l.starts_with("print(")
    });
    let js = count(&lines, |l| {
        l.starts_with("const ")
            || l.starts_with("function ")
            || l.starts_with("export ")
            || l.contains("=> {")
            || l.contains("=> ")
            || l.contains("console.log(")
            || l.contains("require(")
            || (l.starts_with("import ") && (l.contains(" from ") || l.contains('{')))
            || l.starts_with("let ") && l.ends_with(';')
            || l.starts_with("var ")
    });
    let ts = count(&lines, |l| {
        l.starts_with("interface ")
            || l.starts_with("type ") && l.contains(" = ")
            || l.contains(": string")
            || l.contains(": number")
            || l.contains(": boolean")
            || l.contains("<T>")
    });
    let arduino = count(&lines, |l| {
        l.contains("void setup(")
            || l.contains("void loop(")
            || l.contains("pinMode(")
            || l.contains("digitalWrite(")
            || l.contains("digitalRead(")
            || l.contains("analogRead(")
            || l.contains("analogWrite(")
            || l.contains("Serial.begin(")
    });
    if arduino >= 2 {
        return Some(Lang::Arduino);
    }
    let cpp = count(&lines, |l| {
        l.starts_with("#include")
            || l.starts_with("int main(")
            || l.starts_with("using namespace")
            || l.contains("std::")
            || l.contains("printf(")
            || l.starts_with("template<")
            || l.starts_with("#define ")
    });
    let mut best: Vec<(usize, Lang)> = vec![
        (rust, Lang::Rust),
        (python, Lang::Python),
        (cpp, Lang::Cpp),
        (
            js + ts,
            if ts >= 1 {
                Lang::TypeScript
            } else {
                Lang::JavaScript
            },
        ),
    ];
    best.sort_by_key(|(n, _)| std::cmp::Reverse(*n));
    if best[0].0 >= 2 && best[0].0 > best[1].0 {
        return Some(best[0].1);
    }

    // 4. CSS / SQL
    let css_props = count(&lines, |l| {
        let t = l.trim_end();
        t.ends_with(';')
            && t.split_once(':').is_some_and(|(k, _)| {
                !k.is_empty() && k.chars().all(|c| c.is_ascii_lowercase() || c == '-')
            })
    });
    let css_open = count(&lines, |l| {
        let t = l.trim_end();
        t.ends_with('{')
            && (t.starts_with('.')
                || t.starts_with('#')
                || t.starts_with('@')
                || t.starts_with("body")
                || t.chars().next().is_some_and(|c| c.is_ascii_alphabetic()))
    });
    if css_open >= 1 && css_props >= 2 {
        return Some(Lang::Css);
    }
    let low: Vec<String> = lines.iter().map(|l| l.to_lowercase()).collect();
    let sql = |f: &dyn Fn(&str) -> bool| low.iter().filter(|l| f(l)).count();
    let has_select = sql(&|l| l.starts_with("select ")) >= 1
        && sql(&|l| l.starts_with("from ") || l.contains(" from ")) >= 1;
    let has_ddl = sql(&|l| {
        l.starts_with("create table")
            || l.starts_with("insert into")
            || l.starts_with("alter table")
            || l.starts_with("drop table")
    }) >= 1;
    if has_select || has_ddl {
        return Some(Lang::Sql);
    }

    // 5. 設定ファイル・マークアップ
    let toml_section = count(&lines, |l| {
        l.starts_with('[') && l.trim_end().ends_with(']') && !l.contains(' ') && l.len() > 2
    });
    let toml_kv = count(&lines, |l| {
        l.split_once(" = ").is_some_and(|(k, _)| {
            !k.is_empty()
                && k.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
        })
    });
    if (toml_section >= 1 && toml_kv >= 1) || toml_kv >= 3 {
        return Some(Lang::Toml);
    }
    let yaml_kv = count(&lines, |l| {
        let l = l.strip_prefix("- ").unwrap_or(l);
        l.split_once(':').is_some_and(|(k, v)| {
            !k.is_empty()
                && k.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
                && (v.is_empty() || v.starts_with(' '))
        })
    });
    let braces = count(&lines, |l| l.contains('{') || l.contains(';'));
    let opens = count(&lines, |l| l.ends_with(':') && !l.contains(' '));
    let dashes = count(&lines, |l| l.starts_with("- "));
    if braces == 0
        && ((first == "---" && yaml_kv >= 2)
            || yaml_kv >= 4
            || (yaml_kv >= 3 && opens >= 1 && dashes >= 1))
    {
        return Some(Lang::Yaml);
    }
    // 見出しは、前後が空行(または先頭・末尾)のものだけ数える(コードの「# コメント」を見出しと取り違えない)
    let heads = (0..lines.len())
        .filter(|&i| {
            let l = lines[i];
            let n = l.chars().take_while(|c| *c == '#').count();
            (1..=6).contains(&n)
                && l.chars().nth(n) == Some(' ')
                && (i == 0 || lines[i - 1].is_empty())
                && lines.get(i + 1).is_none_or(|x| x.is_empty())
        })
        .count();
    let fences = count(&lines, |l| l.starts_with("```"));
    let links = count(&lines, |l| l.contains("](") && l.contains('['));
    let lists = count(&lines, |l| {
        l.starts_with("- ") || l.starts_with("* ") || l.starts_with("+ ")
    });
    let score = heads * 2 + fences * 3 + links * 2 + usize::from(lists >= 2);
    if (heads >= 1 || fences >= 1) && score >= 3 {
        return Some(Lang::Markdown);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_common_languages() {
        let cases: &[(&str, Option<Lang>)] = &[
            ("#!/usr/bin/env python3\nprint('x')\n", Some(Lang::Python)),
            ("{\"a\": 1, \"b\": [1, 2]}", Some(Lang::Json)),
            ("<?xml version=\"1.0\"?>\n<a><b/></a>\n", Some(Lang::Xml)),
            ("<!DOCTYPE html>\n<html></html>\n", Some(Lang::Html)),
            ("<ul>\n<li>a</li>\n<li>b</li>\n</ul>\n", Some(Lang::Html)),
            (
                "use std::io;\nfn main() {\n    let mut x = 1;\n}\n",
                Some(Lang::Rust),
            ),
            ("import os\ndef f(x):\n    return x\n", Some(Lang::Python)),
            (
                "#include <stdio.h>\nint main(void) {\n  printf(\"a\");\n}\n",
                Some(Lang::Cpp),
            ),
            (
                "void setup() {\n  pinMode(LED_BUILTIN, OUTPUT);\n}\nvoid loop() {\n  digitalWrite(LED_BUILTIN, HIGH);\n}\n",
                Some(Lang::Arduino),
            ),
            (
                "const a = 1;\nfunction f() {\n  console.log(a);\n}\n",
                Some(Lang::JavaScript),
            ),
            (
                "interface A { x: number }\nconst a: string = 'x';\n",
                Some(Lang::TypeScript),
            ),
            ("body {\n  color: red;\n  margin: 0;\n}\n", Some(Lang::Css)),
            (
                "SELECT id, name\nFROM users\nWHERE id = 1;\n",
                Some(Lang::Sql),
            ),
            (
                "[package]\nname = \"x\"\nversion = \"1\"\n",
                Some(Lang::Toml),
            ),
            (
                "name: x\nversion: 1\nitems:\n  - a\n  - b\n",
                Some(Lang::Yaml),
            ),
            (
                "#!/bin/bash\n# build\necho start\nmake\nif [ -f a ]; then\n  echo ok\nfi\n",
                Some(Lang::Bash),
            ),
            (
                "echo start\nmake\nif [ -f a ]; then\n  echo ok\nfi\n",
                Some(Lang::Bash),
            ),
            (
                "# Title\n\n- a\n- b\n\nsome [link](http://x)\n",
                Some(Lang::Markdown),
            ),
        ];
        for (text, want) in cases {
            assert_eq!(sniff(text), *want, "{text:?}");
        }
    }

    #[test]
    fn plain_notes_stay_plain() {
        for text in [
            "買い物メモ\n牛乳\n卵\nパン\n",
            "今日は会議があった。\n明日の予定を考える。\n",
            "Note: call back\nTodo: buy milk\n",
            "- 牛乳\n- 卵\n- パン\n",
            "# 今日のメモ\nとくに何もなし\n",
            "hello world",
            "short",
            "",
            "田中: おはよう\n佐藤: こんにちは\n",
        ] {
            assert_eq!(sniff(text), None, "{text:?}");
        }
    }
}
