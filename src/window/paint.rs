//! Render into a memory DC so monitor updates appear in a single blit.
use super::{art::*, *};
use windows_sys::Win32::UI::Controls::{ODS_FOCUS, ODS_HOTLIGHT, ODS_SELECTED};

const UI: &str = "Segoe UI";
const ICON: &str = "Segoe MDL2 Assets";
const SERIF: &str = "Palatino Linotype";

struct Frame {
    dc: HDC,
    scale: f32,
}

impl Frame {
    fn draw(target: HDC, image: Image, scale: f32, labels: impl FnOnce(&Self)) {
        let (width, height) = (image.width, image.height);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: image contains width * height top-down BGRX pixels. Restore the
        // selected bitmap before releasing all resources owned by this paint.
        unsafe {
            let dc = CreateCompatibleDC(target);
            if dc.is_null() {
                return;
            }
            let bitmap = CreateCompatibleBitmap(target, width, height);
            if !bitmap.is_null() {
                let old = SelectObject(dc, bitmap);
                SetDIBitsToDevice(
                    dc,
                    0,
                    0,
                    width as u32,
                    height as u32,
                    0,
                    0,
                    0,
                    height as u32,
                    image.pixels.as_ptr().cast(),
                    &info,
                    DIB_RGB_COLORS,
                );
                SetBkMode(dc, TRANSPARENT as i32);
                labels(&Self { dc, scale });
                BitBlt(target, 0, 0, width, height, dc, 0, 0, SRCCOPY);
                SelectObject(dc, old);
                DeleteObject(bitmap);
            }
            DeleteDC(dc);
        }
    }

    fn text(&self, rect: [i32; 4], text: &str, font: (&str, i32, i32), color: u32, align: u32) {
        let px = |v: i32| (v as f32 * self.scale).round() as i32;
        let [x, y, w, h] = rect;
        let mut area = RECT {
            left: px(x),
            top: px(y),
            right: px(x + w),
            bottom: px(y + h),
        };
        let (face, size, weight) = font;
        // SAFETY: DrawTextW reads NUL-terminated text. No DT_MODIFYSTRING flag.
        unsafe {
            let handle = CreateFontW(
                -px(size),
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                0,
                0,
                CLEARTYPE_QUALITY as u32,
                0,
                wide(face).as_ptr(),
            );
            if handle.is_null() {
                return;
            }
            let old = SelectObject(self.dc, handle);
            SetTextColor(self.dc, color.swap_bytes() >> 8);
            DrawTextW(
                self.dc,
                wide(text).as_ptr(),
                -1,
                &mut area,
                align | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            SelectObject(self.dc, old);
            DeleteObject(handle);
        }
    }
}

pub(super) fn body(dc: HDC, dpi: u32, view: &View) {
    let s = &view.status;
    let night = s.side == Some(Side::Other);
    let accent = if night { 0xd2bafa } else { 0xffb784 };
    let scale = dpi as f32 / 96.;
    let mut image = Image::new(
        (WIDTH as f32 * scale).round() as i32,
        (view.height() as f32 * scale).round() as i32,
        scale,
    );
    image.panorama(s.monitor_count.max(1), night);
    let rows: Vec<_> = s.monitors.iter().skip(3 * view.page).take(3).collect();
    let card_height = view.height() - 352;
    let row_h = card_height / (rows.len().max(1) as i32);
    image.panel(
        [22., 293., 352., card_height as f32],
        14.,
        0x655046,
        0x4b403c,
    );
    image.panel(
        [23., 294., 350., (card_height - 2) as f32],
        13.,
        0x362e2b,
        0x2e2826,
    );
    for i in 1..rows.len() as i32 {
        image.solid([37., (293 + i * row_h) as f32, 322., 1.], 0., 0x4a3d38);
    }
    let title = if !s.configured {
        "Set up your switch".to_owned()
    } else if s.config_error.is_some() {
        "Check configuration".into()
    } else if s.usb_error {
        "USB check failed".into()
    } else if s.phase == Phase::Idle {
        "Waiting for USB".into()
    } else {
        s.text()
    };
    let hint = if !s.configured {
        match s.config_error.as_deref() {
            Some(error) if !error.contains("usb_devices is empty") => {
                "Check the log for configuration details"
            }
            _ => "Connect your USB switch to this PC",
        }
    } else if s.usb_error {
        "Retrying • Manual switching available"
    } else if s.config_error.is_some() {
        "Using the last loaded settings"
    } else if s.usb_present == Some(true) {
        "USB switch connected"
    } else if s.usb_present.is_none() {
        "Checking USB devices…"
    } else {
        "USB switch disconnected"
    };
    Frame::draw(dc, image, scale, |f| {
        f.text(
            [16, 123, WIDTH - 32, 36],
            &title,
            (SERIF, 26, 400),
            CREAM,
            DT_CENTER,
        );
        f.text(
            [20, 160, WIDTH - 40, 22],
            hint,
            (UI, 13, 400),
            if s.healthy() { MUTED } else { accent },
            DT_CENTER,
        );
        f.text(
            [23, 257, 210, 32],
            if s.configured {
                "Displays"
            } else {
                "Getting started"
            },
            (UI, 15, 600),
            CREAM,
            DT_LEFT,
        );
        if rows.is_empty() {
            let lines = if !s.configured {
                [
                    "1    Find the USB hub with the switch on this PC.",
                    "2    Open Devices to see monitor paths and inputs.",
                    "3    Open Config, add those values and save.",
                ]
            } else {
                ["", "Waiting for monitor readings…", ""]
            };
            for (i, line) in lines.iter().enumerate() {
                f.text(
                    [39, 300 + 34 * i as i32, 320, 34],
                    line,
                    (UI, 13, 400),
                    MUTED,
                    if s.configured { DT_CENTER } else { DT_LEFT },
                );
            }
        }
        if !rows.is_empty() && s.monitors.len() <= 3 {
            let good = s.monitors.iter().filter(|m| m.verified).count();
            f.text(
                [190, 257, 182, 32],
                &format!("{good} of {} verified", s.monitors.len()),
                (UI, 12, 500),
                accent,
                DT_RIGHT,
            );
        }
        for (i, m) in rows.iter().enumerate() {
            let y = 293 + i as i32 * row_h;
            f.text(
                [37, y, 23, row_h],
                "\u{e7f4}",
                (ICON, 16, 400),
                MUTED,
                DT_CENTER,
            );
            f.text([69, y, 116, row_h], &m.name, (UI, 14, 600), CREAM, DT_LEFT);
            f.text(
                [188, y, 140, row_h],
                &m.input,
                (UI, 13, 400),
                MUTED,
                DT_RIGHT,
            );
            let (symbol, color) = if m.verified {
                ("\u{e73e}", 0x9bdfb9)
            } else {
                ("\u{e7ba}", 0xffb672)
            };
            f.text(
                [335, y, 25, row_h],
                symbol,
                (ICON, 15, 400),
                color,
                DT_CENTER,
            );
        }
    });
}

pub(super) fn button(item: &DRAWITEMSTRUCT, dpi: u32, b: &Button) {
    let scale = dpi as f32 / 96.;
    let mut image = Image::new(item.rcItem.right, item.rcItem.bottom, scale);
    let [_, _, w, h] = b.bounds;
    let (width, height) = (w as f32, h as f32);
    let primary = h == 48;
    let focused = item.itemState & ODS_FOCUS != 0;
    let pressed = item.itemState & (ODS_SELECTED | ODS_HOTLIGHT) != 0;
    let night = b.action == Action::Other;
    let (border, top, bottom, ink) = if b.active || b.action == Action::Find {
        if night {
            (0xf4e4ff, 0xe1caff, 0xb292ef, 0x312040)
        } else {
            (0xffe4b0, 0xffcd9e, 0xf59a69, 0x3e2117)
        }
    } else if primary {
        (0x69554d, 0x413634, 0x322b2a, CREAM)
    } else {
        (BG, BG, BG, MUTED)
    };
    let rect = [0., 0., width, height];
    let r = if primary { 13. } else { 8. };
    image.solid(rect, r, if focused { CREAM } else { border });
    let margin = if focused { 2. } else { 1. };
    let tint = |color| {
        if pressed {
            mix(color, CREAM, 0.16)
        } else {
            color
        }
    };
    image.panel(
        [margin, margin, width - 2. * margin, height - 2. * margin],
        r - margin,
        tint(top),
        tint(bottom),
    );
    Frame::draw(item.hDC, image, scale, |f| {
        let icon_x = if b.action == Action::Find {
            (w - 144) / 2
        } else if primary {
            13
        } else {
            5
        };
        let label_x = icon_x + if primary { 29 } else { 23 };
        let right = if b.active { 32 } else { 7 };
        f.text(
            [icon_x, 0, 22, h],
            &b.glyph.to_string(),
            (ICON, if primary { 18 } else { 15 }, 400),
            ink,
            DT_CENTER,
        );
        f.text(
            [label_x, 0, w - label_x - right, h],
            &b.label,
            (
                UI,
                if primary { 15 } else { 13 },
                if primary { 600 } else { 500 },
            ),
            ink,
            DT_LEFT,
        );
        if b.active {
            f.text(
                [w - 32, 0, 22, h],
                "\u{e73e}",
                (ICON, 14, 600),
                ink,
                DT_CENTER,
            );
        }
    });
}
