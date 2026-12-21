//! 1 行の入力欄(検索語・置換語など)の編集状態。位置は文字単位。描画と入力の経路は find.rs 側。

#[derive(Default, Clone)]
pub struct Field {
    pub text: String,
    pub caret: usize,
    pub anchor: usize,
}

impl Field {
    pub fn len(&self) -> usize {
        self.text.chars().count()
    }

    fn byte(&self, chars: usize) -> usize {
        self.text
            .char_indices()
            .nth(chars)
            .map(|(i, _)| i)
            .unwrap_or(self.text.len())
    }

    pub fn set(&mut self, s: &str) {
        self.text = s.to_string();
        self.caret = self.len();
        self.anchor = self.caret;
    }

    pub fn sel(&self) -> (usize, usize) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }

    pub fn selected(&self) -> String {
        let (a, b) = self.sel();
        self.text.chars().skip(a).take(b - a).collect()
    }

    fn remove_sel(&mut self) {
        let (a, b) = self.sel();
        if a != b {
            let (ba, bb) = (self.byte(a), self.byte(b));
            self.text.replace_range(ba..bb, "");
        }
        self.caret = a;
        self.anchor = a;
    }

    /// 選択範囲を置き換えて挿入する(改行は入力欄では使えないので除く)
    pub fn insert(&mut self, s: &str) {
        let s: String = s.chars().filter(|c| !matches!(c, '\n' | '\r')).collect();
        self.remove_sel();
        let at = self.byte(self.caret);
        self.text.insert_str(at, &s);
        self.caret += s.chars().count();
        self.anchor = self.caret;
    }

    pub fn backspace(&mut self, forward: bool) {
        if self.sel().0 == self.sel().1 {
            if forward {
                if self.caret < self.len() {
                    self.anchor = self.caret + 1;
                }
            } else if self.caret > 0 {
                self.anchor = self.caret - 1;
            }
        }
        self.remove_sel();
    }

    pub fn move_to(&mut self, pos: usize, extend: bool) {
        self.caret = pos.min(self.len());
        if !extend {
            self.anchor = self.caret;
        }
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.len();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insert_and_backspace_with_japanese() {
        let mut f = Field::default();
        f.insert("日本語");
        assert_eq!((f.text.as_str(), f.caret), ("日本語", 3));
        f.backspace(false);
        assert_eq!(f.text, "日本");
        f.move_to(0, false);
        f.backspace(true);
        assert_eq!(f.text, "本");
    }

    #[test]
    fn selection_is_replaced_and_newlines_are_dropped() {
        let mut f = Field::default();
        f.set("abcdef");
        f.anchor = 1;
        f.caret = 4;
        assert_eq!(f.selected(), "bcd");
        f.insert("X\nY");
        assert_eq!(f.text, "aXYef");
        assert_eq!(f.caret, 3);
    }

    #[test]
    fn select_all_then_type_replaces_everything() {
        let mut f = Field::default();
        f.set("old");
        f.select_all();
        f.insert("new");
        assert_eq!(f.text, "new");
    }
}
