//! タブ列のレイアウト計算・横スクロール・クリック・一覧メニュー。

use crate::app::App;

pub struct TabBox {
    pub x0: f32,
    pub x1: f32,
    /// × ボタンの左端
    pub close0: f32,
}

impl App {
    pub fn tab_title(&self, i: usize) -> String {
        let d = &self.docs[i];
        if d.dirty {
            format!("\u{25cf} {}", d.title())
        } else {
            d.title()
        }
    }

    /// 各タブの幅(タブ同士の間隔 2px は含まない)
    fn tab_widths(&self) -> Vec<f32> {
        let sc = self.g.scale;
        // × ボタンの幅 = 「×」の幅 + 左右の余白 4px
        let close_w = self.ui_width("\u{00d7}") + 8.0 * sc;
        (0..self.docs.len())
            .map(|i| 10.0 * sc + self.ui_width(&self.tab_title(i)) + 6.0 * sc + close_w + 10.0 * sc)
            .collect()
    }

    pub fn tab_layout(&self) -> Vec<TabBox> {
        let sc = self.g.scale;
        let mut x = self.tab_left() - self.tab_scroll;
        let close_w = self.ui_width("\u{00d7}") + 8.0 * sc;
        self.tab_widths()
            .into_iter()
            .map(|w| {
                let b = TabBox {
                    x0: x,
                    x1: x + w,
                    close0: x + w - 10.0 * sc - close_w,
                };
                x += w + 2.0 * sc;
                b
            })
            .collect()
    }

    /// タブが並べられる幅に収まらないか(収まらなければ一覧ボタンを出し、横スクロールにする)
    pub fn tabs_overflow(&self) -> bool {
        let sc = self.g.scale;
        let total: f32 = self.tab_widths().iter().map(|w| w + 2.0 * sc).sum::<f32>() - 2.0 * sc;
        let room = self.client_width() - 8.0 * sc - 28.0 * sc - 4.0 * sc - self.tab_left();
        total > room
    }

    /// 新規タブの「+」ボタンの横範囲。最後のタブのすぐ右に置き、タブがあふれたら右端(一覧ボタンの左)に固定する
    pub fn plus_rect(&self) -> (f32, f32) {
        let sc = self.g.scale;
        let w = 28.0 * sc;
        let after = self.tab_layout().last().map_or(self.tab_left(), |b| b.x1) + 4.0 * sc;
        let x0 = after.min(self.client_width() - 8.0 * sc - w - self.tab_list_w());
        (x0, x0 + w)
    }

    /// タブ一覧ボタン(⌄)の幅。タブがあふれていなければ 0
    fn tab_list_w(&self) -> f32 {
        if self.tabs_overflow() {
            28.0 * self.g.scale
        } else {
            0.0
        }
    }

    /// タブ一覧ボタンの横範囲(右端)。タブがあふれていなければ None
    pub fn tab_list_rect(&self) -> Option<(f32, f32)> {
        let w = self.tab_list_w();
        if w == 0.0 {
            return None;
        }
        let x1 = self.client_width() - 8.0 * self.g.scale;
        Some((x1 - w, x1))
    }

    /// 開いているタブの一覧をメニューで出し、選んだタブへ切り替える(タブがあふれて見えないときの入口)
    pub fn tab_list_menu(&mut self) {
        let Some((x0, _)) = self.tab_list_rect() else {
            return;
        };
        let items = (0..self.docs.len())
            .map(|i| crate::menu::Item::Cmd {
                label: self.tab_title(i).replace('&', "&&"),
                cmd: crate::menu::Cmd::TabGo(i.min(u16::MAX as usize) as u16),
                checked: i == self.active,
                enabled: true,
            })
            .collect();
        if let Some(c) = self.popup(x0, self.g.top_px, items, false) {
            self.exec(c);
        }
    }

    /// ☰ の右に並べる保存アイコン(上書き保存・名前を付けて保存)の領域の幅。アイコンフォントが無ければ 0
    pub(crate) fn save_icons_w(&self) -> f32 {
        if self.g.glyph_fmt.is_some() {
            2.0 * 28.0 * self.g.scale
        } else {
            0.0
        }
    }

    /// タブを並べ始める左端(☰ と保存アイコンの右)
    pub fn tab_left(&self) -> f32 {
        50.0 * self.g.scale + self.save_icons_w()
    }

    /// 保存アイコンの横範囲 [(上書き保存), (名前を付けて保存)]。アイコンフォントが無ければ空
    pub fn save_icon_rects(&self) -> Vec<(f32, f32)> {
        if self.g.glyph_fmt.is_none() {
            return vec![];
        }
        let sc = self.g.scale;
        let w = 28.0 * sc;
        let left = 46.0 * sc;
        vec![(left, left + w), (left + w, left + 2.0 * w)]
    }

    /// タブを並べられる右端(「+」ボタンの手前)
    pub fn tab_area_right(&self) -> f32 {
        let sc = self.g.scale;
        self.client_width() - 8.0 * sc - 28.0 * sc - 4.0 * sc - self.tab_list_w()
    }

    /// 横スクロールの範囲(0 〜 はみ出し分)
    fn tab_scroll_max(&self) -> f32 {
        let end = self
            .tab_layout()
            .last()
            .map(|b| b.x1 + self.tab_scroll)
            .unwrap_or(0.0);
        (end - self.tab_area_right()).max(0.0)
    }

    /// タブ列をホイールでスクロールする(マウスがタブ列の上のとき)。処理したら true。
    pub fn tab_wheel(&mut self, rows: isize) -> bool {
        if self.mouse.1 >= self.g.top_px || self.mouse.0 < self.tab_left() {
            return false;
        }
        self.tab_scroll =
            (self.tab_scroll + rows as f32 * 40.0 * self.g.scale).clamp(0.0, self.tab_scroll_max());
        self.invalidate();
        true
    }

    /// 現在のタブが見えるようにスクロールする
    pub fn tab_into_view(&mut self) {
        if self.g.dw.is_none() {
            return;
        }
        if let Some(b) = self.tab_layout().get(self.active) {
            let (l, r) = (b.x0, b.x1);
            if l < self.tab_left() {
                self.tab_scroll -= self.tab_left() - l;
            } else if r > self.tab_area_right() {
                self.tab_scroll += r - self.tab_area_right();
            }
        }
        self.tab_scroll = self.tab_scroll.clamp(0.0, self.tab_scroll_max());
    }

    /// タブ列のクリック。× なら閉じ、それ以外ならそのタブへ切り替える
    pub fn tab_click(&mut self, x: f32) {
        let (p0, p1) = self.plus_rect();
        if x >= p0 && x < p1 {
            self.new_tab();
            return;
        }
        if let Some((a, b)) = self.tab_list_rect()
            && x >= a
            && x < b
        {
            self.tab_list_menu();
            return;
        }
        for (k, (a, b)) in self.save_icon_rects().into_iter().enumerate() {
            if x >= a && x < b {
                self.exec(if k == 0 {
                    crate::menu::Cmd::Save
                } else {
                    crate::menu::Cmd::SaveAs
                });
                return;
            }
        }
        let hit = self
            .tab_layout()
            .iter()
            .position(|b| {
                x >= b.x0 && x < b.x1 && x >= self.tab_left() && x < self.tab_area_right()
            })
            .map(|i| (i, x >= self.tab_layout()[i].close0));
        match hit {
            Some((i, true)) => {
                self.close_tab(i);
            }
            Some((i, false)) => self.switch(i),
            None => {}
        }
    }
}
