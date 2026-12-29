//! JSON / XML の整形(Pretty Print)と圧縮(Minify)。
//! 選択範囲があればその範囲、なければ文書全体を対象とし、1 回の Undo で元に戻せる。

use crate::app::App;

/// JSON を指定のインデント文字列で整形する
pub fn format_json(input: &str, indent: &str) -> Result<String, String> {
    let v: serde_json::Value =
        serde_json::from_str(input).map_err(|e| format!("JSON の構文エラー: {e}"))?;
    let pretty =
        serde_json::to_string_pretty(&v).map_err(|e| format!("JSON の書き出しエラー: {e}"))?;
    if indent == "  " {
        return Ok(pretty);
    }
    let out = pretty
        .lines()
        .map(|line| {
            let spaces = line.bytes().take_while(|&b| b == b' ').count();
            let levels = spaces / 2;
            format!("{}{}", indent.repeat(levels), &line[levels * 2..])
        })
        .collect::<Vec<_>>()
        .join("\n");
    Ok(out)
}

/// JSON を 1 行へ圧縮する
pub fn minify_json(input: &str) -> Result<String, String> {
    let v: serde_json::Value =
        serde_json::from_str(input).map_err(|e| format!("JSON の構文エラー: {e}"))?;
    serde_json::to_string(&v).map_err(|e| format!("JSON の書き出しエラー: {e}"))
}

#[derive(Debug, PartialEq, Eq)]
enum XmlTok<'a> {
    Open(&'a str),
    Close(&'a str),
    SelfClose(&'a str),
    Special(&'a str), // <?...?>, <!--...-->, <![CDATA[...]]>, <!...>
    Text(&'a str),
}

fn tokenize_xml(input: &str) -> Vec<XmlTok<'_>> {
    let mut out = Vec::new();
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    while i < len {
        if bytes[i] == b'<' {
            let rest = &input[i..];
            if rest.starts_with("<!--") {
                let end = rest.find("-->").map(|k| i + k + 3).unwrap_or(len);
                out.push(XmlTok::Special(&input[i..end]));
                i = end;
            } else if rest.starts_with("<![CDATA[") {
                let end = rest.find("]]>").map(|k| i + k + 3).unwrap_or(len);
                out.push(XmlTok::Special(&input[i..end]));
                i = end;
            } else if rest.starts_with("<?") {
                let end = rest.find("?>").map(|k| i + k + 2).unwrap_or(len);
                out.push(XmlTok::Special(&input[i..end]));
                i = end;
            } else if rest.starts_with("<!") {
                let end = rest.find('>').map(|k| i + k + 1).unwrap_or(len);
                out.push(XmlTok::Special(&input[i..end]));
                i = end;
            } else {
                // クォート内の '>' を飛ばしてタグ終端を探す
                let mut j = i + 1;
                let mut quote: Option<u8> = None;
                while j < len {
                    let b = bytes[j];
                    if let Some(q) = quote {
                        if b == q {
                            quote = None;
                        }
                    } else if b == b'"' || b == b'\'' {
                        quote = Some(b);
                    } else if b == b'>' {
                        j += 1;
                        break;
                    }
                    j += 1;
                }
                let tag = &input[i..j];
                if tag.starts_with("</") {
                    out.push(XmlTok::Close(tag));
                } else if tag.ends_with("/>") {
                    out.push(XmlTok::SelfClose(tag));
                } else {
                    out.push(XmlTok::Open(tag));
                }
                i = j;
            }
        } else {
            let start = i;
            while i < len && bytes[i] != b'<' {
                i += 1;
            }
            out.push(XmlTok::Text(&input[start..i]));
        }
    }
    out
}

/// XML を指定のインデント文字列で整形する
pub fn format_xml(input: &str, indent: &str) -> Result<String, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() || !trimmed.contains('<') {
        return Err("XML タグが見つかりません".into());
    }
    let toks: Vec<XmlTok<'_>> = tokenize_xml(trimmed)
        .into_iter()
        .filter(|t| !matches!(t, XmlTok::Text(s) if s.trim().is_empty()))
        .collect();
    let mut lines: Vec<String> = Vec::new();
    let mut depth = 0usize;
    let mut i = 0;
    while i < toks.len() {
        match toks[i] {
            XmlTok::Open(open) => {
                // <tag>短いテキスト</tag> は 1 行にまとめる
                if i + 2 < toks.len()
                    && let (XmlTok::Text(txt), XmlTok::Close(close)) = (&toks[i + 1], &toks[i + 2])
                    && !txt.contains('\n')
                    && txt.trim().len() <= 120
                {
                    lines.push(format!(
                        "{}{open}{}{close}",
                        indent.repeat(depth),
                        txt.trim()
                    ));
                    i += 3;
                    continue;
                }
                lines.push(format!("{}{open}", indent.repeat(depth)));
                depth += 1;
            }
            XmlTok::Close(close) => {
                depth = depth.saturating_sub(1);
                lines.push(format!("{}{close}", indent.repeat(depth)));
            }
            XmlTok::SelfClose(tag) | XmlTok::Special(tag) => {
                lines.push(format!("{}{tag}", indent.repeat(depth)));
            }
            XmlTok::Text(txt) => {
                lines.push(format!("{}{}", indent.repeat(depth), txt.trim()));
            }
        }
        i += 1;
    }
    Ok(lines.join("\n"))
}

/// XML のタグ間の余分な空白・改行を詰めて圧縮する
pub fn minify_xml(input: &str) -> Result<String, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() || !trimmed.contains('<') {
        return Err("XML タグが見つかりません".into());
    }
    let mut out = String::with_capacity(trimmed.len());
    for tok in tokenize_xml(trimmed) {
        match tok {
            XmlTok::Text(s) => {
                if !s.trim().is_empty() {
                    out.push_str(s.trim());
                }
            }
            XmlTok::Open(s) | XmlTok::Close(s) | XmlTok::SelfClose(s) | XmlTok::Special(s) => {
                out.push_str(s);
            }
        }
    }
    Ok(out)
}

impl App {
    pub fn run_format(&mut self, kind: FormatKind) {
        if self.reject_if_readonly() {
            return;
        }
        let (a, b) = self.doc().sel();
        let (start, end) = if b > a {
            (a, b)
        } else {
            (0, self.doc().len_chars())
        };
        let src = self.doc().rope.slice(start..end).to_string();
        let indent = self.doc().indent_unit();
        let res = match kind {
            FormatKind::JsonPretty => format_json(&src, &indent),
            FormatKind::JsonMinify => minify_json(&src),
            FormatKind::XmlPretty => format_xml(&src, &indent),
            FormatKind::XmlMinify => minify_xml(&src),
        };
        match res {
            Ok(out) => {
                if out == src {
                    self.flash("すでに整形済みです");
                } else {
                    self.doc_mut().apply(start, end - start, &out, true);
                    self.reveal();
                    self.flash(match kind {
                        FormatKind::JsonPretty => "JSON を整形しました",
                        FormatKind::JsonMinify => "JSON を圧縮しました",
                        FormatKind::XmlPretty => "XML を整形しました",
                        FormatKind::XmlMinify => "XML を圧縮しました",
                    });
                }
            }
            Err(e) => self.flash(&e),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FormatKind {
    JsonPretty,
    JsonMinify,
    XmlPretty,
    XmlMinify,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_pretty_and_minify_roundtrip() {
        let pretty = format_json(r#"{"a":1,"b":[2,3]}"#, "  ").unwrap();
        assert_eq!(pretty, "{\n  \"a\": 1,\n  \"b\": [\n    2,\n    3\n  ]\n}");
        let mini = minify_json(&pretty).unwrap();
        assert_eq!(mini, r#"{"a":1,"b":[2,3]}"#);
        assert!(format_json("{broken", "  ").is_err());
    }

    #[test]
    fn xml_pretty_and_minify_work() {
        let src = r#"<?xml version="1.0"?><root><item id="1">hello</item><empty/></root>"#;
        let pretty = format_xml(src, "  ").unwrap();
        assert_eq!(
            pretty,
            "<?xml version=\"1.0\"?>\n<root>\n  <item id=\"1\">hello</item>\n  <empty/>\n</root>"
        );
        let mini = minify_xml(&pretty).unwrap();
        assert_eq!(mini, src);
    }
}
