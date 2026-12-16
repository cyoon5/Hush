//! Previous, play/pause and next buttons in the preview that appears when you point at Hush's
//! taskbar button, so music can be controlled without switching to Hush.
//!
//! Everything here runs on the main thread, which owns the window.

use std::cell::RefCell;

use windows::core::{w, Result as WinResult};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HGDIOBJ,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::Shell::{
    DefSubclassProc, ITaskbarList3, SetWindowSubclass, TaskbarList, THBF_DISABLED, THBF_ENABLED,
    THBN_CLICKED, THB_FLAGS, THB_ICON, THB_TOOLTIP, THUMBBUTTON, THUMBBUTTONFLAGS,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, DestroyIcon, RegisterWindowMessageW, HICON, ICONINFO, SM_CXSMICON,
    WM_COMMAND, WM_NCDESTROY,
};

use crate::audio::engine::{Command, PlayerHandle};

const PREVIOUS: u32 = 1;
const PLAY_PAUSE: u32 = 2;
const NEXT: u32 = 3;
const SUBCLASS_ID: usize = 0x4855_5348; // "HUSH"

struct Icons {
    previous: HICON,
    play: HICON,
    pause: HICON,
    next: HICON,
}

impl Drop for Icons {
    fn drop(&mut self) {
        for icon in [self.previous, self.play, self.pause, self.next] {
            // SAFETY: each icon was created by `make_icon` and is destroyed once.
            unsafe {
                let _ = DestroyIcon(icon);
            }
        }
    }
}

struct Taskbar {
    hwnd: HWND,
    list: ITaskbarList3,
    icons: Icons,
    player: PlayerHandle,
    /// Windows sends this message when the taskbar button is created, including after
    /// Explorer restarts. The buttons must be added again then.
    button_created: u32,
    added: bool,
    playing: bool,
    has_song: bool,
}

thread_local! {
    static TASKBAR: RefCell<Option<Taskbar>> = const { RefCell::new(None) };
}

/// Adds the buttons to the window. Call on the main thread after the window is created.
pub fn connect(hwnd: *mut std::ffi::c_void, player: PlayerHandle) -> Result<(), String> {
    let hwnd = HWND(hwnd);
    // SAFETY: COM is already set up on the main thread by the window library, and `hwnd`
    // is Hush's window, which outlives this call.
    unsafe {
        let list: ITaskbarList3 = CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| format!("taskbar isn't available: {e}"))?;
        list.HrInit().map_err(|e| e.to_string())?;
        let size = GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForWindow(hwnd)).max(16);
        let icons = Icons {
            previous: make_icon(size, &PREVIOUS_SHAPES)?,
            play: make_icon(size, &PLAY_SHAPES)?,
            pause: make_icon(size, &PAUSE_SHAPES)?,
            next: make_icon(size, &NEXT_SHAPES)?,
        };
        let button_created = RegisterWindowMessageW(w!("TaskbarButtonCreated"));
        TASKBAR.with_borrow_mut(|taskbar| {
            *taskbar = Some(Taskbar {
                hwnd,
                list,
                icons,
                player,
                button_created,
                added: false,
                playing: false,
                has_song: false,
            });
        });
        if !SetWindowSubclass(hwnd, Some(window_proc), SUBCLASS_ID, 0).as_bool() {
            TASKBAR.with_borrow_mut(|taskbar| *taskbar = None);
            return Err("couldn't watch the window's messages".into());
        }
    }
    // The taskbar button usually exists already, so its message was sent before now.
    with_taskbar(|taskbar| {
        let _ = taskbar.show();
    });
    Ok(())
}

/// Shows whether music is playing. Call on the main thread.
pub fn set_state(playing: bool, has_song: bool) {
    with_taskbar(|taskbar| {
        if taskbar.playing != playing || taskbar.has_song != has_song {
            taskbar.playing = playing;
            taskbar.has_song = has_song;
            let _ = taskbar.show();
        }
    });
}

fn with_taskbar(action: impl FnOnce(&mut Taskbar)) {
    TASKBAR.with_borrow_mut(|taskbar| {
        if let Some(taskbar) = taskbar.as_mut() {
            action(taskbar);
        }
    });
}

impl Taskbar {
    fn buttons(&self) -> [THUMBBUTTON; 3] {
        let flags = if self.has_song {
            THBF_ENABLED
        } else {
            THBF_DISABLED
        };
        let (play_icon, play_tip) = if self.playing {
            (self.icons.pause, "Pause")
        } else {
            (self.icons.play, "Play")
        };
        [
            button(PREVIOUS, self.icons.previous, "Previous", flags),
            button(PLAY_PAUSE, play_icon, play_tip, flags),
            button(NEXT, self.icons.next, "Next", flags),
        ]
    }

    /// Adds the buttons the first time, then updates them.
    fn show(&mut self) -> WinResult<()> {
        let buttons = self.buttons();
        // SAFETY: `hwnd` is Hush's window and `buttons` lives for the call.
        unsafe {
            if self.added {
                self.list.ThumbBarUpdateButtons(self.hwnd, &buttons)
            } else {
                self.list.ThumbBarAddButtons(self.hwnd, &buttons)?;
                self.added = true;
                Ok(())
            }
        }
    }
}

fn button(id: u32, icon: HICON, tip: &str, flags: THUMBBUTTONFLAGS) -> THUMBBUTTON {
    let mut button = THUMBBUTTON {
        dwMask: THB_ICON | THB_TOOLTIP | THB_FLAGS,
        iId: id,
        hIcon: icon,
        dwFlags: flags,
        ..Default::default()
    };
    for (slot, unit) in button.szTip.iter_mut().zip(tip.encode_utf16()) {
        *slot = unit;
    }
    button
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if message == WM_COMMAND && (wparam.0 >> 16) as u32 == THBN_CLICKED {
        let command = match (wparam.0 & 0xFFFF) as u32 {
            PREVIOUS => Some(Command::Previous),
            PLAY_PAUSE => Some(Command::Toggle),
            NEXT => Some(Command::Next),
            _ => None,
        };
        if let Some(command) = command {
            with_taskbar(|taskbar| {
                let _ = taskbar.player.send(command);
            });
            return LRESULT(0);
        }
    }
    let button_created = TASKBAR.with_borrow(|t| t.as_ref().map(|t| t.button_created));
    if button_created == Some(message) {
        with_taskbar(|taskbar| {
            taskbar.added = false;
            let _ = taskbar.show();
        });
    } else if message == WM_NCDESTROY {
        TASKBAR.with_borrow_mut(|taskbar| *taskbar = None);
    }
    // SAFETY: passes the message on to the window's own handler.
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

// Icons, drawn in a 16 by 16 grid and scaled to the size Windows uses for this display.

type Point = (f32, f32);

/// A filled convex shape.
type Shape = &'static [Point];

const PLAY_SHAPES: [Shape; 1] = [&[(4.5, 2.5), (13.5, 8.0), (4.5, 13.5)]];
const PAUSE_SHAPES: [Shape; 2] = [
    &[(3.5, 2.5), (6.5, 2.5), (6.5, 13.5), (3.5, 13.5)],
    &[(9.5, 2.5), (12.5, 2.5), (12.5, 13.5), (9.5, 13.5)],
];
const PREVIOUS_SHAPES: [Shape; 2] = [
    &[(2.5, 3.0), (4.5, 3.0), (4.5, 13.0), (2.5, 13.0)],
    &[(13.5, 3.0), (13.5, 13.0), (5.0, 8.0)],
];
const NEXT_SHAPES: [Shape; 2] = [
    &[(11.5, 3.0), (13.5, 3.0), (13.5, 13.0), (11.5, 13.0)],
    &[(2.5, 3.0), (11.0, 8.0), (2.5, 13.0)],
];

/// Whether a point is inside a convex shape, whichever way its corners go round.
fn inside(shape: Shape, (x, y): Point) -> bool {
    let mut sign = 0.0f32;
    for (i, &(ax, ay)) in shape.iter().enumerate() {
        let (bx, by) = shape[(i + 1) % shape.len()];
        let cross = (bx - ax) * (y - ay) - (by - ay) * (x - ax);
        if cross != 0.0 {
            if sign != 0.0 && cross.signum() != sign {
                return false;
            }
            sign = cross.signum();
        }
    }
    true
}

/// Draws white shapes on a clear background, with smooth edges. Returns BGRA pixels.
fn draw(size: i32, shapes: &[Shape]) -> Vec<u32> {
    const SAMPLES: i32 = 4;
    let scale = 16.0 / size as f32;
    let mut pixels = Vec::with_capacity((size * size) as usize);
    for py in 0..size {
        for px in 0..size {
            let mut covered = 0;
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let point = (
                        (px as f32 + (sx as f32 + 0.5) / SAMPLES as f32) * scale,
                        (py as f32 + (sy as f32 + 0.5) / SAMPLES as f32) * scale,
                    );
                    if shapes.iter().any(|shape| inside(shape, point)) {
                        covered += 1;
                    }
                }
            }
            let alpha = (covered * 255 / (SAMPLES * SAMPLES)) as u32;
            pixels.push((alpha << 24) | 0x00FF_FFFF);
        }
    }
    pixels
}

fn make_icon(size: i32, shapes: &[Shape]) -> Result<HICON, String> {
    let pixels = draw(size, shapes);
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size,
            // Negative means the rows go from top to bottom.
            biHeight: -size,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: the bitmap is `size` by `size` 32-bit pixels, the same as `pixels`. Both bitmaps
    // are copied by `CreateIconIndirect` and deleted afterwards.
    unsafe {
        let mut bits = std::ptr::null_mut();
        let color = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)
            .map_err(|e| e.to_string())?;
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits.cast::<u32>(), pixels.len());
        // With 32-bit colour, the mask is ignored except that it must exist.
        let mask = CreateBitmap(size, size, 1, 1, None);
        let icon = CreateIconIndirect(&ICONINFO {
            fIcon: true.into(),
            hbmMask: mask,
            hbmColor: color,
            ..Default::default()
        });
        let _ = DeleteObject(HGDIOBJ(color.0));
        let _ = DeleteObject(HGDIOBJ(mask.0));
        icon.map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_are_drawn_with_smooth_edges() {
        let pixels = draw(16, &PLAY_SHAPES);
        let alpha = |x: usize, y: usize| pixels[y * 16 + x] >> 24;
        assert_eq!(alpha(7, 8), 255, "the middle of the triangle is filled");
        assert_eq!(alpha(0, 0), 0, "the corner is clear");
        assert_eq!(alpha(15, 8), 0, "right of the tip is clear");
        assert!(
            pixels.iter().any(|p| (1..255).contains(&(p >> 24))),
            "edges are partly transparent"
        );
        // Larger displays get larger icons with the same shape.
        let big = draw(32, &PAUSE_SHAPES);
        assert_eq!(big[16 * 32 + 10] >> 24, 255);
        assert_eq!(
            big[16 * 32 + 16] >> 24,
            0,
            "the gap between the bars is clear"
        );
    }

    #[test]
    fn shapes_work_whichever_way_they_go_round() {
        let square: Shape = &[(0.0, 0.0), (2.0, 0.0), (2.0, 2.0), (0.0, 2.0)];
        let reversed: Shape = &[(0.0, 2.0), (2.0, 2.0), (2.0, 0.0), (0.0, 0.0)];
        for shape in [square, reversed] {
            assert!(inside(shape, (1.0, 1.0)));
            assert!(!inside(shape, (3.0, 1.0)));
        }
    }
}
