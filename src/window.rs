//! Compact control window owned by the tray's message thread.
mod art;
mod paint;

use crate::worker::{Phase, Status};
use crate::{core::Side, win::wide};
use std::{cell::RefCell, io, mem, ptr};
use windows_sys::core::w;
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{Dwm::*, Gdi::*},
    System::LibraryLoader::GetModuleHandleW,
    UI::{Controls::DRAWITEMSTRUCT, HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

const WIDTH: i32 = 396;
const HEIGHT: i32 = 472;
const CLASS: *const u16 = w!("x-switch.controls");
const SHOW: u32 = WM_APP + 41;
const CLICK: u32 = WM_APP + 42;
const STYLE: u32 = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Action {
    Pc,
    Other,
    Config,
    Devices,
    Log,
    More,
    Find,
    Next,
}

struct Button {
    action: Action,
    label: String,
    bounds: [i32; 4],
    glyph: char,
    active: bool,
}

struct View {
    status: Status,
    page: usize,
}

impl View {
    fn height(&self) -> i32 {
        match self.status.monitor_count {
            1 => HEIGHT - 68,
            2 => HEIGHT - 30,
            _ => HEIGHT,
        }
    }
    fn buttons(&self) -> Vec<Button> {
        use Action::*;
        let s = &self.status;
        let on = |side| s.phase == Phase::Verified && s.side == Some(side);
        let footer = self.height() - 46;
        let mut buttons = vec![
            Button {
                action: Pc,
                label: "This PC".into(),
                bounds: [22, 197, 171, 48],
                glyph: '\u{e7f4}',
                active: on(Side::Pc),
            },
            Button {
                action: Other,
                label: s.other_name.clone(),
                bounds: [203, 197, 171, 48],
                glyph: '\u{e770}',
                active: on(Side::Other),
            },
            Button {
                action: Config,
                label: "Config".into(),
                bounds: [16, footer, 92, 36],
                glyph: '\u{e713}',
                active: false,
            },
            Button {
                action: Devices,
                label: "Devices".into(),
                bounds: [111, footer, 96, 36],
                glyph: '\u{e772}',
                active: false,
            },
            Button {
                action: Log,
                label: "Log".into(),
                bounds: [210, footer, 81, 36],
                glyph: '\u{e9d5}',
                active: false,
            },
            Button {
                action: More,
                label: "More".into(),
                bounds: [294, footer, 86, 36],
                glyph: '\u{e712}',
                active: false,
            },
        ];
        if !s.configured {
            buttons[0].action = Find;
            buttons[0].label = "Find USB switch".into();
            buttons[0].glyph = '\u{e88e}';
            buttons[0].bounds[2] = WIDTH - 44;
            buttons.remove(1);
        }
        if s.monitors.len() > 3 {
            buttons.push(Button {
                action: Next,
                label: format!("Next  {}/{}", self.page + 1, s.monitors.len().div_ceil(3)),
                bounds: [269, 256, 105, 33],
                glyph: '\u{e76c}',
                active: false,
            });
        }
        buttons
    }
}

thread_local! {
    // Only paint callbacks borrow this data. Never hold a mutable borrow across a Win32 call.
    static VIEW: RefCell<View> = RefCell::new(View { status: Status::new(), page: 0 });
}

pub struct Window(HWND);

pub fn show_existing() {
    // SAFETY: class is static. No pointers are sent across processes.
    unsafe {
        let hwnd = FindWindowW(CLASS, ptr::null());
        if !hwnd.is_null() {
            PostMessageW(hwnd, SHOW, 0, 0);
        }
    }
}

impl Window {
    pub fn create() -> io::Result<Self> {
        // SAFETY: the window and controls live on this thread, with static class and callback.
        unsafe {
            let instance = GetModuleHandleW(ptr::null());
            let class = WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: instance,
                lpszClassName: CLASS,
                hIcon: LoadIconW(instance, ptr::without_provenance(1)),
                hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err(io::Error::last_os_error());
            }
            let hwnd = CreateWindowExW(
                0,
                CLASS,
                w!("x-switch"),
                STYLE,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                WIDTH,
                HEIGHT,
                ptr::null_mut(),
                ptr::null_mut(),
                instance,
                ptr::null(),
            );
            if hwnd.is_null() {
                return Err(io::Error::last_os_error());
            }
            let window = Self(hwnd);
            for id in 1..=7 {
                let button = CreateWindowExW(
                    0,
                    w!("BUTTON"),
                    ptr::null(),
                    WS_CHILD | WS_TABSTOP | BS_OWNERDRAW as u32,
                    0,
                    0,
                    0,
                    0,
                    hwnd,
                    id as HMENU,
                    instance,
                    ptr::null(),
                );
                if button.is_null() {
                    return Err(io::Error::last_os_error());
                }
            }
            for (attribute, value) in [
                (DWMWA_USE_IMMERSIVE_DARK_MODE, 1u32),
                (DWMWA_CAPTION_COLOR, 0x1c1c20),
            ] {
                DwmSetWindowAttribute(hwnd, attribute as u32, ptr::from_ref(&value).cast(), 4);
            }
            let mut info = MONITORINFO {
                cbSize: mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info);
            let work = info.rcWork;
            let (width, height) = dimensions(GetDpiForWindow(hwnd));
            SetWindowPos(
                hwnd,
                ptr::null_mut(),
                (work.left + work.right - width) / 2,
                (work.top + work.bottom - height) / 2,
                width,
                height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            layout(hwnd);
            Ok(window)
        }
    }

    pub fn refresh(&self, status: &Status) {
        let resize = VIEW.with_borrow_mut(|v| {
            let height = v.height();
            if status.monitors.len() != v.status.monitors.len() {
                v.page = 0;
            }
            v.status = status.clone();
            v.height() != height
        });
        if resize {
            // SAFETY: preserve position, activation and minimized state on config reload.
            unsafe {
                let (w, h) = dimensions(GetDpiForWindow(self.0));
                SetWindowPos(
                    self.0,
                    ptr::null_mut(),
                    0,
                    0,
                    w,
                    h,
                    SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER,
                );
            }
        }
        layout(self.0);
    }

    pub fn show(&self) {
        // SAFETY: the HWND is owned until Drop.
        unsafe {
            ShowWindow(self.0, SW_RESTORE);
            SetForegroundWindow(self.0);
        }
    }

    pub fn menu(&self, menu: &tray_icon::menu::Menu) {
        use tray_icon::menu::ContextMenu;
        // SAFETY: the menu and its parent both live on this thread.
        unsafe {
            menu.show_context_menu_for_hwnd(self.0 as isize, None);
        }
    }

    pub fn action(&self, msg: &MSG) -> Option<Action> {
        if msg.hwnd != self.0 || msg.message != CLICK {
            return None;
        }
        let action = VIEW.with_borrow(|v| {
            v.buttons()
                .get(msg.wParam.wrapping_sub(1))
                .map(|b| b.action)
        })?;
        // The first two buttons change meaning when a configuration is loaded.
        if action as isize != msg.lParam {
            return None;
        }
        if action == Action::Next {
            VIEW.with_borrow_mut(|v| v.page = (v.page + 1) % v.status.monitors.len().div_ceil(3));
            layout(self.0);
            return None;
        }
        Some(action)
    }

    pub fn keyboard(&self, msg: &MSG) -> bool {
        // SAFETY: the message is from GetMessageW and the controls are children of this HWND.
        unsafe {
            if !(WM_KEYFIRST..=WM_KEYLAST).contains(&msg.message)
                || (msg.hwnd != self.0 && IsChild(self.0, msg.hwnd) == 0)
            {
                return false;
            }
            if msg.message == WM_KEYDOWN {
                if msg.wParam == VK_ESCAPE as usize {
                    ShowWindow(self.0, SW_HIDE);
                    return true;
                }
                if msg.wParam == VK_RETURN as usize && msg.hwnd != self.0 {
                    SendMessageW(msg.hwnd, BM_CLICK, 0, 0);
                    return true;
                }
            }
            IsDialogMessageW(self.0, msg) != 0
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: WM_CLOSE hides the window. Only this owner destroys it.
        unsafe {
            DestroyWindow(self.0);
        }
    }
}

fn dimensions(dpi: u32) -> (i32, i32) {
    let mut rect = RECT {
        right: WIDTH * dpi as i32 / 96,
        bottom: (VIEW.with_borrow(View::height) * dpi as i32 + 48) / 96,
        ..Default::default()
    };
    // SAFETY: rect is valid and STYLE matches creation.
    unsafe {
        AdjustWindowRectExForDpi(&mut rect, STYLE, 0, 0, dpi);
    }
    (rect.right - rect.left, rect.bottom - rect.top)
}

fn layout(hwnd: HWND) {
    let buttons = VIEW.with_borrow(View::buttons);
    // SAFETY: called after creation or a DPI change on the owner thread.
    unsafe {
        let dpi = GetDpiForWindow(hwnd) as i32;
        for i in 0..7 {
            let child = GetDlgItem(hwnd, i + 1);
            if child.is_null() {
                continue;
            }
            if let Some(button) = buttons.get(i as usize) {
                let [x, y, w, h] = button.bounds.map(|v| (v * dpi + 48) / 96);
                SetWindowTextW(child, wide(&button.label).as_ptr());
                SetWindowPos(
                    child,
                    ptr::null_mut(),
                    x,
                    y,
                    w,
                    h,
                    SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                InvalidateRect(child, ptr::null(), 0);
            } else {
                ShowWindow(child, SW_HIDE);
            }
        }
        InvalidateRect(hwnd, ptr::null(), 0);
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: Win32 supplies the indicated structures for the duration of each callback.
    unsafe {
        match msg {
            SHOW => {
                ShowWindow(hwnd, SW_RESTORE);
                SetForegroundWindow(hwnd);
            }
            WM_CLOSE => {
                ShowWindow(hwnd, SW_HIDE);
            }
            WM_ERASEBKGND => return 1,
            WM_DPICHANGED => {
                let rect = &*(lp as *const RECT);
                let (w, h) = dimensions(wp as u32 & 0xffff);
                SetWindowPos(
                    hwnd,
                    ptr::null_mut(),
                    rect.left,
                    rect.top,
                    w,
                    h,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                layout(hwnd);
            }
            WM_COMMAND if lp != 0 && wp >> 16 == BN_CLICKED as usize => {
                let id = wp & 0xffff;
                if let Some(button) = VIEW.with_borrow(View::buttons).get(id.wrapping_sub(1)) {
                    PostMessageW(hwnd, CLICK, id, button.action as isize);
                }
            }
            WM_DRAWITEM if lp != 0 => {
                let item = &*(lp as *const DRAWITEMSTRUCT);
                VIEW.with_borrow(|v| {
                    if let Some(b) = v.buttons().get(wp.wrapping_sub(1)) {
                        paint::button(item, GetDpiForWindow(hwnd), b);
                    }
                });
                return 1;
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                VIEW.with_borrow(|v| paint::body(dc, GetDpiForWindow(hwnd), v));
                EndPaint(hwnd, &ps);
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worker::MonitorStatus;

    fn demo(side: Side, n: usize) -> Status {
        let mut s = Status::new();
        s.configured = true;
        s.other_name = "Mac".into();
        s.phase = Phase::Verified;
        s.side = Some(side);
        s.usb_present = Some(side == Side::Pc);
        s.monitor_count = n;
        s.monitors = (0..n)
            .map(|i| MonitorStatus {
                name: ["Left", "Centre", "Right", "Fourth"][i % 4].into(),
                input: if side == Side::Pc {
                    "DisplayPort 1".into()
                } else {
                    "HDMI 2".into()
                },
                text: String::new(),
                verified: true,
            })
            .collect();
        s
    }

    #[test]
    fn native_controls_follow_status_and_close_to_tray() {
        let window = Window::create().unwrap();
        window.refresh(&Status::new());
        let click = |id| {
            // SAFETY: send a button click to a child of our own hidden test window.
            unsafe {
                SendMessageW(GetDlgItem(window.0, id), BM_CLICK, 0, 0);
                let mut msg = MSG::default();
                assert_ne!(PeekMessageW(&mut msg, window.0, CLICK, CLICK, PM_REMOVE), 0);
                window.action(&msg)
            }
        };
        assert_eq!(click(1), Some(Action::Find));
        window.refresh(&demo(Side::Pc, 4));
        let stale = MSG {
            hwnd: window.0,
            message: CLICK,
            wParam: 1,
            lParam: Action::Find as isize,
            ..Default::default()
        };
        assert_eq!(window.action(&stale), None);
        assert_eq!(click(2), Some(Action::Other));
        assert_eq!(click(1), Some(Action::Pc));
        assert_eq!(click(7), None);
        assert_eq!(VIEW.with_borrow(|v| v.page), 1);
        window.refresh(&demo(Side::Other, 2));
        assert_eq!(VIEW.with_borrow(|v| v.page), 0);
        assert!(VIEW.with_borrow(|v| v.buttons()[1].active));
        // SAFETY: WM_CLOSE must leave a reusable window on the owning thread.
        unsafe {
            SendMessageW(window.0, WM_CLOSE, 0, 0);
            assert_ne!(IsWindow(window.0), 0);
            assert_eq!(IsWindowVisible(window.0), 0);
        }
    }

    #[test]
    fn only_verified_routes_show_an_active_computer() {
        for phase in [
            Phase::Idle,
            Phase::Switching,
            Phase::Failed,
            Phase::Verified,
        ] {
            let mut status = demo(Side::Other, 3);
            status.phase = phase;
            let view = View { status, page: 0 };
            let active: Vec<_> = view
                .buttons()
                .into_iter()
                .filter(|b| b.active)
                .map(|b| b.action)
                .collect();
            if phase == Phase::Verified {
                assert_eq!(active, [Action::Other]);
            } else {
                assert!(active.is_empty());
            }
        }
    }

    #[test]
    fn controls_fit_each_layout_and_panorama_scales() {
        for n in 0..=5 {
            let status = if n == 0 {
                Status::new()
            } else {
                demo(Side::Pc, n)
            };
            let view = View { status, page: 0 };
            for b in view.buttons() {
                let [x, y, w, h] = b.bounds;
                assert!(x >= 0 && x + w <= WIDTH && y >= 0 && y + h <= view.height());
            }
            for scale in [1., 1.25, 1.5] {
                let mut image = art::Image::new(
                    (WIDTH as f32 * scale) as i32,
                    (view.height() as f32 * scale) as i32,
                    scale,
                );
                image.panorama(n, n % 2 == 0);
                assert!(image.pixels.iter().any(|c| *c != art::BG));
            }
        }
    }
}
