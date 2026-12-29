//! 括弧・引用符の自動補完。入力した文字が開き括弧なら対を足し、閉じ括弧が次にあれば飛び越す。
//! 選択範囲が空のカーソルだけが対象(選択ありは通常の置き換え)。

use crate::doc::{Doc, Sel};

fn closer(c: char) -> Option<char> {
    Some(match c {
        '(' => ')',
        '[' => ']',
        '{' => '}',
        '"' => '"',
        '\'' => '\'',
        '`' => '`',
        _ => return None,
    })
}

fn is_close(c: char) -> bool {
    matches!(c, ')' | ']' | '}' | '"' | '\'' | '`')
}

/// 設定値(auto/on/off)と言語から、補完を使うか。auto はプレーンテキストでは無効
pub fn enabled(mode: &str, plain: bool) -> bool {
    mode == "on" || (mode == "auto" && !plain)
}

impl Doc {
    /// 補完を行ったら true(挿入済み)。false なら呼び出し側が通常どおり挿入する
    pub fn auto_pair(&mut self, c: char) -> bool {
        let list = self.sel_list();
        if list.iter().any(|(s, _)| s.anchor != s.caret) {
            return false;
        }
        let at = |p: usize| (p < self.len_chars()).then(|| self.rope.char(p));
        let prev = |p: usize| (p > 0).then(|| self.rope.char(p - 1));
        // 閉じ文字: 次が同じ文字なら飛び越す
        if is_close(c) && list.iter().all(|(s, _)| at(s.caret) == Some(c)) {
            let moved = list
                .iter()
                .map(|(s, p)| {
                    (
                        Sel {
                            anchor: s.caret + 1,
                            caret: s.caret + 1,
                        },
                        *p,
                    )
                })
                .collect();
            self.set_sels(moved);
            return true;
        }
        let Some(close) = closer(c) else {
            return false;
        };
        let quote = c == close;
        let ok = list.iter().all(|(s, _)| {
            let next_ok = at(s.caret).is_none_or(|n| n.is_whitespace() || is_close(n));
            let prev_ok = !quote || prev(s.caret).is_none_or(|p| !p.is_alphanumeric() && p != c);
            next_ok && prev_ok
        });
        if !ok {
            return false;
        }
        let ranges = list
            .iter()
            .map(|(s, p)| (s.caret, s.caret, format!("{c}{close}"), *p))
            .collect();
        self.apply_group(ranges);
        // カーソルを対の間へ戻す
        let back = self
            .sel_list()
            .iter()
            .map(|(s, p)| {
                (
                    Sel {
                        anchor: s.caret - 1,
                        caret: s.caret - 1,
                    },
                    *p,
                )
            })
            .collect();
        self.set_sels(back);
        true
    }
}

/// カーソル直前または直後の括弧 `()[]{}` に対応する括弧のペア `(pos_a, pos_b)` を探す。
/// 巨大文書でも固まらないよう前後 10,000 文字までを走査する。
pub fn matching_bracket(rope: &ropey::Rope, caret: usize) -> Option<(usize, usize)> {
    const MAX_SCAN: usize = 10_000;
    let len = rope.len_chars();
    let probe =
        |pos: usize| -> Option<(usize, char)> { (pos < len).then(|| (pos, rope.char(pos))) };
    let pair_info = |c: char| -> Option<(char, bool)> {
        match c {
            '(' => Some((')', true)),
            '[' => Some((']', true)),
            '{' => Some(('}', true)),
            ')' => Some(('(', false)),
            ']' => Some(('[', false)),
            '}' => Some(('{', false)),
            _ => None,
        }
    };
    // カーソル直前を優先し、なければ直後を見る
    let (start_pos, ch, target, forward) = caret
        .checked_sub(1)
        .and_then(probe)
        .and_then(|(p, c)| pair_info(c).map(|(t, f)| (p, c, t, f)))
        .or_else(|| probe(caret).and_then(|(p, c)| pair_info(c).map(|(t, f)| (p, c, t, f))))?;
    let mut depth = 1usize;
    if forward {
        let end = (start_pos + 1 + MAX_SCAN).min(len);
        for p in (start_pos + 1)..end {
            let c = rope.char(p);
            if c == ch {
                depth += 1;
            } else if c == target {
                depth -= 1;
                if depth == 0 {
                    return Some((start_pos, p));
                }
            }
        }
    } else {
        let low = start_pos.saturating_sub(MAX_SCAN);
        for p in (low..start_pos).rev() {
            let c = rope.char(p);
            if c == ch {
                depth += 1;
            } else if c == target {
                depth -= 1;
                if depth == 0 {
                    return Some((p, start_pos));
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(s: &str) -> Doc {
        let mut d = Doc::new();
        d.insert(s);
        d
    }

    #[test]
    fn pairs_are_added_and_closers_are_skipped() {
        let mut d = doc("");
        assert!(d.auto_pair('('));
        assert_eq!((d.rope.to_string(), d.caret), ("()".into(), 1));
        assert!(d.auto_pair(')'));
        assert_eq!((d.rope.to_string(), d.caret), ("()".into(), 2));
    }

    #[test]
    fn quotes_after_a_word_and_before_text_are_left_alone() {
        let mut d = doc("don");
        assert!(!d.auto_pair('\''));
        let mut d = doc("a");
        d.caret = 0;
        d.anchor = 0;
        assert!(!d.auto_pair('('));
    }

    #[test]
    fn one_undo_removes_the_whole_pair() {
        let mut d = doc("");
        d.auto_pair('{');
        d.do_undo();
        assert_eq!(d.rope.to_string(), "");
    }

    #[test]
    fn mode_auto_follows_the_language() {
        assert!(enabled("auto", false) && !enabled("auto", true));
        assert!(enabled("on", true) && !enabled("off", false));
    }
}
