//! Input mode indicator: a language bar button registered as
//! `GUID_LBI_INPUTMODE`, which Windows shows in the taskbar ("あ" / "A").
//! Left-clicking toggles the IME on and off; right-clicking opens the menu.

use std::cell::{Cell, RefCell};

use windows::Win32::Foundation::{E_INVALIDARG, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CLIP_DEFAULT_PRECIS, CreateBitmap,
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DEFAULT_CHARSET, DIB_RGB_COLORS, DT_CENTER,
    DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, FW_BOLD, GdiFlush,
    GetMonitorInfoW, HBITMAP, HGDIOBJ, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
    OUT_DEFAULT_PRECIS, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetSystemMetricsForDpi};
use windows::Win32::UI::TextServices::{
    GUID_LBI_INPUTMODE, ITfLangBarItem, ITfLangBarItem_Impl, ITfLangBarItemButton,
    ITfLangBarItemButton_Impl, ITfLangBarItemSink, ITfMenu, ITfSource, ITfSource_Impl,
    TF_LANGBARITEMINFO, TF_LBI_CLK_LEFT, TF_LBI_CLK_RIGHT, TF_LBI_ICON, TF_LBI_STYLE_BTN_BUTTON,
    TF_LBI_STYLE_SHOWNINTRAY, TF_LBI_TEXT, TF_LBI_TOOLTIP, TF_LBMENUF_CHECKED,
    TF_LBMENUF_RADIOCHECKED, TF_LBMENUF_SEPARATOR, TfLBIClick,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
    GetCursorPos, GetForegroundWindow, GetWindowThreadProcessId, HICON, HMENU, ICONINFO,
    InsertMenuItemW, MENU_ITEM_TYPE, MENUITEMINFOW, MFS_CHECKED, MFS_ENABLED, MFT_RADIOCHECK,
    MFT_SEPARATOR, MFT_STRING, MIIM_FTYPE, MIIM_ID, MIIM_STATE, MIIM_STRING, PostMessageW,
    RegisterClassExW, SM_CXSMICON, SetForegroundWindow, TPM_BOTTOMALIGN, TPM_LEFTALIGN,
    TPM_LEFTBUTTON, TPM_NONOTIFY, TPM_RETURNCMD, TrackPopupMenuEx, WM_NULL, WNDCLASSEXW,
    WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows_core::{BSTR, GUID, IUnknown, Interface, PCWSTR, PWSTR, Ref, Result, implement, w};

use crate::CLSID_SWEET_IME;

const SINK_COOKIE: u32 = 0x5357_4545;
// olectl.h
const CONNECT_E_NOCONNECTION: windows_core::HRESULT = windows_core::HRESULT(0x8004_0200_u32 as i32);
const CONNECT_E_CANNOTCONNECT: windows_core::HRESULT =
    windows_core::HRESULT(0x8004_0202_u32 as i32);

const MENU_OWNER_CLASS: PCWSTR = w!("SweetImeMenuOwner");

/// Menu commands shared by the popup menu and `ITfMenu`.
pub const MENU_ROMAN: u32 = 1;
pub const MENU_DIRECT: u32 = 2;
pub const MENU_PRIVATE: u32 = 3;
pub const MENU_SETTINGS: u32 = 4;
pub const MENU_ABOUT: u32 = 5;

/// Events delivered from the taskbar language bar item.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ButtonEvent {
    LeftClick,
    RightClick(POINT),
    Menu(u32),
}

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
        MenuEntry {
            id: MENU_ROMAN,
            label: "ローマ字",
            flags: radio(open),
        },
        MenuEntry {
            id: MENU_DIRECT,
            label: "直接入力",
            flags: radio(!open),
        },
        MenuEntry {
            id: 0,
            label: "",
            flags: TF_LBMENUF_SEPARATOR,
        },
        MenuEntry {
            id: MENU_PRIVATE,
            label: "プライベートモード",
            flags: check(private),
        },
        MenuEntry {
            id: 0,
            label: "",
            flags: TF_LBMENUF_SEPARATOR,
        },
        MenuEntry {
            id: MENU_SETTINGS,
            label: "設定",
            flags: 0,
        },
        MenuEntry {
            id: MENU_ABOUT,
            label: "Sweet IME について",
            flags: 0,
        },
    ]
}

type ButtonHandler = Box<dyn Fn(ButtonEvent)>;

#[implement(ITfLangBarItemButton, ITfLangBarItem, ITfSource)]
pub struct ModeButton {
    open: Cell<bool>,
    private: Cell<bool>,
    detached: Cell<bool>,
    next_cookie: Cell<u32>,
    sinks: RefCell<Vec<(u32, ITfLangBarItemSink)>>,
    on_event: RefCell<Option<ButtonHandler>>,
}

impl ModeButton {
    pub(crate) fn new(open: bool, private: bool, on_event: impl Fn(ButtonEvent) + 'static) -> Self {
        Self {
            open: Cell::new(open),
            private: Cell::new(private),
            detached: Cell::new(false),
            next_cookie: Cell::new(SINK_COOKIE),
            sinks: RefCell::new(Vec::new()),
            on_event: RefCell::new(Some(Box::new(on_event))),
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
        let sinks: Vec<_> = self.sinks.borrow().iter().map(|(_, s)| s.clone()).collect();
        for sink in sinks {
            unsafe {
                let _ = sink.OnUpdate(TF_LBI_ICON | TF_LBI_TEXT | TF_LBI_TOOLTIP);
            }
        }
    }

    /// Drops the event handler (it references the text service).
    pub fn detach(&self) {
        self.detached.set(true);
        self.on_event.borrow_mut().take();
        self.sinks.borrow_mut().clear();
    }

    fn dispatch(&self, event: ButtonEvent) {
        if self.detached.get() {
            return;
        }
        // Take the handler out across the call: left-click re-enters set_open,
        // and right-click runs TrackPopupMenuEx's modal message loop.
        let f = self.on_event.borrow_mut().take();
        if let Some(f) = f {
            f(event);
            if !self.detached.get() {
                let mut slot = self.on_event.borrow_mut();
                if slot.is_none() {
                    *slot = Some(f);
                }
            }
        }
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
                // Windows 8/10/11 Input Indicator requires TF_LBI_STYLE_BTN_BUTTON
                // on GUID_LBI_INPUTMODE and delivers right-clicks via OnClick.
                dwStyle: TF_LBI_STYLE_BTN_BUTTON | TF_LBI_STYLE_SHOWNINTRAY,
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
        text.push_str("・左クリックで切替・右クリックでメニュー");
        Ok(BSTR::from(text))
    }
}

impl ITfLangBarItemButton_Impl for ModeButton_Impl {
    fn OnClick(&self, click: TfLBIClick, pt: &POINT, _area: *const RECT) -> Result<()> {
        crate::guard(|| {
            if click == TF_LBI_CLK_LEFT {
                self.dispatch(ButtonEvent::LeftClick);
            } else if click == TF_LBI_CLK_RIGHT {
                self.dispatch(ButtonEvent::RightClick(*pt));
            }
            Ok(())
        })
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
            self.dispatch(ButtonEvent::Menu(wid));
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
        let sink: ITfLangBarItemSink = punk.ok()?.cast()?;
        let mut cookie = self.next_cookie.get();
        let mut sinks = self.sinks.borrow_mut();
        while cookie == 0 || sinks.iter().any(|(c, _)| *c == cookie) {
            cookie = cookie.wrapping_add(1);
        }
        self.next_cookie.set(cookie.wrapping_add(1));
        sinks.push((cookie, sink));
        Ok(cookie)
    }

    fn UnadviseSink(&self, cookie: u32) -> Result<()> {
        let Ok(mut sinks) = self.sinks.try_borrow_mut() else {
            return Err(CONNECT_E_NOCONNECTION.into());
        };
        let Some(pos) = sinks.iter().position(|(c, _)| *c == cookie) else {
            return Err(CONNECT_E_NOCONNECTION.into());
        };
        sinks.remove(pos);
        Ok(())
    }
}

/// Builds the native Win32 popup menu shown on right-click.
pub(crate) fn build_popup_menu(open: bool, private: bool) -> Result<HMENU> {
    let menu = unsafe { CreatePopupMenu() }?;
    for (pos, entry) in menu_entries(open, private).into_iter().enumerate() {
        let res = if entry.flags & TF_LBMENUF_SEPARATOR != 0 {
            let mii = MENUITEMINFOW {
                cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
                fMask: MIIM_FTYPE,
                fType: MFT_SEPARATOR,
                ..Default::default()
            };
            unsafe { InsertMenuItemW(menu, pos as u32, true, &mii) }
        } else {
            let mut label: Vec<u16> = entry.label.encode_utf16().chain(Some(0)).collect();
            let f_type = MFT_STRING
                | if matches!(entry.id, MENU_ROMAN | MENU_DIRECT) {
                    MFT_RADIOCHECK
                } else {
                    MENU_ITEM_TYPE(0)
                };
            let f_state = if entry.flags & (TF_LBMENUF_RADIOCHECKED | TF_LBMENUF_CHECKED) != 0 {
                MFS_CHECKED
            } else {
                MFS_ENABLED
            };
            let mii = MENUITEMINFOW {
                cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
                fMask: MIIM_ID | MIIM_FTYPE | MIIM_STRING | MIIM_STATE,
                fType: f_type,
                fState: f_state,
                wID: entry.id,
                dwTypeData: PWSTR(label.as_mut_ptr()),
                ..Default::default()
            };
            unsafe { InsertMenuItemW(menu, pos as u32, true, &mii) }
        };
        if let Err(e) = res {
            let _ = unsafe { DestroyMenu(menu) };
            return Err(e);
        }
    }
    Ok(menu)
}

/// Shows the taskbar popup menu at `pt` and returns the selected command ID.
pub(crate) fn track_popup_menu(owner: HWND, pt: POINT, open: bool, private: bool) -> Option<u32> {
    let menu = build_popup_menu(open, private).ok()?;
    let mut pos = POINT::default();
    if unsafe { GetCursorPos(&mut pos) }.is_err() {
        pos = pt;
    }
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let monitor = unsafe { MonitorFromPoint(pos, MONITOR_DEFAULTTONEAREST) };
    if unsafe { GetMonitorInfoW(monitor, &mut mi) }.as_bool() {
        pos.x = pos.x.clamp(mi.rcWork.left, mi.rcWork.right);
    }
    let same_thread = unsafe {
        let fg = GetForegroundWindow();
        !fg.is_invalid() && GetWindowThreadProcessId(fg, None) == GetCurrentThreadId()
    };
    if !same_thread {
        let _ = unsafe { SetForegroundWindow(owner) };
    }
    let flags = TPM_NONOTIFY | TPM_RETURNCMD | TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_LEFTBUTTON;
    let cmd = unsafe { TrackPopupMenuEx(menu, flags.0, pos.x, pos.y, owner, None) };
    unsafe {
        let _ = PostMessageW(Some(owner), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
    }
    u32::try_from(cmd.0).ok().filter(|&id| id != 0)
}

unsafe extern "system" fn menu_owner_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// Creates a hidden window on the current thread to own the popup menu when
/// the host has no thread window.
pub(crate) fn create_transient_menu_owner() -> Result<HWND> {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(menu_owner_wndproc),
            hInstance: crate::dll_instance(),
            lpszClassName: MENU_OWNER_CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
    });
    unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            MENU_OWNER_CLASS,
            PCWSTR::null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(crate::dll_instance()),
            None,
        )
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

/// Renders `text` into a small-icon-sized HICON with premultiplied alpha.
fn make_icon(text: &str, private: bool) -> Result<HICON> {
    let dpi = unsafe { GetDpiForSystem() }.max(96);
    let size = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, dpi) }.max(16);
    let light = light_taskbar();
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
        let color = match CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
            Ok(bmp) => bmp,
            Err(e) => {
                let _ = DeleteDC(dc);
                return Err(e);
            }
        };
        let old_bmp = SelectObject(dc, HGDIOBJ(color.0));
        // GDI text has no alpha: draw white on black and use the coverage
        // as premultiplied alpha.
        let font = CreateFontW(
            -(size * 15 / 16),
            0,
            0,
            0,
            FW_BOLD.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            ANTIALIASED_QUALITY,
            0,
            w!("Yu Gothic UI"),
        );
        let old_font = SelectObject(dc, HGDIOBJ(font.0));
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, windows::Win32::Foundation::COLORREF(0xFF_FF_FF));
        let mut rc = RECT {
            left: 0,
            top: 0,
            right: size,
            bottom: size,
        };
        let mut wtext: Vec<u16> = text.encode_utf16().collect();
        DrawTextW(
            dc,
            &mut wtext,
            &mut rc,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
        let _ = GdiFlush();
        let px = std::slice::from_raw_parts_mut(bits as *mut u32, (size * size) as usize);
        for p in px.iter_mut() {
            let r = (*p >> 16) & 0xFF;
            let g = (*p >> 8) & 0xFF;
            let b = *p & 0xFF;
            let a = r.max(g).max(b);
            let ch = if light { 0 } else { a };
            *p = (a << 24) | (ch << 16) | (ch << 8) | ch;
        }
        if private {
            // A red corner dot marks private mode without hiding the mode glyph.
            let radius = (size as f32 * 0.22).max(2.5);
            let center = (size as f32 - radius - 0.5, size as f32 - radius - 0.5);
            crate::pixels::paint_private_dot(px, size, size, center, radius, true);
        }
        SelectObject(dc, old_font);
        SelectObject(dc, old_bmp);
        let _ = DeleteObject(HGDIOBJ(font.0));
        let _ = DeleteDC(dc);
        let stride = (size as usize).div_ceil(16) * 2;
        let mask_bits = vec![0u8; stride * size as usize];
        let mask = CreateBitmap(size, size, 1, 1, Some(mask_bits.as_ptr().cast()));
        let info = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: color,
        };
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
    use windows::Win32::Graphics::Gdi::GetDIBits;
    use windows::Win32::UI::TextServices::{
        ITfLangBarItemSink_Impl, ITfMenu_Impl, TF_LBI_STYLE_BTN_MENU,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        DestroyIcon, GetIconInfo, GetMenuItemCount, GetMenuItemInfoW,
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
        assert_eq!(
            items[0],
            (MENU_ROMAN, TF_LBMENUF_RADIOCHECKED, "ローマ字".into())
        );
        assert_eq!(items[1].0, MENU_DIRECT);
        assert_eq!(items[2].1, TF_LBMENUF_SEPARATOR);
        assert_eq!(items[3], (MENU_PRIVATE, 0, "プライベートモード".into()));
        assert_eq!(items[5].2, "設定");
        assert_eq!(items[6].2, "Sweet IME について");
    }

    #[test]
    fn button_reports_mode_clicks_and_multiple_sinks() {
        let events = Rc::new(RefCell::new(Vec::new()));
        let e2 = events.clone();
        let obj = ComObject::new(ModeButton::new(true, false, move |ev| {
            e2.borrow_mut().push(ev)
        }));
        let button: ITfLangBarItemButton = obj.to_interface();
        unsafe {
            let mut info = TF_LANGBARITEMINFO::default();
            button.GetInfo(&mut info).unwrap();
            assert_eq!(info.guidItem, GUID_LBI_INPUTMODE);
            assert_eq!(info.clsidService, CLSID_SWEET_IME);
            assert_eq!(
                info.dwStyle,
                TF_LBI_STYLE_BTN_BUTTON | TF_LBI_STYLE_SHOWNINTRAY
            );
            assert_eq!(info.dwStyle & TF_LBI_STYLE_BTN_MENU, 0);
            assert_eq!(button.GetText().unwrap().to_string(), "あ");

            let updates1 = Rc::new(Cell::new(0));
            let updates2 = Rc::new(Cell::new(0));
            let sink1: ITfLangBarItemSink = Sink(updates1.clone()).into();
            let sink2: ITfLangBarItemSink = Sink(updates2.clone()).into();
            let src: ITfSource = button.cast().unwrap();
            let cookie1 = src.AdviseSink(&ITfLangBarItemSink::IID, &sink1).unwrap();
            let cookie2 = src.AdviseSink(&ITfLangBarItemSink::IID, &sink2).unwrap();
            assert_ne!(cookie1, cookie2);

            obj.set_open(false);
            assert_eq!(button.GetText().unwrap().to_string(), "A");
            assert_ne!(updates1.get() & TF_LBI_ICON, 0);
            assert_ne!(updates2.get() & TF_LBI_ICON, 0);

            src.UnadviseSink(cookie1).unwrap();
            updates1.set(0);
            updates2.set(0);
            obj.set_private(true);
            assert_eq!(updates1.get(), 0);
            assert_ne!(updates2.get() & TF_LBI_ICON, 0);

            let pt = POINT { x: 120, y: 340 };
            button
                .OnClick(TF_LBI_CLK_LEFT, pt, &RECT::default())
                .unwrap();
            button
                .OnClick(TF_LBI_CLK_RIGHT, pt, &RECT::default())
                .unwrap();
            button.OnMenuSelect(MENU_SETTINGS).unwrap();
            assert_eq!(
                *events.borrow(),
                vec![
                    ButtonEvent::LeftClick,
                    ButtonEvent::RightClick(pt),
                    ButtonEvent::Menu(MENU_SETTINGS),
                ]
            );

            src.UnadviseSink(cookie2).unwrap();
            obj.detach();
            button
                .OnClick(TF_LBI_CLK_LEFT, pt, &RECT::default())
                .unwrap();
            button.OnMenuSelect(MENU_ABOUT).unwrap();
            assert_eq!(events.borrow().len(), 3);
        }
    }

    #[test]
    fn detach_during_dispatch_prevents_restoring_handler() {
        let slot: Rc<RefCell<Option<ComObject<ModeButton>>>> = Rc::new(RefCell::new(None));
        let slot2 = slot.clone();
        let calls = Rc::new(Cell::new(0));
        let calls2 = calls.clone();
        let obj = ComObject::new(ModeButton::new(true, false, move |_| {
            calls2.set(calls2.get() + 1);
            if let Some(b) = slot2.borrow().as_ref() {
                b.detach();
            }
        }));
        *slot.borrow_mut() = Some(obj.clone());
        let button: ITfLangBarItemButton = obj.to_interface();
        unsafe {
            button
                .OnClick(TF_LBI_CLK_LEFT, POINT::default(), &RECT::default())
                .unwrap();
            button
                .OnClick(TF_LBI_CLK_LEFT, POINT::default(), &RECT::default())
                .unwrap();
        }
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn popup_menu_reflects_mode_and_private_switch() {
        unsafe {
            for (open, private) in [(true, false), (false, true)] {
                let menu = build_popup_menu(open, private).unwrap();
                assert_eq!(GetMenuItemCount(Some(menu)), 7);

                let read = |pos: u32| {
                    let mut buf = [0u16; 64];
                    let mut mii = MENUITEMINFOW {
                        cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
                        fMask: MIIM_ID | MIIM_FTYPE | MIIM_STATE | MIIM_STRING,
                        dwTypeData: PWSTR(buf.as_mut_ptr()),
                        cch: buf.len() as u32,
                        ..Default::default()
                    };
                    GetMenuItemInfoW(menu, pos, true, &mut mii).unwrap();
                    let label = String::from_utf16_lossy(&buf[..mii.cch as usize]);
                    (mii.wID, mii.fType, mii.fState, label)
                };

                let (id0, ty0, st0, lbl0) = read(0);
                assert_eq!((id0, lbl0.as_str()), (MENU_ROMAN, "ローマ字"));
                assert_ne!(ty0.0 & MFT_RADIOCHECK.0, 0);
                assert_eq!(st0.0 & MFS_CHECKED.0 != 0, open);

                let (id1, ty1, st1, lbl1) = read(1);
                assert_eq!((id1, lbl1.as_str()), (MENU_DIRECT, "直接入力"));
                assert_ne!(ty1.0 & MFT_RADIOCHECK.0, 0);
                assert_eq!(st1.0 & MFS_CHECKED.0 != 0, !open);

                let (_, ty2, _, _) = read(2);
                assert_ne!(ty2.0 & MFT_SEPARATOR.0, 0);

                let (id3, _, st3, lbl3) = read(3);
                assert_eq!((id3, lbl3.as_str()), (MENU_PRIVATE, "プライベートモード"));
                assert_eq!(st3.0 & MFS_CHECKED.0 != 0, private);

                let (_, ty4, _, _) = read(4);
                assert_ne!(ty4.0 & MFT_SEPARATOR.0, 0);

                let (id5, _, _, lbl5) = read(5);
                assert_eq!((id5, lbl5.as_str()), (MENU_SETTINGS, "設定"));

                let (id6, _, _, lbl6) = read(6);
                assert_eq!((id6, lbl6.as_str()), (MENU_ABOUT, "Sweet IME について"));

                DestroyMenu(menu).unwrap();
            }
        }
    }

    #[test]
    fn icon_renders_premultiplied_glyph_and_red_private_dot() {
        for (t, private) in [("あ", false), ("A", false), ("あ", true)] {
            let icon = super::make_icon(t, private).expect("icon");
            assert!(!icon.is_invalid());
            unsafe {
                let mut info = ICONINFO::default();
                GetIconInfo(icon, &mut info).unwrap();
                let dc = CreateCompatibleDC(None);
                let mut bmi = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                assert_ne!(
                    GetDIBits(dc, info.hbmColor, 0, 0, None, &mut bmi, DIB_RGB_COLORS),
                    0
                );
                let w = bmi.bmiHeader.biWidth;
                let h = bmi.bmiHeader.biHeight.abs();
                assert!(w >= 16 && h >= 16);
                bmi.bmiHeader.biHeight = -h;
                bmi.bmiHeader.biBitCount = 32;
                bmi.bmiHeader.biCompression = BI_RGB.0;
                let mut pixels = vec![0u32; (w * h) as usize];
                assert_ne!(
                    GetDIBits(
                        dc,
                        info.hbmColor,
                        0,
                        h as u32,
                        Some(pixels.as_mut_ptr().cast()),
                        &mut bmi,
                        DIB_RGB_COLORS,
                    ),
                    0
                );
                assert_eq!(
                    pixels[0], 0,
                    "transparent background stays premultiplied zero"
                );
                if private {
                    let has_red = pixels.iter().any(|&p| {
                        let a = (p >> 24) & 0xFF;
                        let r = (p >> 16) & 0xFF;
                        let g = (p >> 8) & 0xFF;
                        let b = p & 0xFF;
                        a == 0xFF && r > g && r > b
                    });
                    assert!(has_red, "private mode icon has an opaque red dot");
                }
                let _ = DeleteDC(dc);
                let _ = DeleteObject(HGDIOBJ(info.hbmColor.0));
                let _ = DeleteObject(HGDIOBJ(info.hbmMask.0));
                let _ = DestroyIcon(icon);
            }
        }
    }
}
