//! The Edge window a sign-in opened in: the app brings it to the front, sees
//! when it is closed, and closes it when the sign-in is over. Windows only:
//! on a Mac, and in the default browser, the app cannot tell its own window
//! from the others.

/// A window the app can follow.
pub trait Window: Send + Sync {
    fn is_open(&self) -> bool;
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
    fn show(&self) {}
    fn close(&self) {}
}

#[cfg(windows)]
impl Window for EdgeWindow {
    fn is_open(&self) -> bool {
        // SAFETY: both take any value and only answer for a window that is there.
        unsafe { win32::IsWindow(self.0) != 0 && win32::IsWindowVisible(self.0) != 0 }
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
    #[link(name = "user32")]
    extern "system" {
        pub fn EnumWindows(each: extern "system" fn(isize, isize) -> i32, with: isize) -> i32;
        pub fn IsWindow(window: isize) -> i32;
        pub fn IsWindowVisible(window: isize) -> i32;
        pub fn IsIconic(window: isize) -> i32;
        pub fn ShowWindow(window: isize, how: i32) -> i32;
        pub fn SetForegroundWindow(window: isize) -> i32;
        pub fn PostMessageW(window: isize, message: u32, w: usize, l: isize) -> i32;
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
    fn a_window_with_tabs_is_never_taken_for_the_sign_in_window() {
        for tabs in ["New tab - Lab - Microsoft\u{200b} Edge", "새 탭 및 페이지 2개 더 보기 - 개발 - Microsoft Edge", "[InPrivate] - Microsoft Edge", "", "  "] {
            assert!(!has_no_tabs(tabs), "{tabs}");
        }
        for page in ["사용자 계정 로그인", "Sign in to your account", "login.microsoftonline.com/contoso.com/oauth2"] {
            assert!(has_no_tabs(page), "{page}");
        }
    }
}
