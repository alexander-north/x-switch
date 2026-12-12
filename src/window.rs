//! Compact control window owned by the tray's message thread.
mod art;
mod pages;
mod paint;
mod settings;
mod state;
use crate::{update, worker::Command};
use pages::{Button, Scene, FIRST, MULTI};
use state::View;
pub use state::{Action, Page};
use std::cell::Cell;
use std::sync::mpsc::Sender;
use windows_sys::Win32::UI::Controls::{EM_SETLIMITTEXT, EM_SETREADONLY, EM_SETSEL};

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
const HEIGHT: i32 = 518;
const BUTTONS: i32 = 15; // Two tabs, four rows, two page controls, two actions, five destinations.
const CLASS: *const u16 = w!("x-switch.controls");
const SHOW: u32 = WM_APP + 41;
const CLICK: u32 = WM_APP + 42;
const STYLE: u32 = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;

thread_local! {
    static VIEW: RefCell<View> = RefCell::new(View::default());
    static SCENE: RefCell<Scene> = RefCell::new(Scene::default());
    static REVISION: Cell<isize> = const { Cell::new(0) };
    static LOADING:Cell<bool>=const {Cell::new(false)};
    static FONT: Cell<HFONT> = const { Cell::new(ptr::null_mut()) };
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
            for id in 1..=BUTTONS {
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
            for id in FIRST..=MULTI {
                let style = if id == MULTI {
                    ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN
                } else {
                    ES_AUTOHSCROLL
                };
                let child = CreateWindowExW(
                    0,
                    w!("EDIT"),
                    ptr::null(),
                    WS_CHILD | WS_TABSTOP | style as u32,
                    0,
                    0,
                    0,
                    0,
                    hwnd,
                    id as HMENU,
                    instance,
                    ptr::null(),
                );
                if child.is_null() {
                    return Err(io::Error::last_os_error());
                }
                SendMessageW(child, EM_SETLIMITTEXT, 1024 * 1024, 0);
            }
            set_font(hwnd);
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
        if VIEW.with_borrow_mut(|v| {
            if v.screen == Page::Switch && status.monitors.len() != v.status.monitors.len() {
                v.page = 0;
            }
            v.status = status.clone();
            v.screen == Page::Switch
        }) {
            layout(self.0)
        } else {
            // SAFETY: repaint the landscape without reloading live edit controls.
            unsafe {
                InvalidateRect(self.0, ptr::null(), 0);
            }
        }
    }

    pub fn options(&self, state: &update::State, login: bool, error: bool) {
        if VIEW.with_borrow_mut(|v| {
            v.update = state.clone();
            v.login = login;
            if error {
                v.notice = "Could not change start at login. See Log.".into()
            }
            matches!(v.screen, Page::More | Page::Notes)
        }) {
            layout(self.0)
        }
    }
    pub fn tick(&self) {
        // SAFETY: live window on its owner thread.
        let visible = unsafe { IsWindowVisible(self.0) != 0 && IsIconic(self.0) == 0 };
        if VIEW.with_borrow_mut(|v| v.tick(visible)) {
            layout(self.0)
        }
    }

    pub fn show(&self) {
        // SAFETY: the HWND is owned until Drop.
        unsafe {
            ShowWindow(self.0, SW_RESTORE);
            SetForegroundWindow(self.0);
        }
    }

    pub fn action(&self, msg: &MSG) -> Option<Action> {
        if msg.hwnd != self.0 || msg.message != CLICK || msg.lParam != REVISION.get() {
            return None;
        }
        SCENE.with_borrow(|s| s.buttons.get(msg.wParam.wrapping_sub(1)).map(|b| b.action))
    }

    pub fn handle(&self, action: Action, commands: &Sender<Command>) -> Option<Action> {
        // Read controls before borrowing the view. Win32 can synchronously re-enter proc.
        let edits = SCENE.with_borrow(|s| {
            s.fields
                .iter()
                .filter(|f| !f.read_only)
                .map(|f| (f.id, read(self.0, f.id)))
                .collect::<Vec<_>>()
        });
        let result = VIEW.with_borrow_mut(|v| {
            v.capture(|id| {
                edits
                    .iter()
                    .find(|(n, _)| *n == id)
                    .map(|(_, s)| s.clone())
                    .unwrap_or_default()
            });
            v.act(action, commands)
        });
        if result.is_none() {
            layout(self.0)
        }
        result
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
                let id = GetDlgCtrlID(msg.hwnd);
                if id >= FIRST && msg.wParam == b'A' as usize && GetKeyState(VK_CONTROL as i32) < 0
                {
                    SendMessageW(msg.hwnd, EM_SETSEL, 0, -1);
                    return true;
                }
                if msg.wParam == VK_RETURN as usize && (1..=BUTTONS).contains(&id) {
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
            DeleteObject(FONT.replace(ptr::null_mut()));
        }
    }
}

fn dimensions(dpi: u32) -> (i32, i32) {
    let mut rect = RECT {
        right: WIDTH * dpi as i32 / 96,
        bottom: (HEIGHT * dpi as i32 + 48) / 96,
        ..Default::default()
    };
    // SAFETY: rect is valid and STYLE matches creation.
    unsafe {
        AdjustWindowRectExForDpi(&mut rect, STYLE, 0, 0, dpi);
    }
    (rect.right - rect.left, rect.bottom - rect.top)
}

fn set_font(hwnd: HWND) {
    // SAFETY: all children stop using the previous font before it is deleted.
    unsafe {
        let dpi = GetDpiForWindow(hwnd) as i32;
        let font = CreateFontW(
            -(14 * dpi + 48) / 96,
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            CLEARTYPE_QUALITY as u32,
            0,
            w!("Segoe UI"),
        );
        for id in FIRST..=MULTI {
            SendMessageW(GetDlgItem(hwnd, id), WM_SETFONT, font as usize, 0);
        }
        let old = FONT.replace(font);
        if !old.is_null() {
            DeleteObject(old);
        }
    }
}

fn read(hwnd: HWND, id: i32) -> String {
    // SAFETY: the buffer has space for the text and terminator.
    unsafe {
        let child = GetDlgItem(hwnd, id);
        let mut buf = vec![0; GetWindowTextLengthW(child) as usize + 1];
        GetWindowTextW(child, buf.as_mut_ptr(), buf.len() as i32);
        crate::win::from_wide(&buf).replace("\r\n", "\n")
    }
}

fn layout(hwnd: HWND) {
    let scene = VIEW.with_borrow(View::scene);
    debug_assert!(scene.buttons.len() <= BUTTONS as usize);
    // A reused button may now perform a different action, including Quit or Install.
    // Keep focus on the same command when possible.
    // SAFETY: focus and child handles are local to this UI thread.
    let focus = unsafe { GetFocus() };
    let focused = unsafe { GetDlgCtrlID(focus) }.wrapping_sub(1) as usize;
    let old = SCENE.with_borrow(|s| s.buttons.get(focused).map(|b| b.action));
    let target = old.and_then(|a| scene.buttons.iter().position(|b| b.action == a));
    SCENE.set(scene);
    REVISION.set(REVISION.get().wrapping_add(1));
    position(hwnd, true);
    // SAFETY: only move focus inside the already focused window.
    unsafe {
        if old.is_some() && IsChild(hwnd, focus) != 0 && target != Some(focused) {
            SetFocus(target.map_or(hwnd, |i| GetDlgItem(hwnd, i as i32 + 1)));
        }
    }
}

fn position(hwnd: HWND, load: bool) {
    SCENE.with_borrow(|s| {
        let buttons = &s.buttons;
        // SAFETY: called after creation or a DPI change on the owner thread.
        unsafe {
            let dpi = GetDpiForWindow(hwnd) as i32;
            for i in 0..BUTTONS {
                let child = GetDlgItem(hwnd, i + 1);
                if child.is_null() {
                    continue;
                }
                if let Some(button) = buttons.get(i as usize) {
                    let [x, y, w, h] = button.bounds.map(|v| (v * dpi + 48) / 96);
                    let name = match button.action {
                        Action::Previous => "Previous page".into(),
                        Action::Next if button.label.is_empty() => "Next page".into(),
                        Action::Login | Action::Checks => format!(
                            "{}, {}",
                            button.label,
                            if button.active { "on" } else { "off" }
                        ),
                        _ => button.label.clone(),
                    };
                    SetWindowTextW(child, wide(&name).as_ptr());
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
            for id in FIRST..=MULTI {
                let child = GetDlgItem(hwnd, id);
                if let Some(field) = s.fields.iter().find(|f| f.id == id) {
                    let [x, y, w, h] = field.bounds;
                    let [x, y, w, h] = [x + 11, y + 8, w - 22, h - 14].map(|v| (v * dpi + 48) / 96);
                    SetWindowPos(
                        child,
                        ptr::null_mut(),
                        x,
                        y,
                        w,
                        h,
                        SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                    if load {
                        LOADING.set(true);
                        SendMessageW(child, EM_SETREADONLY, field.read_only as usize, 0);
                        SetWindowTextW(
                            child,
                            wide(&field.text.replace("\r\n", "\n").replace('\n', "\r\n")).as_ptr(),
                        );
                        SendMessageW(child, EM_SETSEL, 0, 0);
                        LOADING.set(false);
                    }
                    InvalidateRect(child, ptr::null(), 0);
                } else {
                    ShowWindow(child, SW_HIDE);
                }
            }
            InvalidateRect(hwnd, ptr::null(), 0);
        }
    });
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
                set_font(hwnd);
                position(hwnd, false);
            }
            WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => {
                let dc = wp as HDC;
                SetTextColor(dc, art::CREAM.swap_bytes() >> 8);
                let bg = paint::FIELD.swap_bytes() >> 8;
                SetBkColor(dc, bg);
                SetDCBrushColor(dc, bg);
                return GetStockObject(DC_BRUSH) as isize;
            }
            WM_COMMAND if lp != 0 && wp >> 16 == EN_CHANGE as usize && !LOADING.get() => {
                let changed = VIEW.with_borrow_mut(|v| {
                    if !matches!(v.screen, Page::Config | Page::Displays) {
                        return false;
                    }
                    let Some(d) = &mut v.draft else { return false };
                    let changed = !d.dirty || !v.notice.is_empty();
                    d.dirty = true;
                    v.notice.clear();
                    changed
                });
                if changed {
                    SCENE.with_borrow_mut(|s| {
                        s.subtitle = "Unsaved changes".into();
                        s.notice.clear();
                    });
                    InvalidateRect(hwnd, ptr::null(), 0);
                }
            }
            WM_COMMAND if lp != 0 && wp >> 16 == BN_CLICKED as usize => {
                let id = wp & 0xffff;
                PostMessageW(hwnd, CLICK, id, REVISION.get());
            }
            WM_DRAWITEM if lp != 0 => {
                let item = &*(lp as *const DRAWITEMSTRUCT);
                SCENE.with_borrow(|v| {
                    if let Some(b) = v.buttons.get(wp.wrapping_sub(1)) {
                        paint::button(item, GetDpiForWindow(hwnd), b);
                    }
                });
                return 1;
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                VIEW.with_borrow(|v| {
                    SCENE.with_borrow(|s| paint::body(dc, GetDpiForWindow(hwnd), v, s))
                });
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
        assert_eq!(click(1), Some(Action::Go(Page::Find)));
        window.refresh(&demo(Side::Pc, 4));
        let stale = MSG {
            hwnd: window.0,
            message: CLICK,
            wParam: 1,
            lParam: REVISION.get() - 1,
            ..Default::default()
        };
        assert_eq!(window.action(&stale), None);
        assert_eq!(click(2), Some(Action::Other));
        assert_eq!(click(1), Some(Action::Pc));
        let (tx, _) = std::sync::mpsc::channel();
        assert_eq!(window.handle(click(3).unwrap(), &tx), None);
        assert_eq!(VIEW.with_borrow(|v| v.page), 1);
        window.refresh(&demo(Side::Other, 2));
        assert_eq!(VIEW.with_borrow(|v| v.page), 0);
        assert!(VIEW.with_borrow(|v| v.scene().buttons[1].active));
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
            let view = View {
                status,
                ..View::default()
            };
            let active: Vec<_> = view
                .scene()
                .buttons
                .into_iter()
                .filter(|b| matches!(b.action, Action::Pc | Action::Other))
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
            let view = View {
                status,
                ..View::default()
            };
            for b in view.scene().buttons {
                let [x, y, w, h] = b.bounds;
                assert!(x >= 0 && x + w <= WIDTH && y >= 0 && y + h <= HEIGHT);
            }
            for scale in [1., 1.25, 1.5] {
                let mut image = art::Image::new(
                    (WIDTH as f32 * scale) as i32,
                    (HEIGHT as f32 * scale) as i32,
                    scale,
                );
                image.panorama(n, n % 2 == 0);
                assert!(image.pixels.iter().any(|c| *c != art::BG));
            }
        }
    }

    #[test]
    fn native_edits_survive_navigation_status_changes_and_device_import() {
        use Action::*;
        use Page::*;
        let w = Window::create().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        VIEW.with_borrow_mut(|v| {
            v.screen = Config;
            v.draft = Some(settings::Draft::from_text(
                crate::config::TEMPLATE.to_owned(),
            ));
        });
        layout(w.0);
        let click = |action| {
            let id = SCENE
                .with_borrow(|s| s.buttons.iter().position(|b| b.action == action))
                .unwrap()
                + 1;
            // SAFETY: exercise the real button and posted command on this test window.
            unsafe {
                SendMessageW(GetDlgItem(w.0, id as i32), BM_CLICK, 0, 0);
                let mut msg = MSG::default();
                assert_ne!(PeekMessageW(&mut msg, w.0, CLICK, CLICK, PM_REMOVE), 0);
                assert_eq!(w.action(&msg), Some(action));
                assert_eq!(w.handle(action, &tx), None);
            }
        };
        // SAFETY: set text only in the test window, never save this draft.
        unsafe {
            SetWindowTextW(GetDlgItem(w.0, FIRST), w!("Work Mac"));
            SetWindowTextW(GetDlgItem(w.0, MULTI), w!("USB1\r\nUSB2"));
        }
        assert!(VIEW.with_borrow(|v| v.draft.as_ref().unwrap().dirty));
        w.refresh(&demo(Side::Other, 2));
        click(Go(Devices));
        let Command::Detect(reply) = rx.try_recv().unwrap() else {
            panic!("missing scan")
        };
        reply
            .send(crate::worker::Inventory {
                displays: Ok(vec![crate::worker::Display {
                    description: "Desk".into(),
                    device: "path".into(),
                    input: Some(15),
                }]),
                usb: Ok(vec!["USB3".into()]),
            })
            .unwrap();
        w.tick();
        click(Row(0));
        assert!(read(w.0, MULTI).contains("path"));
        click(Use);
        assert_eq!(read(w.0, FIRST), "Desk");
        assert_eq!(read(w.0, FIRST + 2), "0x0F");
        click(Go(Config));
        assert_eq!(read(w.0, FIRST), "Work Mac");
        assert_eq!(read(w.0, MULTI), "USB1\nUSB2");
        click(Go(More));
        click(Go(Notes));
        assert!(!read(w.0, MULTI).is_empty());
        click(Go(Switch));
        click(Go(Config));
        assert_eq!(read(w.0, FIRST), "Work Mac");
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn every_view_fits_and_has_one_selected_tab() {
        use Page::*;
        let mut v = View {
            status: demo(Side::Pc, 4),
            draft: Some(settings::Draft::from_text(crate::config::TEMPLATE.into())),
            entries: vec!["log".into(); 16],
            inventory: Some(crate::worker::Inventory {
                displays: Ok(vec![]),
                usb: Ok(vec!["id".into(); 52]),
            }),
            ..View::default()
        };
        v.draft
            .as_mut()
            .unwrap()
            .displays
            .resize_with(3, Default::default);
        for page in [
            Switch, Config, Displays, Devices, Usb, Find, Results, Log, More, Notes,
        ] {
            v.screen = page;
            let scene = v.scene();
            assert!(scene.buttons.len() <= BUTTONS as usize);
            assert_eq!(
                scene
                    .buttons
                    .iter()
                    .rev()
                    .take(5)
                    .filter(|b| b.active)
                    .count(),
                1
            );
            let rects: Vec<_> = scene
                .buttons
                .iter()
                .map(|b| b.bounds)
                .chain(scene.fields.iter().map(|f| f.bounds))
                .collect();
            for (i, &[x, y, w, h]) in rects.iter().enumerate() {
                assert!(x >= 0 && x + w <= WIDTH && y >= 0 && y + h <= HEIGHT);
                for &[a, b, c, d] in &rects[..i] {
                    assert!(
                        x + w <= a || a + c <= x || y + h <= b || b + d <= y,
                        "overlap on {page:?}"
                    );
                }
            }
        }
    }
}
