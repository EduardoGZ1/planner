//! Native Windows tray icon and main-window visibility controls.

#[cfg(windows)]
mod platform {
    use std::{
        ffi::c_void,
        io,
        mem::{size_of, zeroed},
        ptr::{null, null_mut},
        sync::atomic::{AtomicPtr, Ordering},
    };

    type Hwnd = *mut c_void;
    type Hicon = *mut c_void;
    type Hmenu = *mut c_void;
    type Bool = i32;
    type Uint = u32;
    type Dword = u32;
    type Wparam = usize;
    type Lparam = isize;
    type Lresult = isize;
    type SubclassProc =
        Option<unsafe extern "system" fn(Hwnd, Uint, Wparam, Lparam, usize, usize) -> Lresult>;

    const NIM_ADD: Dword = 0;
    const NIM_DELETE: Dword = 2;
    const NIF_MESSAGE: Dword = 0x1;
    const NIF_ICON: Dword = 0x2;
    const NIF_TIP: Dword = 0x4;
    const WM_APP: Uint = 0x8000;
    const WM_CLOSE: Uint = 0x0010;
    const WM_SIZE: Uint = 0x0005;
    const WM_SHOWWINDOW: Uint = 0x0018;
    const SIZE_MINIMIZED: Uint = 1;
    const WM_LBUTTONUP: Uint = 0x0202;
    const WM_LBUTTONDBLCLK: Uint = 0x0203;
    const WM_RBUTTONUP: Uint = 0x0205;
    const WM_NCDESTROY: Uint = 0x0082;
    const WM_TRAY_CALLBACK: Uint = WM_APP + 0x41;
    const WM_SETICON: Uint = 0x0080;
    const SW_HIDE: i32 = 0;
    const SW_SHOW: i32 = 5;
    const SW_RESTORE: i32 = 9;
    const MF_STRING: Uint = 0;
    const TPM_RIGHTBUTTON: Uint = 0x0002;
    const TPM_RETURNCMD: Uint = 0x0100;
    const OPEN_COMMAND: usize = 1;
    const EXIT_COMMAND: usize = 2;
    const SUBCLASS_ID: usize = 0x4441_594D;
    const TRAY_ID: Uint = 1;

    #[repr(C)]
    struct NotifyIconDataW {
        cb_size: Dword,
        hwnd: Hwnd,
        id: Uint,
        flags: Uint,
        callback_message: Uint,
        icon: Hicon,
        tip: [u16; 128],
        state: Dword,
        state_mask: Dword,
        info: [u16; 256],
        timeout_or_version: Uint,
        info_title: [u16; 64],
        info_flags: Dword,
        guid_item: [u8; 16],
        balloon_icon: Hicon,
    }

    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn Shell_NotifyIconW(message: Dword, data: *const NotifyIconDataW) -> Bool;
    }

    #[link(name = "comctl32")]
    unsafe extern "system" {
        fn SetWindowSubclass(hwnd: Hwnd, proc: SubclassProc, id: usize, data: usize) -> Bool;
        fn RemoveWindowSubclass(hwnd: Hwnd, proc: SubclassProc, id: usize) -> Bool;
        fn DefSubclassProc(hwnd: Hwnd, message: Uint, wparam: Wparam, lparam: Lparam) -> Lresult;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn LoadIconW(instance: Hwnd, name: *const u16) -> Hicon;
        fn SendMessageW(hwnd: Hwnd, message: Uint, wparam: Wparam, lparam: Lparam) -> Lresult;
        fn ShowWindow(hwnd: Hwnd, command: i32) -> Bool;
        fn IsWindow(hwnd: Hwnd) -> Bool;
        fn IsWindowVisible(hwnd: Hwnd) -> Bool;
        fn SetForegroundWindow(hwnd: Hwnd) -> Bool;
        fn CreatePopupMenu() -> Hmenu;
        fn AppendMenuW(menu: Hmenu, flags: Uint, id: usize, text: *const u16) -> Bool;
        fn GetCursorPos(point: *mut Point) -> Bool;
        fn TrackPopupMenu(
            menu: Hmenu,
            flags: Uint,
            x: i32,
            y: i32,
            reserved: i32,
            hwnd: Hwnd,
            rect: *const c_void,
        ) -> Uint;
        fn DestroyMenu(menu: Hmenu) -> Bool;
        fn PostQuitMessage(exit_code: i32);
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleW(name: *const u16) -> Hwnd;
    }

    fn app_icon() -> Hicon {
        unsafe {
            let icon = LoadIconW(GetModuleHandleW(null()), 1usize as *const u16);
            if icon.is_null() {
                LoadIconW(null_mut(), 32512usize as *const u16)
            } else {
                icon
            }
        }
    }

    fn last_os_error() -> io::Error {
        io::Error::last_os_error()
    }

    fn tray_data(hwnd: Hwnd) -> NotifyIconDataW {
        let mut data: NotifyIconDataW = unsafe { zeroed() };
        data.cb_size = size_of::<NotifyIconDataW>() as Dword;
        data.hwnd = hwnd;
        data.id = TRAY_ID;
        data.flags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        data.callback_message = WM_TRAY_CALLBACK;
        data.icon = app_icon();
        let tip: Vec<u16> = "Daymark".encode_utf16().chain(std::iter::once(0)).collect();
        data.tip[..tip.len()].copy_from_slice(&tip);
        data
    }

    /// Owns a system-tray icon attached to the GPUI main window.
    /// Keep this value alive for the lifetime of the application.
    pub struct WindowsTray {
        hwnd: Hwnd,
        // Box keeps the callback state at a stable address for SetWindowSubclass.
        // The companion HWND is borrowed; GPUI owns and destroys both windows.
        state: Box<TrayState>,
    }

    struct TrayState {
        companion_hwnd: AtomicPtr<c_void>,
    }

    impl TrayState {
        fn companion_hwnd(&self) -> Hwnd {
            self.companion_hwnd.load(Ordering::Acquire)
        }

        fn set_companion_hwnd(&self, hwnd: Hwnd) {
            self.companion_hwnd.store(hwnd, Ordering::Release);
        }
    }

    impl WindowsTray {
        /// Install tray icon and click/context-menu handling for a GPUI HWND.
        pub fn install(main_hwnd: *mut c_void) -> io::Result<Self> {
            if main_hwnd.is_null() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "main HWND is null",
                ));
            }
            let hwnd = main_hwnd;
            let icon = app_icon();
            unsafe {
                SendMessageW(hwnd, WM_SETICON, 0, icon as isize);
                SendMessageW(hwnd, WM_SETICON, 1, icon as isize);
            }
            let state = Box::new(TrayState {
                companion_hwnd: AtomicPtr::new(null_mut()),
            });
            let ref_data = (&*state as *const TrayState) as usize;
            let subclassed =
                unsafe { SetWindowSubclass(hwnd, Some(tray_window_proc), SUBCLASS_ID, ref_data) };
            if subclassed == 0 {
                return Err(last_os_error());
            }
            let data = tray_data(hwnd);
            if unsafe { Shell_NotifyIconW(NIM_ADD, &data) } == 0 {
                unsafe {
                    RemoveWindowSubclass(hwnd, Some(tray_window_proc), SUBCLASS_ID);
                }
                return Err(last_os_error());
            }
            Ok(Self { hwnd, state })
        }

        /// Register a GPUI companion window whose visibility follows the main window.
        /// Call on the GPUI UI thread after creating the window. The HWND is borrowed
        /// and must remain valid until this tray is dropped.
        pub fn attach_companion_window(&self, widget_hwnd: *mut c_void) -> io::Result<()> {
            if widget_hwnd.is_null()
                || widget_hwnd == self.hwnd
                || unsafe { IsWindow(widget_hwnd) } == 0
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "companion HWND must be a valid window distinct from main HWND",
                ));
            }
            self.state.set_companion_hwnd(widget_hwnd);
            Ok(())
        }

        pub fn show_main(&self) {
            unsafe {
                show_companion(&self.state, false);
                ShowWindow(self.hwnd, SW_RESTORE);
                SetForegroundWindow(self.hwnd);
            }
        }

        pub fn hide_main(&self) {
            unsafe {
                ShowWindow(self.hwnd, SW_HIDE);
                show_companion(&self.state, true);
            }
        }

        pub fn toggle_main(&self) {
            if unsafe { IsWindowVisible(self.hwnd) } != 0 {
                self.hide_main();
            } else {
                self.show_main();
            }
        }
    }

    impl Drop for WindowsTray {
        fn drop(&mut self) {
            let data = tray_data(self.hwnd);
            unsafe {
                Shell_NotifyIconW(NIM_DELETE, &data);
                RemoveWindowSubclass(self.hwnd, Some(tray_window_proc), SUBCLASS_ID);
            }
        }
    }

    unsafe extern "system" fn tray_window_proc(
        hwnd: Hwnd,
        message: Uint,
        wparam: Wparam,
        lparam: Lparam,
        _subclass_id: usize,
        ref_data: usize,
    ) -> Lresult {
        let state = if ref_data == 0 {
            None
        } else {
            Some(unsafe { &*(ref_data as *const TrayState) })
        };
        // Keep close and minimize actions in the tray without a GPUI context.
        if message == WM_CLOSE || (message == WM_SIZE && wparam as Uint == SIZE_MINIMIZED) {
            unsafe {
                ShowWindow(hwnd, SW_HIDE);
                if let Some(state) = state {
                    show_companion(state, true);
                }
            }
            return 0;
        } else if message == WM_SHOWWINDOW {
            if wparam != 0 {
                if let Some(state) = state {
                    unsafe { show_companion(state, false) };
                }
            }
        } else if message == WM_TRAY_CALLBACK {
            match lparam as Uint {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                    unsafe {
                        if let Some(state) = state {
                            show_companion(state, false);
                        }
                        ShowWindow(hwnd, SW_RESTORE);
                        SetForegroundWindow(hwnd);
                    }
                    return 0;
                }
                WM_RBUTTONUP => {
                    show_context_menu(hwnd, state);
                    return 0;
                }
                _ => {}
            }
        } else if message == WM_NCDESTROY {
            let data = tray_data(hwnd);
            unsafe {
                Shell_NotifyIconW(NIM_DELETE, &data);
            }
        }

        unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
    }

    unsafe fn show_companion(state: &TrayState, visible: bool) {
        let hwnd = state.companion_hwnd();
        if !hwnd.is_null() {
            unsafe { ShowWindow(hwnd, if visible { SW_SHOW } else { SW_HIDE }) };
        }
    }

    fn show_context_menu(hwnd: Hwnd, state: Option<&TrayState>) {
        let menu = unsafe { CreatePopupMenu() };
        if menu.is_null() {
            return;
        }
        let open: Vec<u16> = "Abrir Daymark"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let exit: Vec<u16> = "Sair".encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            AppendMenuW(menu, MF_STRING, OPEN_COMMAND, open.as_ptr());
            AppendMenuW(menu, MF_STRING, EXIT_COMMAND, exit.as_ptr());
            let mut point = Point { x: 0, y: 0 };
            GetCursorPos(&mut point);
            SetForegroundWindow(hwnd);
            let selected = TrackPopupMenu(
                menu,
                TPM_RIGHTBUTTON | TPM_RETURNCMD,
                point.x,
                point.y,
                0,
                hwnd,
                null(),
            );
            DestroyMenu(menu);
            match selected as usize {
                OPEN_COMMAND => {
                    if let Some(state) = state {
                        show_companion(state, false);
                    }
                    ShowWindow(hwnd, SW_RESTORE);
                    SetForegroundWindow(hwnd);
                }
                EXIT_COMMAND => PostQuitMessage(0),
                _ => {}
            }
        }
    }
}

#[cfg(windows)]
pub use platform::WindowsTray;
