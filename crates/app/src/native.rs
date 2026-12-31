//! The few things asked of Windows directly: raw key presses, the mouse pointer and the window handle.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::num::NonZeroIsize;
use std::rc::Rc;

use eframe::egui;
use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle,
};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, MSG, SetCursorPos, WM_CHAR, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

use crate::keys;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub win: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyEvent {
    Down {
        name: String,
        modifiers: Modifiers,
    },
    Up {
        name: String,
    },
    /// Text as Windows composed it, after keyboard layout and dead keys.
    Char(char),
}

#[derive(Default)]
struct Pending {
    events: VecDeque<KeyEvent>,
    high_surrogate: Option<u16>,
    egui: Option<egui::Context>,
}

/// Key messages collected from the window's message loop, in the order Windows delivered them.
#[derive(Clone, Default)]
pub struct Keyboard(Rc<RefCell<Pending>>);

impl Keyboard {
    pub fn attach(&self, egui: egui::Context) {
        self.0.borrow_mut().egui = Some(egui);
    }

    pub fn drain(&self) -> Vec<KeyEvent> {
        self.0.borrow_mut().events.drain(..).collect()
    }

    /// Looks at a message before the window handles it. `message` points to a Windows MSG.
    pub fn observe(&self, message: *const c_void) {
        // SAFETY: winit passes a pointer to the MSG it is about to dispatch.
        let message = unsafe { &*(message as *const MSG) };
        let event = match message.message {
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let extended = message.lParam.0 & (1 << 24) != 0;
                keys::name(message.wParam.0 as u32, extended)
                    .map(|name| KeyEvent::Down { name, modifiers: modifiers() })
            }
            WM_KEYUP | WM_SYSKEYUP => {
                let extended = message.lParam.0 & (1 << 24) != 0;
                keys::name(message.wParam.0 as u32, extended).map(|name| KeyEvent::Up { name })
            }
            WM_CHAR => self.character(message.wParam.0 as u16).map(KeyEvent::Char),
            _ => None,
        };
        let Some(event) = event else { return };
        let mut pending = self.0.borrow_mut();
        // Nothing reads the queue while a dialog of Windows runs its own loop; do not let it grow without end.
        if pending.events.len() >= 256 {
            pending.events.pop_front();
        }
        pending.events.push_back(event);
        if let Some(egui) = &pending.egui {
            egui.request_repaint();
        }
    }

    /// Characters outside the basic plane arrive as two messages.
    fn character(&self, unit: u16) -> Option<char> {
        let mut pending = self.0.borrow_mut();
        match unit {
            0xD800..=0xDBFF => {
                pending.high_surrogate = Some(unit);
                None
            }
            0xDC00..=0xDFFF => {
                let high = pending.high_surrogate.take()?;
                char::decode_utf16([high, unit]).next()?.ok()
            }
            _ => char::from_u32(u32::from(unit)),
        }
    }
}

fn modifiers() -> Modifiers {
    // SAFETY: reads the keyboard state belonging to this thread's last message.
    let down = |key: u16| unsafe { GetKeyState(i32::from(key)) } < 0;
    Modifiers {
        ctrl: down(VK_CONTROL.0),
        shift: down(VK_SHIFT.0),
        alt: down(VK_MENU.0),
        win: down(VK_LWIN.0) || down(VK_RWIN.0),
    }
}

/// The pointer's position in screen pixels.
pub fn cursor_position() -> Option<(i32, i32)> {
    let mut point = POINT::default();
    // SAFETY: writes to a local point.
    unsafe { GetCursorPos(&mut point) }.ok()?;
    Some((point.x, point.y))
}

pub fn set_cursor_position(x: i32, y: i32) {
    // SAFETY: moving the pointer has no memory effects.
    let _ = unsafe { SetCursorPos(x, y) };
}

/// The application's window.
#[derive(Clone, Copy, Debug, Default)]
pub struct MainWindowHandle(isize);

impl MainWindowHandle {
    pub fn of(source: &impl HasWindowHandle) -> Self {
        match source.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(handle)) => Self(handle.hwnd.get()),
            _ => Self(0),
        }
    }

    pub fn client_to_screen(self, x: i32, y: i32) -> (i32, i32) {
        let mut point = POINT { x, y };
        // SAFETY: the handle is this process's own window, or null which fails harmlessly.
        let _ = unsafe { ClientToScreen(HWND(self.0 as *mut c_void), &mut point) };
        (point.x, point.y)
    }
}

// So file pickers can be made modal to the window.
impl HasWindowHandle for MainWindowHandle {
    fn window_handle(&self) -> std::result::Result<WindowHandle<'_>, HandleError> {
        let hwnd = NonZeroIsize::new(self.0).ok_or(HandleError::Unavailable)?;
        // SAFETY: the window lives as long as the application, which outlives any borrow of this value.
        Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::Win32(Win32WindowHandle::new(hwnd))) })
    }
}

impl HasDisplayHandle for MainWindowHandle {
    fn display_handle(&self) -> std::result::Result<DisplayHandle<'_>, HandleError> {
        Ok(DisplayHandle::windows())
    }
}
