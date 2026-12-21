//! ステータスバーの幅への追従。狭くなったら (1) 短い表記に切り替え、(2) それでも足りなければ
//! 重要度の低い項目から「⋯」ボタンのメニューへ畳む。縦書きや文字の見切れは起こさない。

use windows::Win32::Graphics::DirectWrite::*;

use crate::app::{App, StatusHit};

pub struct Entry {
    pub full: String,
    pub short: String,
    pub hit: Option<StatusHit>,
    /// 畳む順(小さいほど先に畳む)。0 は畳まない
    pub hide: u8,
    /// アイコンフォントのグリフとして描く
    pub glyph: bool,
    /// 左寄せの「状態」グループか(false なら右寄せの「操作」ボタン)
    pub left: bool,
}

impl Entry {
    pub fn new(full: &str, short: &str, hit: Option<StatusHit>, hide: u8) -> Entry {
        Entry {
            full: full.into(),
            short: short.into(),
            hit,
            hide,
            glyph: false,
            left: false,
        }
    }

    pub fn label(&self, short: bool) -> &str {
        if short { &self.short } else { &self.full }
    }
}

pub struct Plan {
    /// 状態(左)・操作(右)それぞれが短い表記か
    pub short_left: bool,
    pub short_right: bool,
    /// 畳む項目の番号(元の並びのまま)
    pub hidden: Vec<usize>,
}

impl Plan {
    pub fn short_of(&self, e: &Entry) -> bool {
        if e.left {
            self.short_left
        } else {
            self.short_right
        }
    }
}

/// 幅 `avail` に収まる表示を決める。`width(項目, 短い表記か)` は項目の幅、`more_w` は「⋯」ボタンの幅。
/// 状態(左)は読み取る情報なので最後まで守り、操作(右)から先に縮める:
///   1. 操作を短い表記に → 2. 操作を重要度の低い順に「⋯」へ畳む → 3. 状態を短い表記に →
///   4. 状態の中の重要度の低い項目(文字数・言語)も「⋯」へ畳む
pub fn plan(
    entries: &[Entry],
    avail: f32,
    gap: f32,
    more_w: f32,
    width: &dyn Fn(&Entry, bool) -> f32,
) -> Plan {
    let total = |sl: bool, sr: bool, hidden: &[usize]| -> f32 {
        let mut n = 0usize;
        let mut w = 0.0;
        for (i, e) in entries.iter().enumerate() {
            if !hidden.contains(&i) {
                w += width(e, if e.left { sl } else { sr });
                n += 1;
            }
        }
        if !hidden.is_empty() {
            w += more_w;
            n += 1;
        }
        w + gap * n.saturating_sub(1) as f32
    };
    let done = |sl, sr, hidden: Vec<usize>| Plan {
        short_left: sl,
        short_right: sr,
        hidden,
    };
    for (sl, sr) in [(false, false), (false, true)] {
        if total(sl, sr, &[]) <= avail {
            return done(sl, sr, vec![]);
        }
    }
    let order = |left: bool| -> Vec<usize> {
        let mut v: Vec<usize> = (0..entries.len())
            .filter(|&i| entries[i].hide > 0 && entries[i].left == left)
            .collect();
        v.sort_by_key(|&i| entries[i].hide);
        v
    };
    let mut hidden: Vec<usize> = Vec::new();
    for i in order(false) {
        hidden.push(i);
        if total(false, true, &hidden) <= avail {
            hidden.sort_unstable();
            return done(false, true, hidden);
        }
    }
    if total(true, true, &hidden) <= avail {
        hidden.sort_unstable();
        return done(true, true, hidden);
    }
    for i in order(true) {
        hidden.push(i);
        if total(true, true, &hidden) <= avail {
            break;
        }
    }
    hidden.sort_unstable();
    done(true, true, hidden)
}

/// Markdown の編集ビュー/閲覧ビューの表示。両方を並べ、現在の側を色で強調する
pub const MD_EDIT: &str = "編集";
pub const MD_VIEW: &str = "閲覧";
pub const MD_SEP: &str = " | ";

/// (全文, 短い表記)。全文は両方のモード名、短い表記は現在のモード名(切り替え先ではない)
pub fn md_mode_labels(view_on: bool) -> (String, &'static str) {
    (
        format!("{MD_EDIT}{MD_SEP}{MD_VIEW}"),
        if view_on { MD_VIEW } else { MD_EDIT },
    )
}

/// 「⋯」メニューに畳まれたときの項目名(色で現状を示せないので、操作として書く)
pub fn md_switch_label(view_on: bool) -> &'static str {
    if view_on {
        "編集ビューに切り替え"
    } else {
        "閲覧ビューに切り替え"
    }
}

/// 一時メッセージの表示時間(ミリ秒)とタイマー ID
const MSG_TIMER: usize = 5;
const MSG_MS: u32 = 4000;

impl App {
    /// ステータスバーに一時メッセージを出す(現行版の flash 相当)
    pub fn flash(&mut self, text: &str) {
        self.msg = text.to_string();
        unsafe {
            windows::Win32::UI::WindowsAndMessaging::SetTimer(
                Some(self.hwnd),
                MSG_TIMER,
                MSG_MS,
                None,
            );
        }
        self.invalidate();
    }

    /// メッセージのタイマー。該当すれば true
    pub fn msg_timer(&mut self, id: usize) -> bool {
        if id != MSG_TIMER {
            return false;
        }
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(Some(self.hwnd), MSG_TIMER);
        }
        self.msg.clear();
        self.invalidate();
        true
    }

    pub(crate) fn glyph_layout(&self, s: &str) -> IDWriteTextLayout {
        let u: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            self.g
                .dw
                .as_ref()
                .unwrap()
                .CreateTextLayout(&u, self.g.glyph_fmt.as_ref().unwrap(), 1000.0, 100.0)
                .unwrap()
        }
    }

    pub(crate) fn status_w(&self, e: &Entry, short: bool) -> f32 {
        if e.glyph {
            let mut m = DWRITE_TEXT_METRICS::default();
            unsafe {
                let _ = self.glyph_layout(e.label(short)).GetMetrics(&mut m);
            }
            m.width
        } else {
            self.ui_width(e.label(short))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(s: &str, short: &str, hide: u8, left: bool) -> Entry {
        let mut x = Entry::new(s, short, None, hide);
        x.left = left;
        x
    }

    fn w(e: &Entry, short: bool) -> f32 {
        e.label(short).chars().count() as f32 * 10.0
    }

    #[test]
    fn md_mode_shows_the_current_mode_not_the_destination() {
        // 全文は両方を並べる(強調は描画側)。短い表記は「いまのモード」
        assert_eq!(md_mode_labels(false), ("編集 | 閲覧".to_string(), "編集"));
        assert_eq!(md_mode_labels(true), ("編集 | 閲覧".to_string(), "閲覧"));
        // 畳まれたメニューでは操作(切り替え先)を明記する
        assert_eq!(md_switch_label(false), "閲覧ビューに切り替え");
        assert_eq!(md_switch_label(true), "編集ビューに切り替え");
    }

    #[test]
    fn actions_shrink_and_fold_before_status_and_status_keeps_its_full_labels_longest() {
        // 状態: SSSSSS(短 SS, 畳める 5)と PPPPPP(短 PP, 畳まない)。操作: aaaaaa(短 aa, 1)、bbbbbb(短 bb, 2)
        let v = vec![
            e("SSSSSS", "SS", 5, true),
            e("PPPPPP", "PP", 0, true),
            e("aaaaaa", "aa", 1, false),
            e("bbbbbb", "bb", 2, false),
        ];
        // 全部: 240 + 隙間 30 = 270
        let p = plan(&v, 270.0, 10.0, 10.0, &w);
        assert!(!p.short_left && !p.short_right && p.hidden.is_empty());
        // 操作だけ短く: 120 + 40 + 30 = 190
        let p = plan(&v, 200.0, 10.0, 10.0, &w);
        assert!(!p.short_left && p.short_right && p.hidden.is_empty());
        // 操作を畳む(a → b の順)。状態は全文のまま: 120 + b(20) + ⋯(10) + 隙間 30 = 180
        let p = plan(&v, 185.0, 10.0, 10.0, &w);
        assert!(!p.short_left && p.hidden == [2]);
        let p = plan(&v, 160.0, 10.0, 10.0, &w);
        assert!(!p.short_left && p.hidden == [2, 3]);
        // 操作を全部畳んでも足りない: 状態を短くする(SS PP ⋯ = 50 + 20)
        let p = plan(&v, 90.0, 10.0, 10.0, &w);
        assert!(p.short_left && p.hidden == [2, 3]);
        // さらに狭い: 畳める状態項目も畳む。畳まない項目は残る
        let p = plan(&v, 50.0, 10.0, 10.0, &w);
        assert_eq!(p.hidden, [0, 2, 3]);
    }
}
