//! The panel's window. It never takes the focus: what is picked is typed into the app that has it.

use crate::catalog::{skin_tones, Catalog};
use crate::keyboard::{self, held, type_text, BACKSPACE, TARGET};
use crate::view::{place, Content, Painter, Place, Scene, HEIGHT, LIST, WIDTH};
use std::cell::RefCell;
use std::env;
use std::ffi::c_void;
use std::sync::atomic::Ordering::Relaxed;
use windows::core::{w, Interface, Result, PCWSTR, VARIANT};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Accessibility::{AccessibleObjectFromWindow, IAccessible};
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// What the keyboard hook sends for Win + . It passes other keys on as ordinary key messages.
pub const TOGGLE: u32 = WM_APP;

thread_local!(static PANEL: RefCell<Option<Panel>> = const { RefCell::new(None) });

struct Panel {
    window: HWND,
    painter: Painter,
    catalog: Catalog,
    content: Content,
    tabs: Vec<&'static str>,
    query: String,
    /// Where the list was before it made way for skin tones. Counted from the end, because a new
    /// recent emoji moves everything down.
    before_tones: Option<(usize, f32)>,
    selected: usize,
    scroll: f32,
    dark: bool,
    /// Pixels per unit of the layout.
    scale: f32,
    pointer: LPARAM,
    press: Option<Press>,
}

/// What a mouse button went down on.
#[derive(Clone, Copy)]
enum Press {
    /// Drags the window. Holds the pointer's place in it.
    Bar(POINT),
    /// Drags the list, which is how touch scrolls. Holds where that started, the scroll position
    /// then, and whether it has moved. If not, it is a click.
    List(f32, f32, bool),
    Other,
}

pub fn run() -> Result<()> {
    // SAFETY: plain calls; every pointer is to a local or a constant that outlives its call.
    unsafe {
        let _running = CreateMutexW(None, false, w!("macmoji-panel"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return Ok(());
        }
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?; // for the place of the text cursor
        let module = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(on_message),
            hInstance: module,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: w!("macmoji-panel"),
            ..Default::default()
        };
        RegisterClassW(&class);
        let style = WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW;
        let title = w!("Emoji");
        let window = CreateWindowExW(style, class.lpszClassName, title, WS_POPUP, 0, 0, 0, 0, None, None, module, None);
        if window.0 == 0 {
            return Err(windows::core::Error::from_win32());
        }
        let round = &DWMWCP_ROUND as *const _ as *const c_void;
        let _ = DwmSetWindowAttribute(window, DWMWA_WINDOW_CORNER_PREFERENCE, round, 4);

        let painter = Painter::new()?;
        let file = env::current_exe().unwrap_or_default().with_file_name("recent.txt");
        let catalog = Catalog::new(|emoji| painter.can_draw(emoji), file);
        PANEL.set(Some(Panel {
            window,
            painter,
            catalog,
            content: Content::default(),
            tabs: Vec::new(),
            query: String::new(),
            before_tones: None,
            selected: 0,
            scroll: 0.0,
            dark: false,
            scale: 1.0,
            pointer: LPARAM(0),
            press: None,
        }));
        keyboard::listen(window);
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            DispatchMessageW(&message);
        }
    }
    PANEL.set(None); // Direct2D hangs if it is only released when the program ends
    Ok(())
}

unsafe extern "system" fn on_message(window: HWND, message: u32, value: WPARAM, position: LPARAM) -> LRESULT {
    // Windows sends messages in the middle of some calls, while the panel is borrowed already. None
    // of those matter to it.
    let handled = PANEL.with(|panel| {
        let mut panel = panel.try_borrow_mut().ok()?;
        panel.as_mut()?.handle(message, value.0, position)
    });
    // SAFETY: passes on what this function was given.
    handled.map_or_else(|| unsafe { DefWindowProcW(window, message, value, position) }, |()| LRESULT(0))
}

impl Panel {
    /// Returns nothing for messages that Windows should handle itself.
    fn handle(&mut self, message: u32, value: usize, position: LPARAM) -> Option<()> {
        // SAFETY (whole function): plain calls on the panel's own window, with pointers to locals.
        match message {
            TOGGLE if TARGET.load(Relaxed) == 0 => self.open(),
            TOGGLE => self.close(),
            WM_TIMER => self.close_if_left(),
            WM_KEYDOWN => self.press_key(VIRTUAL_KEY(value as u16)),
            WM_CHAR => {
                let character = char::from_u32(value as u32)?;
                if !(self.query.is_empty() && character == ' ') {
                    self.query.push(character);
                    self.fill();
                }
            }
            WM_MOUSEWHEEL => self.scroll_to(self.scroll - (value >> 16) as i16 as f32 / 120.0 * 112.0),
            WM_MOUSEMOVE if position != self.pointer => self.move_pointer(position),
            WM_LBUTTONDOWN => {
                clicked(); // not elsewhere
                let (x, y) = self.point(position);
                self.press = Some(match place(x, y, self.tabs.len()) {
                    Place::Bar => Press::Bar(pixels(position)),
                    Place::List => Press::List(y, self.scroll, false),
                    _ => Press::Other,
                });
                unsafe { SetCapture(self.window) };
            }
            WM_LBUTTONUP => {
                let dragged = matches!(self.press.take(), None | Some(Press::Bar(_) | Press::List(.., true)));
                let _ = unsafe { ReleaseCapture() };
                if !dragged {
                    self.click(position);
                }
            }
            WM_RBUTTONUP => {
                clicked();
                self.move_pointer(position);
                self.show_tones();
            }
            WM_PAINT => unsafe {
                let (mut paint, mut area) = (PAINTSTRUCT::default(), RECT::default());
                let dc = BeginPaint(self.window, &mut paint);
                let _ = GetClientRect(self.window, &mut area);
                let _ = self.painter.paint(dc, &area, &self.scene());
                let _ = EndPaint(self.window, &paint);
            },
            // Without its window, this must not keep taking Win + . from Windows.
            WM_DESTROY => unsafe { PostQuitMessage(0) },
            _ => return None,
        }
        Some(())
    }

    fn scene(&self) -> Scene<'_> {
        let everything = self.query.is_empty() && self.before_tones.is_none();
        Scene {
            content: &self.content,
            tabs: &self.tabs,
            tab: if everything { self.section(self.scroll + 1.0) } else { None },
            query: &self.query,
            selected: self.selected,
            scroll: self.scroll,
            dark: self.dark,
        }
    }

    /// The section at some height in the list.
    fn section(&self, y: f32) -> Option<usize> {
        self.content.titles.iter().rposition(|&(_, top)| top <= y)
    }

    fn open(&mut self) {
        let theme = w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
        self.dark = setting(theme, w!("AppsUseLightTheme")) == Some(0);
        self.query.clear();
        self.fill();
        // SAFETY: plain calls, with pointers to locals.
        unsafe {
            let front = GetForegroundWindow();
            let cursor = text_cursor(front).unwrap_or_else(|| {
                let mut at = POINT::default();
                let _ = GetCursorPos(&mut at);
                RECT { left: at.x, top: at.y, right: at.x, bottom: at.y }
            });
            let monitor = MonitorFromRect(&cursor, MONITOR_DEFAULTTONEAREST);
            let mut screen = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(monitor, &mut screen);
            let (mut dpi, mut same) = (96, 96);
            let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut same);
            self.scale = dpi as f32 / 96.0;
            let [width, height, gap] = [WIDTH, HEIGHT, 8.0].map(|size| (size * self.scale) as i32);
            let x = cursor.left.min(screen.rcWork.right - width).max(screen.rcWork.left);
            let below = cursor.bottom + gap;
            let fits = below + height <= screen.rcWork.bottom;
            let y = if fits { below } else { (cursor.top - gap - height).max(screen.rcWork.top) };
            let _ = SetWindowPos(self.window, HWND_TOPMOST, x, y, width, height, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            // The pointer may already be over an emoji. Only a move should select that.
            let mut at = POINT::default();
            let _ = GetCursorPos(&mut at);
            let _ = ScreenToClient(self.window, &mut at);
            self.pointer = LPARAM(((at.y as u16 as u32) << 16 | at.x as u16 as u32) as i32 as isize);
            clicked(); // forget earlier ones
            SetTimer(self.window, 1, 50, None);
            TARGET.store(front.0, Relaxed);
        }
    }

    fn close(&mut self) {
        TARGET.store(0, Relaxed);
        self.press = None;
        // SAFETY: plain calls.
        unsafe {
            let _ = KillTimer(self.window, 1);
            let _ = ShowWindow(self.window, SW_HIDE);
        }
    }

    /// Closes the panel after a click elsewhere or a change to another app.
    fn close_if_left(&mut self) {
        let (mut at, mut area) = (POINT::default(), RECT::default());
        // SAFETY: plain calls, with pointers to locals.
        let (front, inside) = unsafe {
            let _ = GetCursorPos(&mut at);
            let _ = GetWindowRect(self.window, &mut area);
            (GetForegroundWindow(), PtInRect(&area, at).as_bool())
        };
        let elsewhere = clicked() && !inside && self.press.is_none();
        if elsewhere || front.0 != TARGET.load(Relaxed) {
            self.close();
        }
    }

    /// Shows what fits the search, or everything.
    fn fill(&mut self) {
        let sections = self.catalog.sections();
        self.tabs = sections.iter().map(|section| section.icon).collect();
        let found = if self.query.is_empty() { sections } else { self.catalog.search(&self.query) };
        self.show(Content::new(&found));
    }

    fn show(&mut self, content: Content) {
        self.content = content;
        self.before_tones = None;
        self.selected = 0;
        BACKSPACE.store(!self.query.is_empty(), Relaxed);
        self.scroll_to(0.0);
    }

    fn scroll_to(&mut self, top: f32) {
        let end = self.content.height - (LIST.bottom - LIST.top);
        self.scroll = top.min(end).max(0.0);
        self.redraw();
    }

    fn redraw(&self) {
        // SAFETY: a plain call.
        let _ = unsafe { InvalidateRect(self.window, None, false) };
    }

    fn show_tones(&mut self) {
        let tones = self.content.cells.get(self.selected).and_then(|cell| skin_tones(cell.item));
        if let (Some(tones), None) = (tones, self.before_tones) {
            let before = (self.content.cells.len() - self.selected, self.content.height - self.scroll);
            self.show(Content::new(&[tones]));
            self.before_tones = Some(before);
            BACKSPACE.store(true, Relaxed);
        }
    }

    /// Goes back from the skin tones, if they are shown.
    fn hide_tones(&mut self) -> bool {
        let Some((selected, scroll)) = self.before_tones else { return false };
        self.fill();
        self.selected = self.content.cells.len().saturating_sub(selected);
        self.scroll_to(self.content.height - scroll);
        true
    }

    fn pick(&mut self) {
        if let Some(cell) = self.content.cells.get(self.selected) {
            type_text(cell.item.text);
            self.catalog.remember(cell.item);
            self.hide_tones();
        }
    }

    fn press_key(&mut self, key: VIRTUAL_KEY) {
        let last = self.content.cells.len().saturating_sub(1);
        match key {
            VK_ESCAPE => return self.close(),
            VK_RETURN => return self.pick(),
            VK_APPS => return self.show_tones(),
            VK_BACK => {
                if !self.hide_tones() {
                    self.query.pop();
                    self.fill();
                }
                return;
            }
            VK_TAB => {
                let sections = self.content.titles.len();
                let step = if held(VK_SHIFT) { sections.saturating_sub(1) } else { 1 };
                let now = self.content.cells.get(self.selected).and_then(|cell| self.section(cell.area.top));
                return self.jump((now.unwrap_or(0) + step) % sections.max(1));
            }
            VK_LEFT => self.selected = self.selected.saturating_sub(1),
            VK_RIGHT => self.selected = (self.selected + 1).min(last),
            VK_UP => self.selected = self.content.next_row(self.selected, -1.0),
            VK_DOWN => self.selected = self.content.next_row(self.selected, 1.0),
            _ => return,
        }
        let Some(area) = self.content.cells.get(self.selected).map(|cell| cell.area) else { return };
        let top = if self.selected == 0 { 0.0 } else { area.top };
        self.scroll_to(self.scroll.min(top).max(area.bottom - (LIST.bottom - LIST.top)));
    }

    /// Scrolls to a section and selects its first item.
    fn jump(&mut self, section: usize) {
        if let Some(&(_, top)) = self.content.titles.get(section) {
            self.selected = self.content.cells.iter().position(|cell| cell.area.top > top).unwrap_or(0);
            self.scroll_to(top);
        }
    }

    fn point(&self, position: LPARAM) -> (f32, f32) {
        let at = pixels(position);
        (at.x as f32 / self.scale, at.y as f32 / self.scale)
    }

    fn move_pointer(&mut self, position: LPARAM) {
        self.pointer = position;
        let (x, y) = self.point(position);
        match self.press {
            Some(Press::Bar(from)) => {
                let mut at = pixels(position);
                let keep = SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER;
                // SAFETY: plain calls, with a pointer to a local.
                unsafe {
                    let _ = ClientToScreen(self.window, &mut at);
                    let _ = SetWindowPos(self.window, None, at.x - from.x, at.y - from.y, 0, 0, keep);
                }
            }
            Some(Press::List(from, scroll, moved)) if moved || (y - from).abs() > 6.0 => {
                self.press = Some(Press::List(from, scroll, true));
                self.scroll_to(scroll + from - y);
            }
            None if matches!(place(x, y, self.tabs.len()), Place::List) => {
                if let Some(cell) = self.content.cell_at(x, y - LIST.top + self.scroll) {
                    self.selected = cell;
                    self.redraw();
                }
            }
            _ => {}
        }
    }

    fn click(&mut self, position: LPARAM) {
        let (x, y) = self.point(position);
        match place(x, y, self.tabs.len()) {
            Place::Close => self.close(),
            Place::Tab(section) => {
                self.query.clear();
                self.fill();
                self.jump(section);
            }
            Place::List => {
                if let Some(cell) = self.content.cell_at(x, y - LIST.top + self.scroll) {
                    self.selected = cell;
                    self.pick();
                    self.redraw();
                }
            }
            Place::Bar => {}
        }
    }
}

/// Whether a mouse button is down, or was since the last call: a tap on a touchpad is very short.
fn clicked() -> bool {
    // SAFETY: plain calls.
    unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) | GetAsyncKeyState(VK_RBUTTON.0 as i32) != 0 }
}

fn pixels(position: LPARAM) -> POINT {
    POINT { x: position.0 as i16 as i32, y: (position.0 >> 16) as i16 as i32 }
}

/// Where the text cursor blinks on the screen, if the app tells.
fn text_cursor(front: HWND) -> Option<RECT> {
    // SAFETY: plain calls, with pointers to locals of the right type and size.
    unsafe {
        let mut info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        GetGUIThreadInfo(GetWindowThreadProcessId(front, None), &mut info).ok()?;
        let focus = if info.hwndFocus.0 == 0 { front } else { info.hwndFocus };
        let mut found: Option<IAccessible> = None;
        AccessibleObjectFromWindow(focus, OBJID_CARET.0 as u32, &IAccessible::IID, &mut found as *mut _ as _).ok()?;
        let (mut x, mut y, mut width, mut height) = (0, 0, 0, 0);
        found?.accLocation(&mut x, &mut y, &mut width, &mut height, &VARIANT::from(0)).ok()?;
        let cursor = RECT { left: x, top: y, right: x + width.max(1), bottom: y + height };
        let mut window = RECT::default();
        GetWindowRect(front, &mut window).ok()?;
        (height > 0 && IntersectRect(&mut RECT::default(), &cursor, &window).as_bool()).then_some(cursor)
    }
}

/// A number from the user's part of the registry.
pub fn setting(key: PCWSTR, name: PCWSTR) -> Option<u32> {
    let (mut value, mut size) = (0u32, 4u32);
    // SAFETY: `value` has the size that `size` says.
    let result = unsafe {
        let data = Some(&mut value as *mut u32 as *mut c_void);
        RegGetValueW(HKEY_CURRENT_USER, key, name, RRF_RT_REG_DWORD, None, data, Some(&mut size))
    };
    result.is_ok().then_some(value)
}
