//! 右クリック(コンテキスト)メニュー: 編集ビュー・Markdown 閲覧ビュー・タブ。
//! キーボードの「メニュー」キー / Shift+F10 でも同じものを出す(位置はカーソル付近)。

use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::ScreenToClient;

use crate::app::App;
use crate::menu::{Cmd, Item};

fn item(label: &str, cmd: Cmd, enabled: bool) -> Item {
    Item::Cmd {
        label: label.into(),
        cmd,
        checked: false,
        enabled,
    }
}

impl App {
    /// WM_CONTEXTMENU の座標(画面座標。キーボード操作では -1, -1)から、場所に応じたメニューを出す
    pub fn context_menu_at(&mut self, sx: i32, sy: i32) {
        if self.sui.open || self.hist.open || self.scut.open {
            return;
        }
        let sc = self.g.scale;
        let (x, y) = if sx == -1 && sy == -1 {
            (self.ed_left() + 60.0 * sc, self.ed_top() + 40.0 * sc)
        } else {
            let mut pt = POINT { x: sx, y: sy };
            unsafe {
                let _ = ScreenToClient(self.hwnd, &mut pt);
            }
            (pt.x as f32, pt.y as f32)
        };
        if self.theme_has(x, y) || self.font_has(x, y) {
            return;
        }
        // タブ
        if y < self.g.top_px {
            if x >= self.tab_left()
                && x < self.tab_area_right()
                && let Some(i) = self.tab_layout().iter().position(|b| x >= b.x0 && x < b.x1)
            {
                self.tab_menu(i, x, y);
            }
            return;
        }
        let in_editor = x >= self.ed_left()
            && x < self.ed_right()
            && y >= self.ed_top()
            && y < self.work_bottom();
        if !in_editor {
            return;
        }
        if self.md_active() {
            self.md_context_menu(x, y);
        } else {
            self.editor_menu(x, y);
        }
    }

    fn popup_and_exec(&mut self, x: f32, y: f32, items: Vec<Item>) {
        if let Some(c) = self.popup(x, y, items, false) {
            self.exec(c);
        }
    }

    fn editor_menu(&mut self, x: f32, y: f32) {
        // 選択範囲の外を右クリックしたら、その位置へカーソルを移す
        let pos = self.hit(x as i32, y as i32);
        {
            let d = self.doc_mut();
            let (a, b) = d.sel();
            if !d.has_multi() && (pos < a || pos > b) {
                d.move_to(pos, false);
            }
        }
        self.invalidate();
        let d = self.doc();
        let has_sel = d.sel().0 != d.sel().1 || d.has_multi();
        let is_md = d.lang_name() == "Markdown";
        let mut items = vec![
            item("元に戻す\tCtrl+Z", Cmd::Undo, !d.undo.is_empty()),
            item("やり直し\tCtrl+Y", Cmd::Redo, !d.redo.is_empty()),
            Item::Sep,
            item("切り取り\tCtrl+X", Cmd::Cut, has_sel),
            item("コピー\tCtrl+C", Cmd::Copy, has_sel),
            item("貼り付け\tCtrl+V", Cmd::Paste, true),
            item("すべて選択\tCtrl+A", Cmd::SelectAll, true),
            Item::Sep,
            item("行を複製(下へ)", Cmd::DupDown, true),
            item("行を削除", Cmd::DelLine, true),
            item("コメントの切り替え\tCtrl+/", Cmd::Comment, true),
            Item::Sep,
            item("大文字にする", Cmd::Upper, has_sel),
            item("小文字にする", Cmd::Lower, has_sel),
        ];
        // Markdown の文書では、閲覧ビューへの切り替えを先頭に出す
        if is_md {
            items.insert(0, Item::Sep);
            items.insert(
                0,
                item("閲覧ビューに切り替え\tCtrl+Shift+V", Cmd::MdView, true),
            );
        }
        self.popup_and_exec(x, y, items);
    }

    fn md_context_menu(&mut self, x: f32, y: f32) {
        let has_sel = self.md.borrow().selection.is_some_and(|(a, b)| a != b);
        let link = self.md_link_at(x, y);
        // 編集ビューのメニューと同じく、ビューの切り替えを先頭に出す
        let mut items = vec![
            item("編集ビューに切り替え\tCtrl+Shift+V", Cmd::MdView, true),
            Item::Sep,
        ];
        if link.is_some() {
            items.push(item("リンクを開く", Cmd::MdLinkOpen, true));
            items.push(item("リンクのアドレスをコピー", Cmd::MdLinkCopy, true));
            items.push(Item::Sep);
        }
        self.md_ctx_link = link;
        items.push(item("コピー\tCtrl+C", Cmd::MdCopy, has_sel));
        items.push(item("すべて選択\tCtrl+A", Cmd::MdSelectAll, true));
        self.popup_and_exec(x, y, items);
    }

    fn tab_menu(&mut self, i: usize, x: f32, y: f32) {
        let has_path = self.docs[i].path.is_some();
        let n = self.docs.len();
        let i8 = i.min(255) as u8;
        let items = vec![
            item("閉じる", Cmd::TabClose(i8), true),
            item("他のタブを閉じる", Cmd::TabCloseOthers(i8), n > 1),
            item("右側のタブを閉じる", Cmd::TabCloseRight(i8), i + 1 < n),
            Item::Sep,
            item("新しいウィンドウに移動", Cmd::TabDetach(i8), true),
            Item::Sep,
            item("パスをコピー", Cmd::TabCopyPath(i8), has_path),
            item("エクスプローラーで表示", Cmd::TabReveal(i8), has_path),
        ];
        self.popup_and_exec(x, y, items);
    }

    /// 右クリックメニューのうち、タブと閲覧ビューの項目の実行
    pub fn ctx_exec(&mut self, c: Cmd) {
        match c {
            Cmd::TabClose(i) => {
                self.close_tab(i as usize);
            }
            Cmd::TabCloseOthers(i) => {
                let keep = self.docs.get(i as usize).map(|d| d.id);
                let ids: Vec<u32> = self
                    .docs
                    .iter()
                    .map(|d| d.id)
                    .filter(|id| Some(*id) != keep)
                    .collect();
                for id in ids {
                    let Some(idx) = self.docs.iter().position(|d| d.id == id) else {
                        continue;
                    };
                    if !self.close_tab(idx) {
                        break; // 保存の確認で取り消された
                    }
                }
            }
            Cmd::TabCloseRight(i) => {
                let ids: Vec<u32> = self
                    .docs
                    .iter()
                    .skip(i as usize + 1)
                    .map(|d| d.id)
                    .collect();
                for id in ids {
                    let Some(idx) = self.docs.iter().position(|d| d.id == id) else {
                        continue;
                    };
                    if !self.close_tab(idx) {
                        break;
                    }
                }
            }
            Cmd::TabDetach(i) => self.detach_tab(i as usize, None),
            Cmd::TabCopyPath(i) => {
                if let Some(p) = self.docs.get(i as usize).and_then(|d| d.path.clone()) {
                    self.set_clipboard(&p.display().to_string());
                    self.flash("パスをコピーしました");
                }
            }
            Cmd::TabReveal(i) => {
                if let Some(p) = self.docs.get(i as usize).and_then(|d| d.path.clone()) {
                    let _ = std::process::Command::new(sobapad_core::explorer::system_exe(
                        "explorer.exe",
                    ))
                    .arg(format!("/select,{}", p.display()))
                    .spawn();
                }
            }
            Cmd::MdCopy => self.md_copy(),
            Cmd::MdSelectAll => {
                let n = self.doc().len_chars();
                self.md.borrow_mut().selection = Some((0, n));
                self.invalidate();
            }
            Cmd::MdLinkOpen => {
                if let Some(u) = self.md_ctx_link.take() {
                    self.md_open_link(&u);
                }
            }
            Cmd::MdLinkCopy => {
                if let Some(u) = self.md_ctx_link.take() {
                    self.set_clipboard(&u);
                    self.flash("リンクのアドレスをコピーしました");
                }
            }
            _ => {}
        }
    }
}
