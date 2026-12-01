//! Input mode indicator: a language bar button registered as
//! `GUID_LBI_INPUTMODE`, which Windows shows in the taskbar ("あ" / "A").
//! Clicking it toggles the IME on and off.

use std::cell::{Cell, RefCell};

use windows::Win32::Foundation::{E_INVALIDARG, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, BITMAPINFOHEADER, CreateBitmap, CreateCompatibleDC, CreateDIBSection,
    CreateFontW, DIB_RGB_COLORS, DT_CENTER, DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject,
    DrawTextW, FW_BOLD, HGDIOBJ, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::UI::TextServices::{
    GUID_LBI_INPUTMODE, ITfLangBarItem, ITfLangBarItem_Impl, ITfLangBarItemButton,
    ITfLangBarItemButton_Impl, ITfLangBarItemSink, ITfMenu, ITfSource, ITfSource_Impl,
    TF_LANGBARITEMINFO, TF_LBI_ICON, TF_LBI_STYLE_BTN_MENU, TF_LBI_STYLE_SHOWNINTRAY,
    TF_LBI_TEXT, TF_LBI_TOOLTIP, TF_LBMENUF_CHECKED, TF_LBMENUF_RADIOCHECKED,
    TF_LBMENUF_SEPARATOR, TfLBIClick,
};
use windows::Win32::Graphics::Gdi::HBITMAP;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, GetSystemMetrics, HICON, ICONINFO, SM_CXSMICON,
};
use windows_core::{BSTR, GUID, IUnknown, Interface, Ref, Result, implement, w};

use crate::CLSID_SWEET_IME;

const SINK_COOKIE: u32 = 0x5357_4545;
// olectl.h
const CONNECT_E_NOCONNECTION: windows_core::HRESULT = windows_core::HRESULT(0x8004_0200_u32 as i32);
const CONNECT_E_ADVISELIMIT: windows_core::HRESULT = windows_core::HRESULT(0x8004_0201_u32 as i32);
const CONNECT_E_CANNOTCONNECT: windows_core::HRESULT = windows_core::HRESULT(0x8004_0202_u32 as i32);

/// Menu commands (the identifiers passed to `OnMenuSelect`).
pub const MENU_ROMAN: u32 = 1;
pub const MENU_DIRECT: u32 = 2;
pub const MENU_PRIVATE: u32 = 3;
pub const MENU_SETTINGS: u32 = 4;
pub const MENU_ABOUT: u32 = 5;

struct MenuEntry {
    id: u32,
    label: &'static str,
    flags: u32,
}

/// The taskbar menu: input modes as a radio pair, the private-mode switch,
/// then the settings app. `open` is the IME on/off state.
fn menu_entries(open: bool, private: bool) -> [MenuEntry; 7] {
    let radio = |checked: bool| if checked { TF_LBMENUF_RADIOCHECKED } else { 0 };
    let check = |checked: bool| if checked { TF_LBMENUF_CHECKED } else { 0 };
    [
        MenuEntry { id: MENU_ROMAN, label: "ローマ字", flags: radio(open) },
        MenuEntry { id: MENU_DIRECT, label: "直接入力", flags: radio(!open) },
        MenuEntry { id: 0, label: "", flags: TF_LBMENUF_SEPARATOR },
        MenuEntry { id: MENU_PRIVATE, label: "プライベートモード", flags: check(private) },
        MenuEntry { id: 0, label: "", flags: TF_LBMENUF_SEPARATOR },
        MenuEntry { id: MENU_SETTINGS, label: "設定", flags: 0 },
        MenuEntry { id: MENU_ABOUT, label: "Sweet IME について", flags: 0 },
    ]
}

#[implement(ITfLangBarItemButton, ITfLangBarItem, ITfSource)]
pub struct ModeButton {
    open: Cell<bool>,
    private: Cell<bool>,
    sink: RefCell<Option<ITfLangBarItemSink>>,
    on_menu: RefCell<Option<Box<dyn Fn(u32)>>>,
}

impl ModeButton {
    pub fn new(open: bool, private: bool, on_menu: impl Fn(u32) + 'static) -> Self {
        Self {
            open: Cell::new(open),
            private: Cell::new(private),
            sink: RefCell::new(None),
            on_menu: RefCell::new(Some(Box::new(on_menu))),
        }
    }

    /// Updates the shown mode and notifies the language bar.
    pub fn set_open(&self, open: bool) {
        if self.open.replace(open) == open {
            return;
        }
        self.notify();
    }

    /// Updates the private-mode marker and notifies the language bar.
    pub fn set_private(&self, private: bool) {
        if self.private.replace(private) == private {
            return;
        }
        self.notify();
    }

    fn notify(&self) {
        let sink = self.sink.borrow().clone();
        if let Some(sink) = sink {
            unsafe {
                let _ = sink.OnUpdate(TF_LBI_ICON | TF_LBI_TEXT | TF_LBI_TOOLTIP);
            }
        }
    }

    /// Drops the menu handler (it references the text service).
    pub fn detach(&self) {
        self.on_menu.borrow_mut().take();
        self.sink.borrow_mut().take();
    }

    fn label(&self) -> &'static str {
        if self.open.get() { "あ" } else { "A" }
    }
}

impl ITfLangBarItem_Impl for ModeButton_Impl {
    fn GetInfo(&self, pinfo: *mut TF_LANGBARITEMINFO) -> Result<()> {
        if pinfo.is_null() {
            return Err(E_INVALIDARG.into());
        }
        let mut desc = [0u16; 32];
        for (d, s) in desc.iter_mut().zip("Sweet IME input mode".encode_utf16()) {
            *d = s;
        }
        unsafe {
            *pinfo = TF_LANGBARITEMINFO {
                clsidService: CLSID_SWEET_IME,
                guidItem: GUID_LBI_INPUTMODE,
                dwStyle: TF_LBI_STYLE_BTN_MENU | TF_LBI_STYLE_SHOWNINTRAY,
                ulSort: 0,
                szDescription: desc,
            };
        }
        Ok(())
    }

    fn GetStatus(&self) -> Result<u32> {
        Ok(0)
    }

    fn Show(&self, _fshow: windows_core::BOOL) -> Result<()> {
        Ok(())
    }

    fn GetTooltipString(&self) -> Result<BSTR> {
        let mut text = if self.open.get() {
            "ひらがな (Sweet IME)"
        } else {
            "半角英数 (Sweet IME)"
        }
        .to_string();
        if self.private.get() {
            text.push_str("・プライベートモード");
        }
        text.push_str("・クリックでメニュー");
        Ok(BSTR::from(text))
    }
}

impl ITfLangBarItemButton_Impl for ModeButton_Impl {
    fn OnClick(&self, _click: TfLBIClick, _pt: &POINT, _area: *const RECT) -> Result<()> {
        // A TF_LBI_STYLE_BTN_MENU item opens InitMenu instead.
        Ok(())
    }

    fn InitMenu(&self, pmenu: Ref<ITfMenu>) -> Result<()> {
        let menu = pmenu.ok()?;
        for entry in menu_entries(self.open.get(), self.private.get()) {
            let text: Vec<u16> = entry.label.encode_utf16().collect();
            unsafe {
                menu.AddMenuItem(
                    entry.id,
                    entry.flags,
                    HBITMAP::default(),
                    HBITMAP::default(),
                    &text,
                    std::ptr::null_mut(),
                )?;
            }
        }
        Ok(())
    }

    fn OnMenuSelect(&self, wid: u32) -> Result<()> {
        crate::guard(|| {
            // Take the handler out while calling it: it re-enters set_open.
            let f = self.on_menu.borrow_mut().take();
            if let Some(f) = f {
                f(wid);
                let mut slot = self.on_menu.borrow_mut();
                if slot.is_none() {
                    *slot = Some(f);
                }
            }
            Ok(())
        })
    }

    fn GetIcon(&self) -> Result<HICON> {
        // The caller owns (and destroys) the returned icon.
        make_icon(self.label(), self.private.get())
    }

    fn GetText(&self) -> Result<BSTR> {
        Ok(BSTR::from(self.label()))
    }
}

impl ITfSource_Impl for ModeButton_Impl {
    fn AdviseSink(&self, riid: *const GUID, punk: Ref<IUnknown>) -> Result<u32> {
        if riid.is_null() || unsafe { *riid } != ITfLangBarItemSink::IID {
            return Err(CONNECT_E_CANNOTCONNECT.into());
        }
        if self.sink.borrow().is_some() {
            return Err(CONNECT_E_ADVISELIMIT.into());
        }
        let sink: ITfLangBarItemSink = punk.ok()?.cast()?;
        *self.sink.borrow_mut() = Some(sink);
        Ok(SINK_COOKIE)
    }

    fn UnadviseSink(&self, cookie: u32) -> Result<()> {
        if cookie != SINK_COOKIE || self.sink.try_borrow_mut().ok().and_then(|mut s| s.take()).is_none() {
            return Err(CONNECT_E_NOCONNECTION.into());
        }
        Ok(())
    }
}

/// Whether the taskbar uses the light theme (dark glyph needed).
fn light_taskbar() -> bool {
    crate::candidate_window::read_dword(
        w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
        w!("SystemUsesLightTheme"),
    )
    .is_some_and(|v| v != 0)
}

/// Renders `text` into a small-icon-sized HICON with an alpha channel.
fn make_icon(text: &str, private: bool) -> Result<HICON> {
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16);
    let fg: u32 = if light_taskbar() { 0x00_00_00 } else { 0xFF_FF_FF };
    unsafe {
        let dc = CreateCompatibleDC(None);
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: -size, // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let color = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)?;
        let old_bmp = SelectObject(dc, HGDIOBJ(color.0));
        // GDI text has no alpha: draw white on black and use the coverage
        // as alpha.
        let font = CreateFontW(
            -(size * 15 / 16), 0, 0, 0, FW_BOLD.0 as i32, 0, 0, 0, DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, ANTIALIASED_QUALITY, 0,
            w!("Yu Gothic UI"),
        );
        let old_font = SelectObject(dc, HGDIOBJ(font.0));
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, windows::Win32::Foundation::COLORREF(0xFF_FF_FF));
        let mut rc = RECT { left: 0, top: 0, right: size, bottom: size };
        let mut wtext: Vec<u16> = text.encode_utf16().collect();
        DrawTextW(dc, &mut wtext, &mut rc, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
        let px = std::slice::from_raw_parts_mut(bits as *mut u32, (size * size) as usize);
        for p in px.iter_mut() {
            let r = (*p >> 16) & 0xFF;
            let g = (*p >> 8) & 0xFF;
            let b = *p & 0xFF;
            let a = r.max(g).max(b);
            *p = (a << 24) | fg;
        }
        if private {
            // A red corner dot marks private mode without hiding the mode glyph.
            let radius = (size as f32 * 0.2).max(2.0);
            let center = (size as f32 - radius - 0.5, size as f32 - radius - 0.5);
            crate::pixels::paint_private_dot(px, size, size, center, radius, false);
        }
        SelectObject(dc, old_font);
        SelectObject(dc, old_bmp);
        let _ = DeleteObject(HGDIOBJ(font.0));
        let _ = DeleteDC(dc);
        let mask = CreateBitmap(size, size, 1, 1, None);
        let info = ICONINFO { fIcon: true.into(), xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
        let icon = CreateIconIndirect(&info);
        let _ = DeleteObject(HGDIOBJ(mask.0));
        let _ = DeleteObject(HGDIOBJ(color.0));
        icon
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;
    use windows::Win32::UI::TextServices::{
        ITfLangBarItemSink_Impl, ITfMenu_Impl, TF_LBI_STYLE_BTN_MENU, TF_LBI_CLK_LEFT,
    };
    use windows_core::{ComObject, OutRef, PCWSTR};

    #[implement(ITfLangBarItemSink)]
    struct Sink(Rc<Cell<u32>>);

    impl ITfLangBarItemSink_Impl for Sink_Impl {
        fn OnUpdate(&self, flags: u32) -> Result<()> {
            self.0.set(self.0.get() | flags);
            Ok(())
        }
    }

    #[implement(ITfMenu)]
    struct RecordingMenu(Rc<RefCell<Vec<(u32, u32, String)>>>);

    impl ITfMenu_Impl for RecordingMenu_Impl {
        fn AddMenuItem(
            &self,
            uid: u32,
            dwflags: u32,
            _hbmp: HBITMAP,
            _hbmpmask: HBITMAP,
            pch: &PCWSTR,
            cch: u32,
            _ppmenu: OutRef<ITfMenu>,
        ) -> Result<()> {
            let text = if pch.is_null() || cch == 0 {
                String::new()
            } else {
                let wide = unsafe { std::slice::from_raw_parts(pch.0, cch as usize) };
                String::from_utf16_lossy(wide)
            };
            self.0.borrow_mut().push((uid, dwflags, text));
            Ok(())
        }
    }

    #[test]
    fn init_menu_adds_the_taskbar_items() {
        let recorded = Rc::new(RefCell::new(Vec::new()));
        let menu: ITfMenu = RecordingMenu(recorded.clone()).into();
        let obj = ComObject::new(ModeButton::new(true, false, |_| {}));
        let button: ITfLangBarItemButton = obj.to_interface();
        unsafe {
            button.InitMenu(&menu).unwrap();
        }
        let items = recorded.borrow();
        assert_eq!(items.len(), 7);
        assert_eq!(items[0], (MENU_ROMAN, TF_LBMENUF_RADIOCHECKED, "ローマ字".into()));
        assert_eq!(items[1].0, MENU_DIRECT);
        assert_eq!(items[2].1, TF_LBMENUF_SEPARATOR);
        assert_eq!(items[3], (MENU_PRIVATE, 0, "プライベートモード".into()));
        assert_eq!(items[5].2, "設定");
        assert_eq!(items[6].2, "Sweet IME について");
    }

    #[test]
    fn button_reports_mode_and_notifies() {
        let chosen = Rc::new(Cell::new(0));
        let c2 = chosen.clone();
        let obj = ComObject::new(ModeButton::new(true, false, move |id| c2.set(id)));
        let button: ITfLangBarItemButton = obj.to_interface();
        unsafe {
            let mut info = TF_LANGBARITEMINFO::default();
            button.GetInfo(&mut info).unwrap();
            assert_eq!(info.guidItem, GUID_LBI_INPUTMODE);
            assert_eq!(info.clsidService, CLSID_SWEET_IME);
            assert_ne!(info.dwStyle & TF_LBI_STYLE_BTN_MENU, 0);
            assert_eq!(button.GetText().unwrap().to_string(), "あ");

            let updates = Rc::new(Cell::new(0));
            let sink: ITfLangBarItemSink = Sink(updates.clone()).into();
            let src: ITfSource = button.cast().unwrap();
            let cookie = src.AdviseSink(&ITfLangBarItemSink::IID, &sink).unwrap();
            obj.set_open(false);
            assert_eq!(button.GetText().unwrap().to_string(), "A");
            assert_ne!(updates.get() & TF_LBI_ICON, 0);

            // A menu button ignores clicks; the shell calls InitMenu instead.
            button.OnClick(TF_LBI_CLK_LEFT, POINT::default(), &RECT::default()).unwrap();
            button.OnMenuSelect(MENU_SETTINGS).unwrap();
            assert_eq!(chosen.get(), MENU_SETTINGS);
            src.UnadviseSink(cookie).unwrap();
            obj.detach();
            button.OnMenuSelect(MENU_ABOUT).unwrap();
            assert_eq!(chosen.get(), MENU_SETTINGS);
        }
    }

    #[test]
    fn menu_checks_the_mode_and_private_switch() {
        let open = menu_entries(true, false);
        assert_eq!(open[0].id, MENU_ROMAN);
        assert_ne!(open[0].flags & TF_LBMENUF_RADIOCHECKED, 0);
        assert_eq!(open[1].flags & TF_LBMENUF_RADIOCHECKED, 0);
        assert_eq!(open[2].flags, TF_LBMENUF_SEPARATOR);
        assert_eq!(open[3].id, MENU_PRIVATE);
        assert_eq!(open[3].flags & TF_LBMENUF_CHECKED, 0);
        assert_eq!(open[5].label, "設定");
        assert_eq!(open[6].id, MENU_ABOUT);

        let closed = menu_entries(false, true);
        assert_eq!(closed[0].flags & TF_LBMENUF_RADIOCHECKED, 0);
        assert_ne!(closed[1].flags & TF_LBMENUF_RADIOCHECKED, 0);
        assert_ne!(closed[3].flags & TF_LBMENUF_CHECKED, 0);
    }

    #[test]
    fn icon_renders_glyph() {
        for (t, private) in [("あ", false), ("A", false), ("あ", true)] {
            let icon = super::make_icon(t, private).expect("icon");
            assert!(!icon.is_invalid());
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::DestroyIcon(icon);
            }
        }
    }
}




