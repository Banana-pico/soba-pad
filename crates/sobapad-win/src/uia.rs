//! UI Automation(アクセシビリティ)。スクリーンリーダーなどの支援技術に、本文を「編集コントロール」として見せる。
//! 提供するもの: 名前(タブの題名)・値(本文)・テキストパターン(範囲の取得・移動・選択)・選択変更の通知。
//! 呼び出しは COM のスレッドモデル(UseComThreading)でメインスレッドへ回り、アプリの状態は `with` 経由で読む。

use std::cell::RefCell;

use ropey::Rope;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Com::{SAFEARRAY, SAFEARRAYBOUND};
use windows::Win32::System::Ole::{SafeArrayCreate, SafeArrayPutElement};
use windows::Win32::System::Variant::{VARIANT, VT_R8, VT_UNKNOWN};
use windows::Win32::UI::Accessibility::*;
use windows::core::{
    BOOL, BSTR, IUnknown, IUnknownImpl, Interface, PCWSTR, Ref, Result, implement,
};

use crate::app::App;

// ---------------- 位置計算(純粋なロジック) ----------------

/// UIA の TextUnit(0 文字 / 1 書式 / 2 語 / 3 行 / 4 段落 / 5 ページ / 6 文書)を単純化したもの
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Unit {
    Char,
    Word,
    Line,
    Doc,
}

fn unit_of(u: TextUnit) -> Unit {
    match u.0 {
        0 => Unit::Char,
        2 => Unit::Word,
        3 | 4 | 1 => Unit::Line,
        _ => Unit::Doc,
    }
}

fn class(c: char) -> u8 {
    if c.is_whitespace() {
        0
    } else if c.is_alphanumeric() || c == '_' {
        1
    } else {
        2
    }
}

/// `pos` を含む単位の [開始, 終了)
pub fn unit_bounds(r: &Rope, pos: usize, u: Unit) -> (usize, usize) {
    let len = r.len_chars();
    let pos = pos.min(len);
    match u {
        Unit::Doc => (0, len),
        Unit::Char => (pos, (pos + 1).min(len)),
        Unit::Line => {
            let l = r.char_to_line(pos);
            let end = if l + 1 < r.len_lines() {
                r.line_to_char(l + 1)
            } else {
                len
            };
            (r.line_to_char(l), end)
        }
        Unit::Word => {
            if pos >= len {
                return (len, len);
            }
            let k = class(r.char(pos));
            let mut s = pos;
            while s > 0 && class(r.char(s - 1)) == k {
                s -= 1;
            }
            let mut e = pos + 1;
            while e < len && class(r.char(e)) == k {
                e += 1;
            }
            (s, e)
        }
    }
}

/// `pos` から単位 1 つ分だけ前(`forward`)または後ろへ動いた位置
pub fn step(r: &Rope, pos: usize, u: Unit, forward: bool) -> usize {
    let len = r.len_chars();
    if forward {
        if pos >= len {
            return len;
        }
        match u {
            Unit::Char => pos + 1,
            Unit::Doc => len,
            _ => unit_bounds(r, pos, u).1,
        }
    } else {
        if pos == 0 {
            return 0;
        }
        match u {
            Unit::Char => pos - 1,
            Unit::Doc => 0,
            _ => unit_bounds(r, pos - 1, u).0,
        }
    }
}

/// `count` 単位ぶん動かす(負なら後ろへ)。実際に動いた単位数と新しい位置を返す
pub fn step_n(r: &Rope, mut pos: usize, u: Unit, count: i32) -> (i32, usize) {
    let mut moved = 0;
    for _ in 0..count.unsigned_abs() {
        let next = step(r, pos, u, count > 0);
        if next == pos {
            break;
        }
        pos = next;
        moved += 1;
    }
    (if count < 0 { -moved } else { moved }, pos)
}

// ---------------- 状態へのアクセス ----------------

fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Result<R> {
    crate::with(f).ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))
}

fn variant_i4(v: i32) -> VARIANT {
    VARIANT::from(v)
}

fn safearray_of_unknowns(items: &[IUnknown]) -> *mut SAFEARRAY {
    unsafe {
        let sa = SafeArrayCreate(
            VT_UNKNOWN,
            1,
            &SAFEARRAYBOUND {
                cElements: items.len() as u32,
                lLbound: 0,
            },
        );
        for (i, it) in items.iter().enumerate() {
            let idx = i as i32;
            let _ = SafeArrayPutElement(sa, &idx, it.as_raw());
        }
        sa
    }
}

fn empty_safearray(vt: windows::Win32::System::Variant::VARENUM) -> *mut SAFEARRAY {
    unsafe {
        SafeArrayCreate(
            vt,
            1,
            &SAFEARRAYBOUND {
                cElements: 0,
                lLbound: 0,
            },
        )
    }
}

// ---------------- 要素(本文) ----------------

#[implement(IRawElementProviderSimple, IValueProvider, ITextProvider)]
pub struct DocProvider {
    hwnd: HWND,
}

impl IRawElementProviderSimple_Impl for DocProvider_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions(
            ProviderOptions_ServerSideProvider.0 | ProviderOptions_UseComThreading.0,
        ))
    }

    fn GetPatternProvider(&self, id: UIA_PATTERN_ID) -> Result<IUnknown> {
        if id == UIA_TextPatternId {
            self.to_object().to_interface::<ITextProvider>().cast()
        } else if id == UIA_ValuePatternId {
            self.to_object().to_interface::<IValueProvider>().cast()
        } else {
            Err(windows::Win32::Foundation::E_NOINTERFACE.into())
        }
    }

    fn GetPropertyValue(&self, id: UIA_PROPERTY_ID) -> Result<VARIANT> {
        Ok(if id == UIA_ControlTypePropertyId {
            variant_i4(UIA_EditControlTypeId.0)
        } else if id == UIA_NamePropertyId {
            let name = with_app(|a| a.tab_title(a.active))?;
            VARIANT::from(BSTR::from(name))
        } else if id == UIA_ClassNamePropertyId {
            VARIANT::from(BSTR::from("SobaPadEditor"))
        } else if id == UIA_AutomationIdPropertyId {
            VARIANT::from(BSTR::from("editor"))
        } else if id == UIA_IsKeyboardFocusablePropertyId
            || id == UIA_IsEnabledPropertyId
            || id == UIA_IsContentElementPropertyId
            || id == UIA_IsControlElementPropertyId
        {
            VARIANT::from(true)
        } else if id == UIA_HasKeyboardFocusPropertyId {
            VARIANT::from(
                unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetFocus() } == self.hwnd,
            )
        } else {
            VARIANT::default()
        })
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        unsafe { UiaHostProviderFromHwnd(self.hwnd) }
    }
}

impl IValueProvider_Impl for DocProvider_Impl {
    fn SetValue(&self, _val: &PCWSTR) -> Result<()> {
        Err(windows::Win32::Foundation::E_NOTIMPL.into())
    }

    fn Value(&self) -> Result<BSTR> {
        with_app(|a| {
            let d = a.doc();
            // 巨大な文書では全文を渡さない
            if d.len_chars() <= 1_000_000 {
                BSTR::from(d.rope.to_string())
            } else {
                BSTR::new()
            }
        })
    }

    fn IsReadOnly(&self) -> Result<BOOL> {
        with_app(|a| BOOL::from(a.md_active()))
    }
}

fn range_of(hwnd: HWND, start: usize, end: usize) -> ITextRangeProvider {
    RangeProvider {
        hwnd,
        range: RefCell::new((start.min(end), start.max(end))),
    }
    .into()
}

impl ITextProvider_Impl for DocProvider_Impl {
    fn GetSelection(&self) -> Result<*mut SAFEARRAY> {
        let (a, b) = with_app(|a| a.doc().sel())?;
        let r: IUnknown = range_of(self.hwnd, a, b).cast()?;
        Ok(safearray_of_unknowns(&[r]))
    }

    fn GetVisibleRanges(&self) -> Result<*mut SAFEARRAY> {
        let (a, b) = with_app(|a| {
            let d = a.doc();
            let first = d.top.min(d.line_count().saturating_sub(1));
            let last = (first + a.page_lines()).min(d.line_count());
            let end = if last >= d.line_count() {
                d.len_chars()
            } else {
                d.rope.line_to_char(last)
            };
            (d.rope.line_to_char(first), end)
        })?;
        let r: IUnknown = range_of(self.hwnd, a, b).cast()?;
        Ok(safearray_of_unknowns(&[r]))
    }

    fn RangeFromChild(&self, _child: Ref<IRawElementProviderSimple>) -> Result<ITextRangeProvider> {
        let n = with_app(|a| a.doc().len_chars())?;
        Ok(range_of(self.hwnd, 0, n))
    }

    fn RangeFromPoint(&self, _p: &UiaPoint) -> Result<ITextRangeProvider> {
        let c = with_app(|a| a.doc().caret)?;
        Ok(range_of(self.hwnd, c, c))
    }

    fn DocumentRange(&self) -> Result<ITextRangeProvider> {
        let n = with_app(|a| a.doc().len_chars())?;
        Ok(range_of(self.hwnd, 0, n))
    }

    fn SupportedTextSelection(&self) -> Result<SupportedTextSelection> {
        Ok(SupportedTextSelection_Single)
    }
}

// ---------------- テキストの範囲 ----------------

#[implement(ITextRangeProvider)]
pub struct RangeProvider {
    hwnd: HWND,
    /// 文字位置の (開始, 終了)
    range: RefCell<(usize, usize)>,
}

impl RangeProvider_Impl {
    fn get(&self) -> (usize, usize) {
        *self.range.borrow()
    }
    fn set(&self, s: usize, e: usize) {
        *self.range.borrow_mut() = (s.min(e), s.max(e));
    }
}

fn other(r: &Ref<ITextRangeProvider>) -> Result<(usize, usize)> {
    let r = r
        .as_ref()
        .ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_INVALIDARG))?;
    // 自分の実装の範囲だけを受け付ける(型を検査する)
    let o = r.cast_object_ref::<RangeProvider>()?;
    let v = *o.range.borrow();
    Ok(v)
}

impl ITextRangeProvider_Impl for RangeProvider_Impl {
    fn Clone(&self) -> Result<ITextRangeProvider> {
        let (s, e) = self.get();
        Ok(range_of(self.hwnd, s, e))
    }

    fn Compare(&self, range: Ref<ITextRangeProvider>) -> Result<BOOL> {
        Ok(BOOL::from(self.get() == other(&range)?))
    }

    fn CompareEndpoints(
        &self,
        ep: TextPatternRangeEndpoint,
        target: Ref<ITextRangeProvider>,
        tep: TextPatternRangeEndpoint,
    ) -> Result<i32> {
        let (a, b) = (self.get(), other(&target)?);
        let pick = |r: (usize, usize), e: TextPatternRangeEndpoint| {
            if e == TextPatternRangeEndpoint_Start {
                r.0
            } else {
                r.1
            }
        };
        Ok((pick(a, ep) as i64 - pick(b, tep) as i64).signum() as i32)
    }

    fn ExpandToEnclosingUnit(&self, unit: TextUnit) -> Result<()> {
        let (s, _) = self.get();
        let u = unit_of(unit);
        with_app(|a| {
            let (x, y) = unit_bounds(&a.doc().rope, s, u);
            self.set(x, y);
        })
    }

    fn FindAttribute(
        &self,
        _id: UIA_TEXTATTRIBUTE_ID,
        _val: &VARIANT,
        _back: BOOL,
    ) -> Result<ITextRangeProvider> {
        Err(windows::Win32::Foundation::E_NOTIMPL.into())
    }

    fn FindText(
        &self,
        text: &BSTR,
        backward: BOOL,
        ignorecase: BOOL,
    ) -> Result<ITextRangeProvider> {
        let (s, e) = self.get();
        let needle = text.to_string();
        let hay: String = with_app(|a| {
            let n = a.doc().len_chars();
            let (s, e) = (s.min(n), e.min(n));
            a.doc().rope.slice(s.min(e)..e.max(s)).to_string()
        })?;
        let (h, n) = if ignorecase.as_bool() {
            (hay.to_lowercase(), needle.to_lowercase())
        } else {
            (hay, needle)
        };
        let found = if backward.as_bool() {
            h.rfind(&n)
        } else {
            h.find(&n)
        };
        match found {
            Some(byte) if !n.is_empty() => {
                let from = h[..byte].chars().count();
                Ok(range_of(self.hwnd, s + from, s + from + n.chars().count()))
            }
            _ => Err(windows::Win32::Foundation::E_FAIL.into()),
        }
    }

    fn GetAttributeValue(&self, _id: UIA_TEXTATTRIBUTE_ID) -> Result<VARIANT> {
        // 属性は未対応: 「未対応」を表す予約値を返す
        let v = unsafe { UiaGetReservedNotSupportedValue()? };
        Ok(VARIANT::from(v))
    }

    fn GetBoundingRectangles(&self) -> Result<*mut SAFEARRAY> {
        Ok(empty_safearray(VT_R8))
    }

    fn GetEnclosingElement(&self) -> Result<IRawElementProviderSimple> {
        Ok(DocProvider { hwnd: self.hwnd }.into())
    }

    fn GetText(&self, max: i32) -> Result<BSTR> {
        let (s, e) = self.get();
        with_app(|a| {
            let r = &a.doc().rope;
            let e = if max >= 0 { e.min(s + max as usize) } else { e };
            BSTR::from(
                r.slice(s.min(r.len_chars())..e.min(r.len_chars()))
                    .to_string(),
            )
        })
    }

    fn Move(&self, unit: TextUnit, count: i32) -> Result<i32> {
        let (s, e) = self.get();
        let u = unit_of(unit);
        with_app(|a| {
            let r = &a.doc().rope;
            // 範囲があれば、その先頭の単位から動かし、動かした先の単位 1 つ分にする
            let start = if s == e { s } else { unit_bounds(r, s, u).0 };
            let (moved, pos) = step_n(r, start, u, count);
            if s == e {
                self.set(pos, pos);
            } else {
                self.set(pos, unit_bounds(r, pos, u).1);
            }
            moved
        })
    }

    fn MoveEndpointByUnit(
        &self,
        ep: TextPatternRangeEndpoint,
        unit: TextUnit,
        count: i32,
    ) -> Result<i32> {
        let (s, e) = self.get();
        let u = unit_of(unit);
        with_app(|a| {
            let r = &a.doc().rope;
            if ep == TextPatternRangeEndpoint_Start {
                let (moved, p) = step_n(r, s, u, count);
                self.set(p, e.max(p));
                moved
            } else {
                let (moved, p) = step_n(r, e, u, count);
                self.set(s.min(p), p);
                moved
            }
        })
    }

    fn MoveEndpointByRange(
        &self,
        ep: TextPatternRangeEndpoint,
        target: Ref<ITextRangeProvider>,
        tep: TextPatternRangeEndpoint,
    ) -> Result<()> {
        let t = other(&target)?;
        let p = if tep == TextPatternRangeEndpoint_Start {
            t.0
        } else {
            t.1
        };
        let (s, e) = self.get();
        if ep == TextPatternRangeEndpoint_Start {
            self.set(p, e.max(p));
        } else {
            self.set(s.min(p), p);
        }
        Ok(())
    }

    fn Select(&self) -> Result<()> {
        let (s, e) = self.get();
        with_app(|a| {
            let d = a.doc_mut();
            let n = d.len_chars();
            d.anchor = s.min(n);
            d.caret = e.min(n);
            a.reveal();
            a.invalidate();
        })
    }

    fn AddToSelection(&self) -> Result<()> {
        Err(windows::Win32::Foundation::E_NOTIMPL.into())
    }

    fn RemoveFromSelection(&self) -> Result<()> {
        Err(windows::Win32::Foundation::E_NOTIMPL.into())
    }

    fn ScrollIntoView(&self, _top: BOOL) -> Result<()> {
        let (s, _) = self.get();
        with_app(|a| {
            let d = a.doc_mut();
            let l = d.rope.char_to_line(s.min(d.len_chars()));
            d.top = l;
            d.top_sub = 0;
            a.invalidate();
        })
    }

    fn GetChildren(&self) -> Result<*mut SAFEARRAY> {
        Ok(empty_safearray(VT_UNKNOWN))
    }
}

// ---------------- ウィンドウとの接続 ----------------

thread_local! {
    static PROVIDER: RefCell<Option<IRawElementProviderSimple>> = const { RefCell::new(None) };
}

fn provider(hwnd: HWND) -> IRawElementProviderSimple {
    PROVIDER.with(|p| {
        p.borrow_mut()
            .get_or_insert_with(|| DocProvider { hwnd }.into())
            .clone()
    })
}

/// WM_GETOBJECT: UI Automation からの問い合わせにだけ答える(それ以外は None で既定の処理へ)
pub fn on_getobject(hwnd: HWND, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    (lp.0 as i32 == UiaRootObjectId)
        .then(|| unsafe { UiaReturnRawElementProvider(hwnd, wp, lp, &provider(hwnd)) })
}

impl App {
    /// 一定間隔で呼ぶ: 支援技術が接続していて、選択やタブが変わったら通知する
    pub fn uia_tick(&mut self) {
        if !unsafe { UiaClientsAreListening() }.as_bool() {
            return;
        }
        let d = self.doc();
        let now = (d.id, d.caret, d.anchor);
        if self.uia_last == Some(now) {
            return;
        }
        let tab_changed = self.uia_last.is_none_or(|l| l.0 != now.0);
        self.uia_last = Some(now);
        let p = provider(self.hwnd);
        unsafe {
            if tab_changed {
                let _ = UiaRaiseAutomationEvent(&p, UIA_AutomationFocusChangedEventId);
            }
            let _ = UiaRaiseAutomationEvent(&p, UIA_Text_TextSelectionChangedEventId);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_and_steps_follow_characters_words_and_lines() {
        let r = Rope::from_str("hello world\nsecond line\n");
        assert_eq!(unit_bounds(&r, 2, Unit::Word), (0, 5));
        assert_eq!(unit_bounds(&r, 5, Unit::Word), (5, 6)); // 空白
        assert_eq!(unit_bounds(&r, 14, Unit::Line), (12, 24));
        assert_eq!(unit_bounds(&r, 3, Unit::Doc), (0, r.len_chars()));
        assert_eq!(step_n(&r, 0, Unit::Word, 2), (2, 6));
        assert_eq!(step_n(&r, 8, Unit::Line, 1), (1, 12));
        assert_eq!(step_n(&r, 8, Unit::Line, -1), (-1, 0));
        // 端では動かせた数だけ返す
        assert_eq!(step_n(&r, 22, Unit::Char, 10).0, 2);
        assert_eq!(step_n(&r, 2, Unit::Char, -10), (-2, 0));
    }
}
