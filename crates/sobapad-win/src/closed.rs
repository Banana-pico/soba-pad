//! 閉じたタブの履歴(Ctrl+Shift+T で復元)。最大 20 件・本文合計 5,000 万文字まで保持する。

use std::path::PathBuf;

use sobapad_core::file::FileMeta;

use crate::doc::Doc;

const MAX_ITEMS: usize = 20;
const MAX_TOTAL_CHARS: usize = 50_000_000;

pub struct ClosedTab {
    pub title: String,
    pub path: Option<PathBuf>,
    pub text: String,
    pub meta: FileMeta,
    pub dirty: bool,
    pub caret: usize,
    pub top: usize,
    pub tab_size: u8,
    pub insert_spaces: bool,
}

#[derive(Default)]
pub struct ClosedStack {
    items: Vec<ClosedTab>,
}

impl ClosedStack {
    /// 閉じたタブを積む。空の無題タブは記録しない。
    pub fn push(&mut self, doc: &Doc) {
        if doc.path.is_none() && doc.len_chars() == 0 {
            return;
        }
        let text = doc.rope.to_string();
        if text.chars().count() > MAX_TOTAL_CHARS {
            return;
        }
        self.items.push(ClosedTab {
            title: doc.title(),
            path: doc.path.clone(),
            text,
            meta: doc.meta.clone(),
            dirty: doc.dirty,
            caret: doc.caret,
            top: doc.top,
            tab_size: doc.tab_size,
            insert_spaces: doc.insert_spaces,
        });
        self.trim();
    }

    fn trim(&mut self) {
        while self.items.len() > MAX_ITEMS {
            self.items.remove(0);
        }
        let mut total: usize = self.items.iter().map(|t| t.text.chars().count()).sum();
        while total > MAX_TOTAL_CHARS && !self.items.is_empty() {
            total -= self.items[0].text.chars().count();
            self.items.remove(0);
        }
    }

    pub fn pop(&mut self) -> Option<ClosedTab> {
        self.items.pop()
    }

    /// 新しい順での添字 `rev_idx` の要素を取り出す
    pub fn take_rev(&mut self, rev_idx: usize) -> Option<ClosedTab> {
        let len = self.items.len();
        if rev_idx >= len {
            return None;
        }
        Some(self.items.remove(len - 1 - rev_idx))
    }

    /// 新しい順に並んだ一覧
    pub fn recent_iter(&self) -> impl Iterator<Item = &ClosedTab> {
        self.items.iter().rev()
    }
}

impl ClosedTab {
    pub fn into_doc(self) -> Doc {
        let stamp = self.path.as_deref().and_then(sobapad_core::file::stamp_of);
        let mut d = Doc::with_text(&self.text, self.path, self.meta, stamp);
        d.dirty = self.dirty;
        d.caret = self.caret.min(d.len_chars());
        d.anchor = d.caret;
        d.top = self.top.min(d.line_count().saturating_sub(1));
        d.tab_size = self.tab_size;
        d.insert_spaces = self.insert_spaces;
        d
    }
}

/// 「行」または「行:桁」の入力を解析する(1 始まり → 0 始まり)
pub fn parse_goto(input: &str, max_lines: usize) -> Option<(usize, usize)> {
    let s = input.trim();
    if s.is_empty() || max_lines == 0 {
        return None;
    }
    let mut parts = s.split([':', ',', ' ']).filter(|p| !p.is_empty());
    let line_1: usize = parts.next()?.parse().ok()?;
    let col_1: usize = parts.next().and_then(|p| p.parse().ok()).unwrap_or(1);
    if parts.next().is_some() {
        return None;
    }
    let line = line_1.clamp(1, max_lines) - 1;
    let col = col_1.saturating_sub(1);
    Some((line, col))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::default_meta;

    #[test]
    fn closed_stack_pushes_and_restores_in_lifo_order() {
        let mut s = ClosedStack::default();
        let empty = Doc::new();
        s.push(&empty);
        assert!(s.pop().is_none());

        let mut d1 = Doc::with_text("hello", None, default_meta(), None);
        d1.dirty = true;
        d1.caret = 3;
        d1.tab_size = 2;
        s.push(&d1);

        let d2 = Doc::with_text("world", Some(PathBuf::from("a.txt")), default_meta(), None);
        s.push(&d2);

        let r2 = s.pop().unwrap().into_doc();
        assert_eq!(r2.rope.to_string(), "world");
        let r1 = s.pop().unwrap().into_doc();
        assert_eq!(r1.rope.to_string(), "hello");
        assert!(r1.dirty);
        assert_eq!(r1.caret, 3);
        assert_eq!(r1.tab_size, 2);
    }

    #[test]
    fn parse_goto_handles_line_and_col() {
        assert_eq!(parse_goto("10", 100), Some((9, 0)));
        assert_eq!(parse_goto("10:5", 100), Some((9, 4)));
        assert_eq!(parse_goto("999", 50), Some((49, 0)));
        assert_eq!(parse_goto("0", 50), Some((0, 0)));
        assert_eq!(parse_goto("abc", 50), None);
        assert_eq!(parse_goto("", 50), None);
    }
}
