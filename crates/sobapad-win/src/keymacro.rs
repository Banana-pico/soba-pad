//! 簡易キーマクロ(記録・再生・末尾まで繰り返し再生)。
//! テキスト入力・削除・カーソル移動・編集コマンドを記録し、定型作業をワンキーで繰り返せる。

use crate::app::App;
use crate::menu::Cmd;

const MAX_STEPS: usize = 10_000;
const MAX_REPEAT: usize = 10_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MoveKey {
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum MacroStep {
    Insert(String),
    Backspace(bool),
    Move {
        key: MoveKey,
        shift: bool,
        ctrl: bool,
    },
    Cmd(Cmd),
}

#[derive(Default)]
pub struct KeyMacro {
    pub recording: bool,
    pub playing: bool,
    pub steps: Vec<MacroStep>,
}

impl KeyMacro {
    pub fn record(&mut self, step: MacroStep) {
        if !self.recording || self.playing || self.steps.len() >= MAX_STEPS {
            return;
        }
        // 連続する文字入力は 1 ステップにまとめる(再生が速く Undo 履歴も綺麗)
        if let (MacroStep::Insert(s), Some(MacroStep::Insert(prev))) =
            (&step, self.steps.last_mut())
            && !s.contains('\n')
            && !prev.contains('\n')
        {
            prev.push_str(s);
            return;
        }
        self.steps.push(step);
    }

    pub fn toggle_record(&mut self) -> bool {
        if self.recording {
            self.recording = false;
            false
        } else {
            self.steps.clear();
            self.recording = true;
            true
        }
    }
}

impl App {
    pub fn macro_toggle_record(&mut self) {
        if self.keymacro.toggle_record() {
            self.flash("キーマクロの記録を開始しました (Ctrl+Shift+R で終了)");
        } else {
            let n = self.keymacro.steps.len();
            self.flash(&format!(
                "キーマクロの記録を終了しました ({n} 操作 / Ctrl+Shift+E で再生)"
            ));
        }
        self.invalidate();
    }

    pub fn macro_play(&mut self, repeat: usize) {
        if self.reject_if_readonly() {
            return;
        }
        if self.keymacro.recording {
            self.flash("記録中は再生できません。先に記録を終了してください");
            return;
        }
        if self.keymacro.steps.is_empty() {
            self.flash("記録されたキーマクロがありません (Ctrl+Shift+R で記録)");
            return;
        }
        let steps = self.keymacro.steps.clone();
        self.keymacro.playing = true;
        let times = repeat.clamp(1, MAX_REPEAT);
        for _ in 0..times {
            self.run_macro_steps(&steps);
        }
        self.keymacro.playing = false;
        self.reveal();
    }

    /// 末尾行に達するか、カーソル位置が進まなくなるまでマクロを繰り返す
    pub fn macro_play_to_end(&mut self) {
        if self.reject_if_readonly() {
            return;
        }
        if self.keymacro.recording {
            self.flash("記録中は再生できません。先に記録を終了してください");
            return;
        }
        if self.keymacro.steps.is_empty() {
            self.flash("記録されたキーマクロがありません (Ctrl+Shift+R で記録)");
            return;
        }
        let steps = self.keymacro.steps.clone();
        self.keymacro.playing = true;
        let mut count = 0usize;
        for _ in 0..MAX_REPEAT {
            let before_caret = self.doc().caret;
            let before_rev = self.doc().rev;
            let before_line = self.doc().pos_to_lc(before_caret).0;
            let total_lines = self.doc().line_count();
            self.run_macro_steps(&steps);
            count += 1;
            let after_caret = self.doc().caret;
            let after_line = self.doc().pos_to_lc(after_caret).0;
            // 変化なし、または最終行を処理し終えたら終了
            if (after_caret == before_caret && self.doc().rev == before_rev)
                || (before_line + 1 >= total_lines && after_line <= before_line)
            {
                break;
            }
        }
        self.keymacro.playing = false;
        self.reveal();
        self.flash(&format!("キーマクロを {count} 回再生しました"));
    }

    fn run_macro_steps(&mut self, steps: &[MacroStep]) {
        for step in steps {
            match step {
                MacroStep::Insert(s) => self.doc_mut().insert(s),
                MacroStep::Backspace(del) => self.doc_mut().backspace(*del),
                MacroStep::Move { key, shift, ctrl } => {
                    let d = self.doc_mut();
                    let (line, col) = d.pos_to_lc(d.caret);
                    match key {
                        MoveKey::Left => d.move_to(d.caret.saturating_sub(1), *shift),
                        MoveKey::Right => d.move_to(d.caret + 1, *shift),
                        MoveKey::Up => {
                            if line > 0 {
                                let p = d.lc_to_pos(line - 1, col);
                                d.move_to(p, *shift);
                            }
                        }
                        MoveKey::Down => {
                            if line + 1 < d.line_count() {
                                let p = d.lc_to_pos(line + 1, col);
                                d.move_to(p, *shift);
                            }
                        }
                        MoveKey::Home => {
                            let p = if *ctrl { 0 } else { d.lc_to_pos(line, 0) };
                            d.move_to(p, *shift);
                        }
                        MoveKey::End => {
                            let p = if *ctrl {
                                d.len_chars()
                            } else {
                                d.lc_to_pos(line, usize::MAX / 2)
                            };
                            d.move_to(p, *shift);
                        }
                    }
                }
                MacroStep::Cmd(c) => {
                    if !matches!(
                        c,
                        Cmd::MacroToggleRecord | Cmd::MacroPlay | Cmd::MacroPlayToEnd
                    ) {
                        self.exec(*c);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keymacro_coalesces_typing_and_resets_on_new_recording() {
        let mut m = KeyMacro::default();
        assert!(m.toggle_record());
        m.record(MacroStep::Insert("a".into()));
        m.record(MacroStep::Insert("b".into()));
        m.record(MacroStep::Insert("\n".into()));
        m.record(MacroStep::Move {
            key: MoveKey::Home,
            shift: false,
            ctrl: false,
        });
        assert!(!m.toggle_record());
        assert_eq!(m.steps.len(), 3);
        assert_eq!(m.steps[0], MacroStep::Insert("ab".into()));

        // 再記録開始で前回のステップは消える
        assert!(m.toggle_record());
        assert!(m.steps.is_empty());
    }
}
