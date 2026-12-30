//! Shared look of the native windows: the same warm black, projector white and
//! amber as the web interface. When Windows high contrast is on, every colour
//! comes from the user's own system theme instead.
use std::{
    cell::OnceCell,
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM},
    Graphics::{
        Dwm::DwmSetWindowAttribute,
        Gdi::{
            AddFontMemResourceEx, CreateFontW, CreateSolidBrush, DeleteObject, DrawTextW, FillRect,
            FrameRect, GetStockObject, GetSysColor, InvalidateRect, MapWindowPoints, SelectObject,
            SetBkColor, SetBkMode, SetTextColor, CLIP_DEFAULT_PRECIS, COLOR_BTNFACE, COLOR_BTNTEXT,
            COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_WINDOW, COLOR_WINDOWTEXT, DEFAULT_CHARSET,
            DEFAULT_GUI_FONT, DEFAULT_QUALITY, DT_CENTER, DT_LEFT, DT_SINGLELINE, DT_VCENTER,
            FF_DONTCARE, HBRUSH, HDC, HFONT, OUT_DEFAULT_PRECIS, TRANSPARENT,
        },
    },
    UI::{
        Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
        Controls::{SetWindowTheme, DRAWITEMSTRUCT, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED},
        Input::KeyboardAndMouse::{GetFocus, IsWindowEnabled},
        WindowsAndMessaging::{
            GetClassNameW, GetClientRect, GetDlgItem, GetWindowRect, GetWindowTextW,
            IsWindowVisible, SystemParametersInfoW, SPI_GETHIGHCONTRAST,
        },
    },
};

const fn rgb(hex: u32) -> COLORREF {
    ((hex & 0xff) << 16) | (hex & 0xff00) | (hex >> 16)
}
/// Colours used by the native windows, resolved once per process start.
struct Theme {
    high_contrast: bool,
    window: COLORREF,
    field: COLORREF,
    border: COLORREF,
    text: COLORREF,
    muted: COLORREF,
    focus: COLORREF,
    window_brush: HBRUSH,
    field_brush: HBRUSH,
}
#[derive(Clone, Copy, PartialEq)]
pub enum Font {
    Body,
    Step,
    Title,
}
struct Fonts {
    body: HFONT,
    step: HFONT,
    title: HFONT,
}
impl Drop for Theme {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.window_brush);
            DeleteObject(self.field_brush);
        }
    }
}
impl Drop for Fonts {
    fn drop(&mut self) {
        for font in [self.body, self.step, self.title] {
            if !font.is_null() {
                unsafe {
                    DeleteObject(font);
                }
            }
        }
    }
}
thread_local! {
    static THEME: OnceCell<Theme> = const { OnceCell::new() };
    static FONTS: OnceCell<Fonts> = const { OnceCell::new() };
}
fn high_contrast() -> bool {
    unsafe {
        let mut info: HIGHCONTRASTW = zeroed();
        info.cbSize = size_of::<HIGHCONTRASTW>() as u32;
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            info.cbSize,
            (&mut info as *mut HIGHCONTRASTW).cast(),
            0,
        ) != 0
            && info.dwFlags & HCF_HIGHCONTRASTON != 0
    }
}
fn with<R>(f: impl FnOnce(&Theme) -> R) -> R {
    THEME.with(|cell| {
        f(cell.get_or_init(|| unsafe {
            let high_contrast = high_contrast();
            let pick = |hex, system| {
                if high_contrast {
                    GetSysColor(system)
                } else {
                    rgb(hex)
                }
            };
            let window = pick(0x0a0909, COLOR_WINDOW);
            let field = pick(0x1b1816, COLOR_WINDOW);
            Theme {
                high_contrast,
                window,
                field,
                border: pick(0x5a524b, COLOR_WINDOWTEXT),
                text: pick(0xf4efe7, COLOR_WINDOWTEXT),
                muted: pick(0xb3aaa0, COLOR_WINDOWTEXT),
                focus: pick(0xe9ad65, COLOR_HIGHLIGHT),
                window_brush: CreateSolidBrush(window),
                field_brush: CreateSolidBrush(field),
            }
        }))
    })
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
pub fn font(which: Font) -> HFONT {
    FONTS.with(|cell| {
        let fonts = cell.get_or_init(|| unsafe {
            // Private to this process; nothing is installed on the computer.
            let bytes: &[u8] = include_bytes!("../fonts/league-gothic.ttf");
            let mut count = 0u32;
            AddFontMemResourceEx(
                bytes.as_ptr().cast(),
                bytes.len() as u32,
                null(),
                &mut count,
            );
            let make = |face: &str, height, weight| {
                CreateFontW(
                    height,
                    0,
                    0,
                    0,
                    weight,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET as u32,
                    OUT_DEFAULT_PRECIS as u32,
                    CLIP_DEFAULT_PRECIS as u32,
                    DEFAULT_QUALITY as u32,
                    FF_DONTCARE as u32,
                    wide(face).as_ptr(),
                )
            };
            Fonts {
                body: make("Segoe UI", -15, 400),
                step: make("Segoe UI", -18, 600),
                title: make("League Gothic", -52, 400),
            }
        });
        let font = match which {
            Font::Body => fonts.body,
            Font::Step => fonts.step,
            Font::Title => fonts.title,
        };
        if font.is_null() {
            unsafe { GetStockObject(DEFAULT_GUI_FONT) as HFONT }
        } else {
            font
        }
    })
}
/// Match the title bar to the window. Older Windows versions ignore this.
pub fn apply_to_window(hwnd: HWND) {
    with(|t| {
        if t.high_contrast {
            return;
        }
        unsafe {
            let (dark, caption) = (1i32, t.window);
            // DWMWA_USE_IMMERSIVE_DARK_MODE, then DWMWA_CAPTION_COLOR (Windows 11).
            DwmSetWindowAttribute(hwnd, 20, (&dark as *const i32).cast(), 4);
            DwmSetWindowAttribute(hwnd, 35, (&caption as *const u32).cast(), 4);
        }
    });
}
/// Checkboxes and lists only honour our text colour without a visual style.
pub fn apply_to_control(control: HWND) {
    with(|t| {
        if !t.high_contrast {
            let none = wide(" ");
            unsafe {
                SetWindowTheme(control, none.as_ptr(), none.as_ptr());
            }
        }
    });
}
/// Answer WM_CTLCOLOR* for labels, checkboxes, fields and lists.
pub fn control_color(w: WPARAM, l: LPARAM, muted: bool) -> LRESULT {
    let control = l as HWND;
    let mut class = [0u16; 16];
    let len = unsafe { GetClassNameW(control, class.as_mut_ptr(), class.len() as i32) };
    let class = String::from_utf16_lossy(&class[..len.max(0) as usize]).to_ascii_lowercase();
    let label = matches!(class.as_str(), "static" | "button");
    with(|t| unsafe {
        let dc = w as HDC;
        let enabled = IsWindowEnabled(control) != 0;
        SetTextColor(
            dc,
            if !enabled && t.high_contrast {
                GetSysColor(COLOR_GRAYTEXT)
            } else if !enabled {
                rgb(0x7d756d)
            } else if muted {
                t.muted
            } else {
                t.text
            },
        );
        SetBkColor(dc, if label { t.window } else { t.field });
        (if label { t.window_brush } else { t.field_brush }) as LRESULT
    })
}
/// Rectangle of the frame drawn around a text field.
fn field_frame(hwnd: HWND, id: i32) -> Option<(RECT, HWND)> {
    unsafe {
        let control = GetDlgItem(hwnd, id);
        if control.is_null() || IsWindowVisible(control) == 0 {
            return None;
        }
        let mut r: RECT = zeroed();
        GetWindowRect(control, &mut r);
        MapWindowPoints(null_mut(), hwnd, (&mut r as *mut RECT).cast(), 2);
        r.left -= 10;
        r.top -= 6;
        r.right += 10;
        r.bottom += 6;
        Some((r, control))
    }
}
/// Paint the window and a frame around each visible text field.
pub fn erase(hwnd: HWND, dc: HDC, fields: &[i32]) {
    with(|t| unsafe {
        let mut client: RECT = zeroed();
        GetClientRect(hwnd, &mut client);
        FillRect(dc, &client, t.window_brush);
        for id in fields {
            let Some((mut r, control)) = field_frame(hwnd, *id) else {
                continue;
            };
            FillRect(dc, &r, t.field_brush);
            let focused = GetFocus() == control;
            frame(
                dc,
                &mut r,
                if focused { t.focus } else { t.border },
                focused,
            );
        }
    });
}
/// Repaint one field's frame after it gains or loses keyboard focus.
pub fn refresh_field(hwnd: HWND, id: i32) {
    if let Some((r, _)) = field_frame(hwnd, id) {
        unsafe {
            InvalidateRect(hwnd, &r, 1);
        }
    }
}
unsafe fn frame(dc: HDC, r: &mut RECT, color: COLORREF, thick: bool) {
    let brush = CreateSolidBrush(color);
    FrameRect(dc, r, brush);
    if thick {
        r.left += 1;
        r.top += 1;
        r.right -= 1;
        r.bottom -= 1;
        FrameRect(dc, r, brush);
    }
    DeleteObject(brush);
}
#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    /// The one main action.
    Primary,
    Secondary,
    /// Text only, for optional things.
    Quiet,
}
/// Answer WM_DRAWITEM for the buttons.
pub fn draw_button(l: LPARAM, kind: Kind) -> LRESULT {
    let item = unsafe { &*(l as *const DRAWITEMSTRUCT) };
    let has = |flag| item.itemState & flag != 0;
    with(|t| unsafe {
        let (fill, text) = if t.high_contrast {
            (
                GetSysColor(COLOR_BTNFACE),
                GetSysColor(if has(ODS_DISABLED) {
                    COLOR_GRAYTEXT
                } else {
                    COLOR_BTNTEXT
                }),
            )
        } else {
            let (fill, text) = match kind {
                Kind::Primary => (rgb(0xf4efe7), rgb(0x14110f)),
                Kind::Secondary => (rgb(0x2b2724), t.text),
                Kind::Quiet => (t.window, t.muted),
            };
            match (has(ODS_DISABLED), has(ODS_SELECTED), kind) {
                (true, ..) => (rgb(0x1b1816), rgb(0x7d756d)),
                (_, true, Kind::Primary) => (rgb(0xd6cec4), text),
                (_, true, _) => (rgb(0x3a3531), t.text),
                _ => (fill, text),
            }
        };
        let mut r = item.rcItem;
        let brush = CreateSolidBrush(fill);
        FillRect(item.hDC, &r, brush);
        DeleteObject(brush);
        if has(ODS_FOCUS) {
            frame(item.hDC, &mut r, t.focus, true);
        } else if t.high_contrast {
            frame(item.hDC, &mut r, text, false);
        }
        let mut caption = [0u16; 128];
        let len = GetWindowTextW(item.hwndItem, caption.as_mut_ptr(), caption.len() as i32);
        SetTextColor(item.hDC, text);
        SetBkMode(item.hDC, TRANSPARENT as i32);
        let previous = SelectObject(item.hDC, font(Font::Body));
        let mut r = item.rcItem;
        let align = if kind == Kind::Quiet && !t.high_contrast {
            r.left += 4;
            DT_LEFT
        } else {
            DT_CENTER
        };
        DrawTextW(
            item.hDC,
            caption.as_ptr(),
            len,
            &mut r,
            align | DT_VCENTER | DT_SINGLELINE,
        );
        SelectObject(item.hDC, previous);
        1
    })
}
