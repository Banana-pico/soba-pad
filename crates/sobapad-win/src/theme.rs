//! 配色テーマ。現行版と同じ定義(組み込み 5 種 + ユーザーテーマ JSON)を読み、描画用のパレットにする。
//! ユーザーテーマは「変えたい色だけ」書けばよく、残りは base(省略時はライト/ダーク)から補う。

use std::collections::HashMap;
use std::path::Path;

use serde_json::Value;

use crate::gfx::{Pal, pal};

const BUILTIN: &str = include_str!("builtin-themes.json");
const SYNTAX_KEYS: [&str; 13] = [
    "keyword",
    "string",
    "number",
    "comment",
    "function",
    "type",
    "property",
    "variable",
    "operator",
    "tag",
    "attribute",
    "heading",
    "link",
];

#[derive(Clone)]
pub struct ThemeDef {
    pub id: String,
    pub name: String,
    pub dark: bool,
    /// ユーザーが置いた JSON(組み込みでない)
    pub user: bool,
    base: Option<String>,
    groups: [HashMap<String, String>; 3],
}

fn group(v: Option<&Value>) -> HashMap<String, String> {
    v.and_then(Value::as_object)
        .map(|o| {
            o.iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                .collect()
        })
        .unwrap_or_default()
}

/// JSON から定義を作る(id が不正ならファイル名から決める)
pub fn parse(v: &Value, fallback_id: &str) -> Option<ThemeDef> {
    let o = v.as_object()?;
    let ok_id = |s: &str| {
        !s.is_empty()
            && s.len() <= 64
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    };
    let id = o
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| ok_id(s))
        .map(str::to_string)
        .unwrap_or_else(|| {
            fallback_id
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || c == '-' {
                        c
                    } else {
                        '_'
                    }
                })
                .collect()
        });
    let name = o
        .get("name")
        .and_then(Value::as_str)
        .map(|s| s.trim().chars().take(60).collect::<String>())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| id.clone());
    Some(ThemeDef {
        id,
        name,
        dark: o.get("dark").and_then(Value::as_bool).unwrap_or(false),
        user: false,
        base: o.get("base").and_then(Value::as_str).map(str::to_string),
        groups: [
            group(o.get("ui")),
            group(o.get("editor")),
            group(o.get("syntax")),
        ],
    })
}

pub fn builtin() -> Vec<ThemeDef> {
    let v: Value = serde_json::from_str(BUILTIN).unwrap_or(Value::Null);
    v.as_array()
        .map(|a| a.iter().filter_map(|d| parse(d, "builtin")).collect())
        .unwrap_or_default()
}

/// 組み込み + `<データ置き場>/themes/*.json`(1MB 以下・最大 50 個。組み込みと同じ id は無視)
pub fn load_all(data_dir: &Path) -> Vec<ThemeDef> {
    load_report(data_dir).0
}

/// `load_all` と同じ。読めなかったファイルの理由(画面に出す文)も返す
pub fn load_report(data_dir: &Path) -> (Vec<ThemeDef>, Vec<String>) {
    let mut all = builtin();
    let mut errors = Vec::new();
    let mut files: Vec<_> = std::fs::read_dir(data_dir.join("themes"))
        .map(|r| r.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    files.sort();
    for p in files
        .into_iter()
        .filter(|p| {
            p.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("json"))
        })
        .take(50)
    {
        let file = p
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let Ok(bytes) = std::fs::read(&p) else {
            continue;
        };
        if bytes.len() > 1_000_000 {
            errors.push(format!("{file}: 1MB を超えています"));
            continue;
        }
        let text = String::from_utf8_lossy(sobapad_core::file::strip_bom(&bytes)).into_owned();
        let stem = p
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let v: Value = match serde_json::from_str(&text) {
            Ok(v) => v,
            Err(e) => {
                errors.push(format!("{file}: JSON が不正です ({e})"));
                continue;
            }
        };
        let Some(mut def) = parse(&v, &stem) else {
            errors.push(format!("{file}: オブジェクトではありません"));
            continue;
        };
        if all.iter().any(|t| t.id == def.id) {
            errors.push(format!("{file}: id「{}」が重複しています", def.id));
        } else {
            def.user = true;
            all.push(def);
        }
    }
    (all, errors)
}

pub fn find<'a>(all: &'a [ThemeDef], id: &str) -> Option<&'a ThemeDef> {
    all.iter().find(|t| t.id == id)
}

/// `#rgb` / `#rrggbb` / `rgb(r,g,b)` / `rgba(r,g,b,a)` → (0xRRGGBB, アルファ)
pub fn color(s: &str) -> Option<(u32, f32)> {
    let s = s.trim();
    if let Some(h) = s.strip_prefix('#') {
        return match h.len() {
            3 => u32::from_str_radix(h, 16).ok().map(|v| {
                (
                    (((v >> 8) & 15) * 17) << 16 | (((v >> 4) & 15) * 17) << 8 | ((v & 15) * 17),
                    1.0,
                )
            }),
            6 => u32::from_str_radix(h, 16).ok().map(|v| (v, 1.0)),
            _ => None,
        };
    }
    let inner = s
        .strip_prefix("rgba(")
        .or_else(|| s.strip_prefix("rgb("))?
        .strip_suffix(')')?;
    let n: Vec<f32> = inner
        .split([',', ' ', '/'])
        .filter(|p| !p.is_empty())
        .filter_map(|p| p.trim_end_matches('%').parse().ok())
        .collect();
    (n.len() >= 3).then(|| {
        (
            ((n[0] as u32).min(255) << 16) | ((n[1] as u32).min(255) << 8) | (n[2] as u32).min(255),
            n.get(3).copied().unwrap_or(1.0).clamp(0.0, 1.0),
        )
    })
}

/// 継承の連鎖: 自分 → base → … (最大 5 個)。base が無ければライト/ダークが土台になる
fn chain<'a>(def: &'a ThemeDef, all: &'a [ThemeDef]) -> Vec<&'a ThemeDef> {
    let mut chain: Vec<&ThemeDef> = vec![def];
    while chain.len() < 5 {
        let last = chain[chain.len() - 1];
        let next = last.base.as_deref().and_then(|b| find(all, b)).or_else(|| {
            (chain.len() == 1 || last.base.is_none())
                .then(|| find(all, if last.dark { "dark" } else { "light" }))
                .flatten()
        });
        match next {
            Some(n) if !chain.iter().any(|c| c.id == n.id) => chain.push(n),
            _ => break,
        }
    }
    chain
}

/// 定義(と base の連鎖)から描画用のパレットを作る
pub fn pal_of(def: &ThemeDef, all: &[ThemeDef]) -> Pal {
    let mut p = pal(def.dark);
    for d in chain(def, all).iter().rev() {
        let (ui, ed, syn) = (&d.groups[0], &d.groups[1], &d.groups[2]);
        let set = |m: &HashMap<String, String>, k: &str, dst: &mut u32| {
            if let Some((c, _)) = m.get(k).and_then(|v| color(v)) {
                *dst = c;
            }
        };
        set(ui, "bg", &mut p.bg);
        set(ui, "surface", &mut p.surface);
        set(ui, "text", &mut p.text);
        set(ui, "muted", &mut p.muted);
        set(ui, "border", &mut p.border);
        set(ui, "accent", &mut p.accent);
        set(ed, "background", &mut p.ed_bg);
        set(ed, "foreground", &mut p.ed_fg);
        set(ed, "caret", &mut p.caret);
        set(ed, "selection", &mut p.sel);
        set(ed, "gutterForeground", &mut p.gut_fg);
        set(ed, "matchBackground", &mut p.match_bg);
        if let Some(c) = ed.get("activeLine").and_then(|v| color(v)) {
            p.active = c;
        }
        for (i, k) in SYNTAX_KEYS.iter().enumerate() {
            set(syn, k, &mut p.syn[i]);
        }
    }
    p
}

/// 連鎖を重ねた全色(複製して編集用の JSON に使う)。[ui, editor, syntax]
pub fn merged(def: &ThemeDef, all: &[ThemeDef]) -> [std::collections::BTreeMap<String, String>; 3] {
    let mut out: [std::collections::BTreeMap<String, String>; 3] = Default::default();
    for d in chain(def, all).iter().rev() {
        for (g, m) in d.groups.iter().enumerate() {
            out[g].extend(m.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
    }
    out
}

/// "auto" を OS のライト/ダークに解決した定義
pub fn resolve<'a>(all: &'a [ThemeDef], id: &str, system_dark: bool) -> Option<&'a ThemeDef> {
    let want = if id == "auto" {
        if system_dark { "dark" } else { "light" }
    } else {
        id
    };
    find(all, want).or_else(|| find(all, if system_dark { "dark" } else { "light" }))
}

/// 設定のテーマ名から (ダークか, 専用パレット)。"auto" は OS に従い、light/dark は組み込みのパレットを使う。
pub fn initial(all: &[ThemeDef], id: &str, system_dark: bool) -> (bool, Option<Pal>) {
    match id {
        "auto" => (system_dark, None),
        "light" => (false, None),
        "dark" => (true, None),
        _ => match find(all, id) {
            Some(def) => (def.dark, Some(pal_of(def, all))),
            None => (id.contains("dark"), None),
        },
    }
}

impl crate::app::App {
    /// 設定のテーマを反映する(ダークか・専用パレットか)
    pub fn apply_theme(&mut self) {
        let (dark, custom) = initial(
            &self.themes,
            &self.settings.theme,
            crate::app::system_dark(),
        );
        self.dark = dark;
        self.custom_pal = custom;
    }

    /// 描画に使うパレット
    pub fn pal_now(&self) -> Pal {
        self.custom_pal.clone().unwrap_or_else(|| pal(self.dark))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_themes_load_and_the_light_and_dark_palettes_match_the_hardcoded_ones() {
        let all = builtin();
        assert_eq!(
            all.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            [
                "light",
                "dark",
                "solarized-dark",
                "solarized-light",
                "high-contrast"
            ]
        );
        for (id, dark) in [("light", false), ("dark", true)] {
            let (a, b) = (pal_of(find(&all, id).unwrap(), &all), pal(dark));
            assert_eq!(
                (a.bg, a.text, a.accent, a.ed_bg, a.sel, a.syn),
                (b.bg, b.text, b.accent, b.ed_bg, b.sel, b.syn),
                "{id}"
            );
        }
    }

    #[test]
    fn user_themes_override_only_what_they_define_and_inherit_the_rest() {
        let all = builtin();
        let v: Value = serde_json::from_str(r##"{"id":"mine","name":"自作","dark":true,"base":"solarized-dark","editor":{"background":"#112233"}}"##).unwrap();
        let def = parse(&v, "x").unwrap();
        let p = pal_of(&def, &all);
        assert_eq!(p.ed_bg, 0x112233);
        assert_eq!(p.syn[0], 0x859900); // base(Solarized ダーク)の keyword
        assert_eq!(p.bg, 0x00212b); // base の UI 色
    }

    #[test]
    fn colors_parse_in_all_supported_forms() {
        assert_eq!(color("#fff"), Some((0xffffff, 1.0)));
        assert_eq!(color("#0067c0"), Some((0x0067c0, 1.0)));
        assert_eq!(color("rgba(255,255,255,0.06)"), Some((0xffffff, 0.06)));
        assert_eq!(color("rgb(0, 0, 0)"), Some((0, 1.0)));
        assert_eq!(color("red"), None);
    }

    #[test]
    fn invalid_ids_are_replaced_by_the_file_name_and_initial_follows_the_setting() {
        let v: Value = serde_json::from_str(r#"{"id":"bad id!","name":"x"}"#).unwrap();
        assert_eq!(parse(&v, "my theme").unwrap().id, "my_theme");
        let all = builtin();
        assert!(initial(&all, "dark", false).0);
        assert!(initial(&all, "solarized-light", true).1.is_some());
        let auto = initial(&all, "auto", true);
        assert!(auto.0 && auto.1.is_none());
    }
}
