//! RayCraft: sharp window icons on Windows.
//!
//! Tauri only uses the first entry of `icons/icon.ico` (16x16) and only sets
//! `ICON_SMALL`; `ICON_BIG` stays empty, so the taskbar and Alt-Tab scale the
//! 16x16 image up. tauri-build already embeds the whole `icon.ico` (all sizes)
//! as resource 32512, so this loads the sizes Windows asks for at the window's
//! DPI from that resource and sets both icons. Failures only leave Tauri's
//! icon in place.

#[cfg(target_os = "windows")]
pub fn apply<R: tauri::Runtime>(window: &tauri::WebviewWindow<R>) {
    use std::ffi::c_void;

    #[link(name = "user32")]
    extern "system" {
        fn LoadImageW(
            instance: *mut c_void,
            name: *const u16,
            kind: u32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> *mut c_void;
        fn GetDpiForWindow(hwnd: *mut c_void) -> u32;
        fn GetSystemMetricsForDpi(index: i32, dpi: u32) -> i32;
        fn SendMessageW(hwnd: *mut c_void, msg: u32, wparam: usize, lparam: isize) -> isize;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    }

    const APP_ICON_RESOURCE: usize = 32512; // tauri-build: set_icon_with_id(.., "32512")
    const IMAGE_ICON: u32 = 1;
    const LR_SHARED: u32 = 0x8000;
    const WM_SETICON: u32 = 0x0080;
    const ICON_SMALL: usize = 0;
    const ICON_BIG: usize = 1;
    const SM_CXICON: i32 = 11;
    const SM_CYICON: i32 = 12;
    const SM_CXSMICON: i32 = 49;
    const SM_CYSMICON: i32 = 50;

    let hwnd = match window.hwnd() {
        Ok(hwnd) => hwnd.0 as *mut c_void,
        Err(error) => {
            log::warn!("[window-icon] No window handle for '{}': {error}", window.label());
            return;
        }
    };
    // SAFETY: plain Win32 calls on a live window handle of this process; the
    // icons are loaded with LR_SHARED, so Windows owns and frees them.
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let dpi = match GetDpiForWindow(hwnd) {
            0 => 96,
            dpi => dpi,
        };
        for (which, cx, cy) in [(ICON_BIG, SM_CXICON, SM_CYICON), (ICON_SMALL, SM_CXSMICON, SM_CYSMICON)] {
            let icon = LoadImageW(
                instance,
                APP_ICON_RESOURCE as *const u16,
                IMAGE_ICON,
                GetSystemMetricsForDpi(cx, dpi),
                GetSystemMetricsForDpi(cy, dpi),
                LR_SHARED,
            );
            if icon.is_null() {
                log::warn!("[window-icon] Icon resource not found; keeping Tauri's icon");
                return;
            }
            SendMessageW(hwnd, WM_SETICON, which, icon as isize);
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub fn apply<R: tauri::Runtime>(_window: &tauri::WebviewWindow<R>) {}
