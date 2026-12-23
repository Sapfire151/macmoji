//! Answers Win + . before Windows does and, while the panel is open, takes the keys meant for it.
//!
//! Windows' own shortcut is not switched off anywhere: it works again whenever this is not running.

use crate::window::TOGGLE;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::Relaxed};
use std::thread;
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// The app that gets the emoji while the panel is open, otherwise 0.
pub static TARGET: AtomicIsize = AtomicIsize::new(0);
/// Whether Backspace is for the panel. Otherwise it is for the app, to take back an emoji.
pub static BACKSPACE: AtomicBool = AtomicBool::new(false);
static PANEL: AtomicIsize = AtomicIsize::new(0);
/// Marks the keys that `send` types, so that the hook lets them through.
const OURS: usize = 0x6D61_636D;

pub fn listen(panel: HWND) {
    PANEL.store(panel.0, Relaxed);
    // Every key press on this PC waits for the hook, so it gets a thread that is never busy.
    thread::spawn(|| {
        // SAFETY: plain calls; the hook function stays valid as long as the program runs.
        unsafe {
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
            let module = GetModuleHandleW(None).unwrap_or_default();
            // shortcut: Windows drops a hook that was too slow several times, and opens its own panel
            // again until the next sign-in. If that ever happens, set the hook anew from time to time.
            if SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), module, 0).is_err() {
                std::process::exit(1);
            }
            let mut message = MSG::default();
            while GetMessageW(&mut message, None, 0, 0).as_bool() {}
        }
    });
}

unsafe extern "system" fn on_key(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for this code, Windows passes a pointer to this structure.
        let event = unsafe { &*(data.0 as *const KBDLLHOOKSTRUCT) };
        if event.dwExtraInfo != OURS && takes(event) {
            return LRESULT(1);
        }
    }
    // SAFETY: passes on what this function was given.
    unsafe { CallNextHookEx(None, code, message, data) }
}

/// Whether a key is for the panel. If so, neither Windows nor the app in front gets to see it.
fn takes(event: &KBDLLHOOKSTRUCT) -> bool {
    /// Keys that went down for the panel and are not up again.
    static TAKEN: [AtomicBool; 256] = [const { AtomicBool::new(false) }; 256];
    let taken = &TAKEN[event.vkCode as usize % 256];
    if event.flags.contains(LLKHF_UP) {
        return taken.swap(false, Relaxed);
    }
    // An app that saw a key go down has to see it go up as well, or the key seems stuck to it.
    if held(VIRTUAL_KEY(event.vkCode as u16)) {
        return false;
    }
    // SAFETY: a plain call.
    let front = unsafe { GetForegroundWindow() };
    let message = message_for(event, taken.load(Relaxed), front, held);
    taken.store(message.is_some(), Relaxed);
    if let Some((message, value)) = message {
        if message == TOGGLE {
            // Windows opens the Start menu if it sees nothing between the Windows key going down and up.
            send(&[(VIRTUAL_KEY(0xE8), 0)]); // a key that does nothing
        }
        // SAFETY: a plain call.
        let _ = unsafe { PostMessageW(HWND(PANEL.load(Relaxed)), message, WPARAM(value as usize), LPARAM(0)) };
    }
    message.is_some()
}

/// What to tell the panel about a key that goes down. Nothing if the key is not for it.
pub fn message_for(
    event: &KBDLLHOOKSTRUCT, repeated: bool, front: HWND, held: impl Fn(VIRTUAL_KEY) -> bool,
) -> Option<(u32, u16)> {
    let key = VIRTUAL_KEY(event.vkCode as u16);
    let windows = held(VK_LWIN) || held(VK_RWIN);
    let other = held(VK_CONTROL) || held(VK_MENU);
    if windows && !other && !held(VK_SHIFT) && matches!(key, VK_OEM_PERIOD | VK_OEM_1) {
        if repeated {
            return Some((WM_NULL, 0)); // still held down
        }
        return (!better_left_to_windows(front)).then_some((TOGGLE, 0));
    }
    let target = TARGET.load(Relaxed);
    if target == 0 || target != front.0 || windows || other {
        return None;
    }
    match key {
        VK_ESCAPE => TARGET.store(0, Relaxed), // give the keyboard back even if the panel hangs
        VK_BACK if !BACKSPACE.load(Relaxed) => return None,
        VK_RETURN | VK_TAB | VK_BACK | VK_APPS | VK_UP | VK_DOWN | VK_LEFT | VK_RIGHT => {}
        _ => return typed(event, front, held(VK_SHIFT)),
    }
    Some((WM_KEYDOWN, key.0))
}

pub fn held(key: VIRTUAL_KEY) -> bool {
    // SAFETY: a plain call.
    unsafe { GetAsyncKeyState(key.0 as i32) < 0 }
}

/// Screen readers and high contrast work with Microsoft's panel, not with this one. And only
/// Microsoft's can appear above the Start menu and Search.
fn better_left_to_windows(front: HWND) -> bool {
    let (mut reader, mut class) = (0i32, [0u16; 64]);
    let mut contrast = HIGHCONTRASTW { cbSize: size_of::<HIGHCONTRASTW>() as u32, ..Default::default() };
    // SAFETY: the pointers are to locals of the types and sizes that these calls ask for.
    let class = unsafe {
        let same = SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0);
        let _ = SystemParametersInfoW(SPI_GETSCREENREADER, 0, Some(&mut reader as *mut _ as _), same);
        let _ = SystemParametersInfoW(SPI_GETHIGHCONTRAST, contrast.cbSize, Some(&mut contrast as *mut _ as _), same);
        let len = GetClassNameW(front, &mut class);
        String::from_utf16_lossy(&class[..len as usize])
    };
    let narrator = crate::window::setting(w!(r"Software\Microsoft\Narrator\NoRoam"), w!("RunningState"));
    reader != 0
        || narrator == Some(1)
        || contrast.dwFlags.contains(HCF_HIGHCONTRASTON)
        || class == "Windows.UI.Core.CoreWindow"
        || front.0 == 0
}

/// The character a key gives in the language that the app in front uses.
fn typed(event: &KBDLLHOOKSTRUCT, front: HWND, shift: bool) -> Option<(u32, u16)> {
    let (mut state, mut text) = ([0u8; 256], [0u16; 4]);
    state[VK_SHIFT.0 as usize] = if shift { 0x80 } else { 0 };
    // SAFETY: the buffers have the sizes that the call expects.
    let len = unsafe {
        let layout = GetKeyboardLayout(GetWindowThreadProcessId(front, None));
        const LEAVE_ACCENTS_ALONE: u32 = 4; // or the next accent typed would come out wrong
        ToUnicodeEx(event.vkCode, event.scanCode, &state, &mut text, LEAVE_ACCENTS_ALONE, layout)
    };
    match len {
        1 if text[0] >= 0x20 => Some((WM_CHAR, text[0])),
        ..=-1 => Some((WM_NULL, 0)), // an accent that waits for its letter, which the app will not get
        _ => None,
    }
}

/// Types into the app that has the focus.
pub fn type_text(text: &str) {
    send(&text.encode_utf16().map(|unit| (VIRTUAL_KEY(0), unit)).collect::<Vec<_>>());
}

/// Presses and releases keys, given as a key or as a character.
fn send(keys: &[(VIRTUAL_KEY, u16)]) {
    let press = |(key, character): (VIRTUAL_KEY, u16), up: KEYBD_EVENT_FLAGS| {
        let kind = if character == 0 { KEYBD_EVENT_FLAGS(0) } else { KEYEVENTF_UNICODE };
        let ki = KEYBDINPUT { wVk: key, wScan: character, dwFlags: kind | up, time: 0, dwExtraInfo: OURS };
        INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } }
    };
    let events: Vec<INPUT> =
        keys.iter().flat_map(|&key| [press(key, KEYBD_EVENT_FLAGS(0)), press(key, KEYEVENTF_KEYUP)]).collect();
    // SAFETY: the size is that of the elements.
    unsafe { SendInput(&events, size_of::<INPUT>() as i32) };
}
