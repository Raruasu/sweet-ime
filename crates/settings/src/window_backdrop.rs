//! Windows 11 DWM backdrop (Acrylic / Mica) and caption synchronization.

use std::mem::size_of;

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use sweet_engine::theme::Rgb;
use sweet_ui::eframe;
use windows::Win32::Foundation::{COLORREF, HWND};
use windows::Win32::Graphics::Dwm::{
    DWM_BB_ENABLE, DWM_BLURBEHIND, DWM_SYSTEMBACKDROP_TYPE, DWM_WINDOW_CORNER_PREFERENCE,
    DWMSBT_MAINWINDOW, DWMSBT_NONE, DWMSBT_TRANSIENTWINDOW, DWMWA_BORDER_COLOR,
    DWMWA_CAPTION_COLOR, DWMWA_COLOR_DEFAULT, DWMWA_SYSTEMBACKDROP_TYPE,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    DwmEnableBlurBehindWindow, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
};
use windows::Win32::UI::Controls::MARGINS;
use windows::core::BOOL;

use crate::appearance::BackdropMode;

/// Tracks and applies Windows 11 backdrop material, dark caption preference, and window border color.
pub(super) struct WindowBackdrop {
    hwnd: Option<HWND>,
    last: Option<(BackdropMode, bool, Rgb, Rgb)>,
    active: BackdropMode,
}

impl WindowBackdrop {
    /// Extracts the underlying Win32 HWND if available.
    pub(super) fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let hwnd = cc.window_handle().ok().and_then(|handle| {
            let RawWindowHandle::Win32(raw) = handle.as_raw() else {
                return None;
            };
            Some(HWND(raw.hwnd.get() as *mut _))
        });
        Self {
            hwnd,
            last: None,
            active: BackdropMode::Opaque,
        }
    }

    /// Synchronizes the DWM attributes when settings change and returns the active backdrop mode.
    pub(super) fn sync(
        &mut self,
        mode: BackdropMode,
        dark: bool,
        bg: Rgb,
        border: Rgb,
    ) -> BackdropMode {
        let key = (mode, dark, bg, border);
        if self.last == Some(key) {
            return self.active;
        }
        self.last = Some(key);
        let Some(hwnd) = self.hwnd else {
            self.active = BackdropMode::Opaque;
            return self.active;
        };

        unsafe {
            let dark_val = BOOL(i32::from(dark));
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&dark_val as *const BOOL).cast(),
                size_of::<BOOL>() as u32,
            );
            let corner = DWMWCP_ROUND;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&corner as *const DWM_WINDOW_CORNER_PREFERENCE).cast(),
                size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
            );
            let border_ref = colorref(border);
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_BORDER_COLOR,
                (&border_ref as *const COLORREF).cast(),
                size_of::<COLORREF>() as u32,
            );

            if mode != BackdropMode::Opaque {
                // Disable winit's legacy blur-behind so DWM's system backdrop takes over cleanly.
                let bb = DWM_BLURBEHIND {
                    dwFlags: DWM_BB_ENABLE,
                    fEnable: BOOL(0),
                    ..Default::default()
                };
                let _ = DwmEnableBlurBehindWindow(hwnd, &bb);

                let margins = MARGINS {
                    cxLeftWidth: -1,
                    cxRightWidth: -1,
                    cyTopHeight: -1,
                    cyBottomHeight: -1,
                };
                let def_caption = DWMWA_COLOR_DEFAULT;
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_CAPTION_COLOR,
                    (&def_caption as *const u32).cast(),
                    size_of::<u32>() as u32,
                );
                let sbt = match mode {
                    BackdropMode::Acrylic => DWMSBT_TRANSIENTWINDOW,
                    BackdropMode::Mica => DWMSBT_MAINWINDOW,
                    BackdropMode::Opaque => DWMSBT_NONE,
                };
                if DwmExtendFrameIntoClientArea(hwnd, &margins).is_ok()
                    && DwmSetWindowAttribute(
                        hwnd,
                        DWMWA_SYSTEMBACKDROP_TYPE,
                        (&sbt as *const DWM_SYSTEMBACKDROP_TYPE).cast(),
                        size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
                    )
                    .is_ok()
                {
                    self.active = mode;
                    return mode;
                }
            }

            let none = DWMSBT_NONE;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE,
                (&none as *const DWM_SYSTEMBACKDROP_TYPE).cast(),
                size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
            );
            let zero = MARGINS::default();
            let _ = DwmExtendFrameIntoClientArea(hwnd, &zero);
            let cap = colorref(bg);
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_CAPTION_COLOR,
                (&cap as *const COLORREF).cast(),
                size_of::<COLORREF>() as u32,
            );
        }

        self.active = BackdropMode::Opaque;
        BackdropMode::Opaque
    }
}

fn colorref(c: Rgb) -> COLORREF {
    COLORREF(u32::from(c.0) | (u32::from(c.1) << 8) | (u32::from(c.2) << 16))
}
