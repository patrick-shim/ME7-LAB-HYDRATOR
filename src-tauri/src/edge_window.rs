//! The Edge window a sign-in opened in: the app brings it to the front, sees
//! when it is closed, and closes it when the sign-in is over. Windows only:
//! on a Mac, and in the default browser, the app cannot tell its own window
//! from the others.

/// A window the app can follow.
pub trait Window: Send + Sync {
    fn is_open(&self) -> bool;
    /// Gives it the size of a sign-in, in the middle of the app's window.
    fn place(&self);
    fn show(&self);
    fn close(&self);
}

/// One of Edge's windows without tabs, by its handle.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct EdgeWindow(isize);

/// Whether windows can be followed here.
pub const FOLLOWS: bool = cfg!(windows);

/// Edge's windows without tabs that are open now. The app compares two such
/// lists to know the one it opened.
#[cfg(not(windows))]
pub fn all() -> Vec<EdgeWindow> {
    vec![]
}

#[cfg(windows)]
pub fn all() -> Vec<EdgeWindow> {
    extern "system" fn each(window: isize, found: isize) -> i32 {
        // SAFETY: `found` is the list below, which lives for the whole call.
        let found = unsafe { &mut *(found as *mut Vec<EdgeWindow>) };
        if win32::is_edge_without_tabs(window) {
            found.push(EdgeWindow(window));
        }
        1
    }
    let mut found: Vec<EdgeWindow> = vec![];
    // SAFETY: EnumWindows calls `each` only before it returns.
    unsafe {
        win32::EnumWindows(each, &mut found as *mut Vec<EdgeWindow> as isize);
    }
    found
}

/// The window opened since `before` was listed.
pub fn opened_since(before: &[EdgeWindow]) -> Option<EdgeWindow> {
    all().into_iter().find(|window| !before.contains(window))
}

/// A place on the screen, in dots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
struct Bounds {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

/// Microsoft's sign-in page with a few accounts fits in this, at 100 %.
#[cfg_attr(not(windows), allow(dead_code))]
const SIGN_IN_SIZE: (i32, i32) = (480, 600);

/// The sign-in window in the middle of the app's window (`over`) and wholly on
/// its screen (`area`). 96 `dots` an inch are 100 %.
#[cfg_attr(not(windows), allow(dead_code))]
fn sign_in_bounds(over: Bounds, area: Bounds, dots: u32) -> Bounds {
    let scaled = |size: i32| size * i32::try_from(dots.max(96)).unwrap_or(96) / 96;
    let along = |size: i32, from: i32, to: i32, first: i32, last: i32| {
        let size = scaled(size).min(last - first);
        let start = ((from + to - size) / 2).min(last - size).max(first);
        (start, start + size)
    };
    let (left, right) = along(SIGN_IN_SIZE.0, over.left, over.right, area.left, area.right);
    let (top, bottom) = along(SIGN_IN_SIZE.1, over.top, over.bottom, area.top, area.bottom);
    Bounds { left, top, right, bottom }
}

/// Edge ends the title of a window with tabs with its own name, in every
/// language ("New tab - Lab - Microsoft Edge"); a window of its own has only the
/// page's title.
#[cfg_attr(not(windows), allow(dead_code))]
fn has_no_tabs(title: &str) -> bool {
    let title = title.trim();
    !title.is_empty() && !title.ends_with("Edge")
}

#[cfg(not(windows))]
impl Window for EdgeWindow {
    fn is_open(&self) -> bool {
        false
    }
    fn place(&self) {}
    fn show(&self) {}
    fn close(&self) {}
}

#[cfg(windows)]
impl Window for EdgeWindow {
    fn is_open(&self) -> bool {
        // SAFETY: both take any value and only answer for a window that is there.
        unsafe { win32::IsWindow(self.0) != 0 && win32::IsWindowVisible(self.0) != 0 }
    }

    /// Edge opens it as large as its last window without tabs.
    fn place(&self) {
        let app = crate::prereqs::OWNER_WINDOW.load(std::sync::atomic::Ordering::Relaxed);
        // The command line has no window: the middle of the screen, then.
        let on = if app == 0 { self.0 } else { app };
        let Some((area, dots)) = win32::screen_of(on) else { return };
        let over = if app == 0 { area } else { win32::bounds(app).unwrap_or(area) };
        let at = sign_in_bounds(over, area, dots);
        // On another screen than the app Edge first adapts its size to that
        // screen's scale: the second call gives it the size meant here.
        win32::move_to(self.0, at);
        win32::move_to(self.0, at);
    }

    fn show(&self) {
        const RESTORE: i32 = 9;
        // SAFETY: plain calls on a window handle; a window that is gone is refused.
        unsafe {
            if win32::IsIconic(self.0) != 0 {
                win32::ShowWindow(self.0, RESTORE);
            }
            win32::SetForegroundWindow(self.0);
        }
    }

    /// Only while it still is what it was: a window without tabs.
    fn close(&self) {
        const CLOSE: u32 = 0x10;
        if win32::is_edge_without_tabs(self.0) {
            // SAFETY: asks the window to close, as its X button does.
            unsafe {
                win32::PostMessageW(self.0, CLOSE, 0, 0);
            }
        }
    }
}

#[cfg(windows)]
mod win32 {
    use super::Bounds;

    /// Windows' MONITORINFO.
    #[repr(C)]
    struct Screen {
        size: u32,
        whole: Bounds,
        /// Without the taskbar.
        work: Bounds,
        flags: u32,
    }

    #[link(name = "user32")]
    extern "system" {
        pub fn EnumWindows(each: extern "system" fn(isize, isize) -> i32, with: isize) -> i32;
        pub fn IsWindow(window: isize) -> i32;
        pub fn IsWindowVisible(window: isize) -> i32;
        pub fn IsIconic(window: isize) -> i32;
        pub fn ShowWindow(window: isize, how: i32) -> i32;
        pub fn SetForegroundWindow(window: isize) -> i32;
        pub fn PostMessageW(window: isize, message: u32, w: usize, l: isize) -> i32;
        fn IsZoomed(window: isize) -> i32;
        fn GetWindowRect(window: isize, bounds: *mut Bounds) -> i32;
        fn GetDpiForWindow(window: isize) -> u32;
        fn MonitorFromWindow(window: isize, otherwise: u32) -> isize;
        fn GetMonitorInfoW(screen: isize, info: *mut Screen) -> i32;
        fn SetWindowPos(window: isize, after: isize, left: i32, top: i32, width: i32, height: i32, flags: u32) -> i32;
        fn GetWindow(window: isize, which: u32) -> isize;
        fn GetClassNameW(window: isize, name: *mut u16, length: i32) -> i32;
        fn GetWindowTextW(window: isize, text: *mut u16, length: i32) -> i32;
        fn GetWindowThreadProcessId(window: isize, process: *mut u32) -> u32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, process: u32) -> isize;
        fn QueryFullProcessImageNameW(process: isize, flags: u32, name: *mut u16, length: *mut u32) -> i32;
        fn CloseHandle(handle: isize) -> i32;
    }

    fn text(read: impl FnOnce(*mut u16, i32) -> i32) -> String {
        let mut buffer = [0u16; 512];
        let length = read(buffer.as_mut_ptr(), buffer.len() as i32);
        String::from_utf16_lossy(&buffer[..usize::try_from(length).unwrap_or(0).min(buffer.len())])
    }

    /// The program a window belongs to, such as msedge.exe.
    fn program(window: isize) -> String {
        const QUERY_LIMITED_INFORMATION: u32 = 0x1000;
        let mut path = [0u16; 1024];
        let mut length = path.len() as u32;
        let mut id = 0;
        // SAFETY: the buffer and its length belong together, and the handle is closed.
        let read = unsafe {
            GetWindowThreadProcessId(window, &mut id);
            let process = OpenProcess(QUERY_LIMITED_INFORMATION, 0, id);
            if process == 0 {
                return String::new();
            }
            let read = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut length);
            CloseHandle(process);
            read
        };
        if read == 0 {
            return String::new();
        }
        String::from_utf16_lossy(&path[..length as usize]).rsplit('\\').next().unwrap_or_default().to_ascii_lowercase()
    }

    pub fn bounds(window: isize) -> Option<Bounds> {
        let mut bounds = Bounds { left: 0, top: 0, right: 0, bottom: 0 };
        // SAFETY: fills the struct above. A minimized window has no place.
        unsafe { (IsIconic(window) == 0 && GetWindowRect(window, &mut bounds) != 0).then_some(bounds) }
    }

    /// The usable part of the screen a window is on, and its dots an inch.
    pub fn screen_of(window: isize) -> Option<(Bounds, u32)> {
        const NEAREST: u32 = 2;
        let none = Bounds { left: 0, top: 0, right: 0, bottom: 0 };
        let mut info = Screen { size: std::mem::size_of::<Screen>() as u32, whole: none, work: none, flags: 0 };
        // SAFETY: fills the struct above, which says its own size.
        unsafe { (GetMonitorInfoW(MonitorFromWindow(window, NEAREST), &mut info) != 0).then(|| (info.work, GetDpiForWindow(window))) }
    }

    pub fn move_to(window: isize, at: Bounds) {
        const RESTORE: i32 = 9;
        const NO_ACTIVATE_NO_ORDER: u32 = 0x10 | 0x4;
        // SAFETY: plain calls on a window handle; a window that is gone is refused.
        unsafe {
            if IsZoomed(window) != 0 {
                ShowWindow(window, RESTORE);
            }
            SetWindowPos(window, 0, at.left, at.top, at.right - at.left, at.bottom - at.top, NO_ACTIVATE_NO_ORDER);
        }
    }

    pub fn is_edge_without_tabs(window: isize) -> bool {
        const OWNER: u32 = 4;
        // SAFETY: plain reads; every buffer is given with its own length.
        let (shown, owner) = unsafe { (IsWindowVisible(window) != 0, GetWindow(window, OWNER)) };
        // Edge's menus and bubbles belong to another window.
        shown
            && owner == 0
            && text(|name, length| unsafe { GetClassNameW(window, name, length) }).eq_ignore_ascii_case("chrome_widgetwin_1")
            && super::has_no_tabs(&text(|title, length| unsafe { GetWindowTextW(window, title, length) }))
            && program(window) == "msedge.exe"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sign_in_window_is_small_in_the_middle_of_the_app_and_on_its_screen() {
        let at = |left, top, right, bottom| Bounds { left, top, right, bottom };
        let screen = at(0, 0, 1920, 1040);
        assert_eq!(sign_in_bounds(at(100, 100, 1380, 980), screen, 96), at(500, 240, 980, 840));
        assert_eq!(sign_in_bounds(at(152, 152, 2094, 1528), at(0, 0, 2304, 1464), 144), at(763, 390, 1483, 1290), "150 %");
        assert_eq!(sign_in_bounds(at(-900, 700, 300, 1500), screen, 96), at(0, 440, 480, 1040), "an app half off the screen");
        assert_eq!(sign_in_bounds(at(-1920, 0, -640, 900), at(-1920, 0, 0, 1040), 96), at(-1520, 150, -1040, 750), "a screen on the left");
        assert_eq!(sign_in_bounds(at(0, 0, 1280, 600), at(0, 0, 1280, 600), 96), at(400, 0, 880, 600), "a low screen");
    }

    #[test]
    fn a_window_with_tabs_is_never_taken_for_the_sign_in_window() {
        for tabs in ["New tab - Lab - Microsoft\u{200b} Edge", "새 탭 및 페이지 2개 더 보기 - 개발 - Microsoft Edge", "[InPrivate] - Microsoft Edge", "", "  "] {
            assert!(!has_no_tabs(tabs), "{tabs}");
        }
        for page in ["사용자 계정 로그인", "사용자 계정 로그인 - [InPrivate]", "Sign in to your account", "login.microsoftonline.com/contoso.com/oauth2"] {
            assert!(has_no_tabs(page), "{page}");
        }
    }
}
