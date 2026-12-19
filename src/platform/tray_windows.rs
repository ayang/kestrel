//! Native Windows notification-area (system tray) icon.
//!
//! The icon is hosted by a hidden message window on a dedicated thread. Left
//! click toggles the launcher; right click opens a small menu with
//! "Show / Hide", "Settings…" and "Quit". The icon is re-added when Explorer
//! restarts.

use std::cell::Cell;
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{mpsc, Arc};

use windows_sys::core::{GUID, HRESULT};
use windows_sys::Win32::Foundation::{
    GetLastError, ERROR_CLASS_ALREADY_EXISTS, HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM,
};
use windows_sys::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconFromResourceEx, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW, EnumWindows, GetCursorPos,
    GetMessageW, GetSystemMetrics, GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, PostMessageW, PostQuitMessage, RegisterClassExW,
    RegisterWindowMessageW, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    TrackPopupMenu, TranslateMessage, UnregisterClassW, GWLP_USERDATA, GWL_EXSTYLE, HICON,
    LR_DEFAULTCOLOR, MF_SEPARATOR, MF_STRING, MSG, SM_CXSMICON, SWP_FRAMECHANGED, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_SHOWMINNOACTIVE, TPM_BOTTOMALIGN,
    TPM_LEFTALIGN, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_CLOSE, WM_DESTROY,
    WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WNDCLASSEXW, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
    WS_OVERLAPPED,
};

type ToggleCallback = Arc<dyn Fn(Option<String>) + Send + Sync>;
type SettingsCallback = Arc<dyn Fn(Option<String>) + Send + Sync>;
type QuitCallback = Arc<dyn Fn() + Send + Sync>;

const CLSID_TASKBAR_LIST: GUID =
    GUID::from_u128(0x56fdf344_fd6d_11d0_958a_006097c9a090);
const IID_ITASKBAR_LIST: GUID = GUID::from_u128(0x56fdf342_fd6d_11d0_958a_006097c9a090);

#[allow(non_snake_case)]
#[repr(C)]
struct IUnknownVtbl {
    QueryInterface:
        unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    AddRef: unsafe extern "system" fn(*mut c_void) -> u32,
    Release: unsafe extern "system" fn(*mut c_void) -> u32,
}

#[allow(non_snake_case)]
#[repr(C)]
struct ITaskbarListVtbl {
    parent: IUnknownVtbl,
    HrInit: unsafe extern "system" fn(*mut ITaskbarList) -> HRESULT,
    AddTab: unsafe extern "system" fn(*mut ITaskbarList, HWND) -> HRESULT,
    DeleteTab: unsafe extern "system" fn(*mut ITaskbarList, HWND) -> HRESULT,
    ActivateTab: unsafe extern "system" fn(*mut ITaskbarList, HWND) -> HRESULT,
    SetActiveAlt: unsafe extern "system" fn(*mut ITaskbarList, HWND) -> HRESULT,
}

#[allow(non_snake_case)]
#[repr(C)]
struct ITaskbarList {
    lpVtbl: *const ITaskbarListVtbl,
}

thread_local! {
    static TASKBAR_LIST: Cell<*mut ITaskbarList> = const { Cell::new(null_mut()) };
}

unsafe fn taskbar_list() -> *mut ITaskbarList {
    TASKBAR_LIST.with(|slot| {
        let existing = slot.get();
        if !existing.is_null() {
            return existing;
        }
        // Keep COM initialized on the UI thread for the process lifetime.
        let _ = CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);
        let mut object: *mut c_void = null_mut();
        let hr = CoCreateInstance(
            &CLSID_TASKBAR_LIST,
            null_mut(),
            CLSCTX_ALL,
            &IID_ITASKBAR_LIST,
            &mut object,
        );
        if hr < 0 || object.is_null() {
            return null_mut();
        }
        let list = object as *mut ITaskbarList;
        let hr = ((*(*list).lpVtbl).HrInit)(list);
        if hr < 0 {
            return null_mut();
        }
        slot.set(list);
        list
    })
}

unsafe extern "system" fn find_kestrel_window(hwnd: HWND, lparam: LPARAM) -> i32 {
    let state = &mut *(lparam as *mut (u32, HWND));
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if pid != state.0 {
        return 1;
    }
    let len = GetWindowTextLengthW(hwnd);
    if len <= 0 {
        return 1;
    }
    let mut buffer = vec![0u16; len as usize + 1];
    let copied = GetWindowTextW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32);
    let title = String::from_utf16_lossy(&buffer[..copied.max(0) as usize]);
    if title == "Kestrel" {
        state.1 = hwnd;
        return 0;
    }
    1
}

fn own_main_window() -> HWND {
    let mut state: (u32, HWND) = (std::process::id(), null_mut());
    unsafe {
        EnumWindows(
            Some(find_kestrel_window),
            &mut state as *mut (u32, HWND) as LPARAM,
        );
    }
    state.1
}

/// Mark the launcher window as a tool window (no taskbar/Alt-Tab entry) or
/// restore a normal app window style.
unsafe fn apply_toolwindow_style(window: HWND, tool: bool) -> bool {
    let current = GetWindowLongPtrW(window, GWL_EXSTYLE) as u32;
    let desired = if tool {
        (current | WS_EX_TOOLWINDOW) & !WS_EX_APPWINDOW
    } else {
        (current & !WS_EX_TOOLWINDOW) | WS_EX_APPWINDOW
    };
    if current == desired {
        return false;
    }
    SetWindowLongPtrW(window, GWL_EXSTYLE, desired as isize);
    SetWindowPos(
        window,
        null_mut(),
        0,
        0,
        0,
        0,
        SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
    );
    true
}

/// Hide the launcher from the taskbar while keeping it in the iconic state so
/// winit still dispatches `RedrawRequested` and wake flags are processed.
pub fn minimize_to_tray() {
    unsafe {
        let window = own_main_window();
        if window.is_null() {
            return;
        }
        apply_toolwindow_style(window, true);
        // Hide/show forces Explorer to re-evaluate the window style immediately.
        ShowWindow(window, SW_HIDE);
        ShowWindow(window, SW_SHOWMINNOACTIVE);
    }
}

/// Add or remove the launcher window's taskbar tab on the UI thread. Winit's
/// startup `skip_taskbar` only calls `ITaskbarList::DeleteTab`, which Explorer
/// can undo when the window is shown; `WS_EX_TOOLWINDOW` keeps the window out
/// of the taskbar reliably while "Hide window to tray" is enabled.
pub fn set_taskbar_tab_visible(visible: bool) -> bool {
    unsafe {
        let window = own_main_window();
        if window.is_null() {
            return false;
        }
        apply_toolwindow_style(window, !visible);
        let list = taskbar_list();
        if !list.is_null() {
            let vtbl = (*list).lpVtbl;
            if visible {
                let _ = ((*vtbl).AddTab)(list, window);
            } else {
                let _ = ((*vtbl).DeleteTab)(list, window);
            }
        }
        true
    }
}

const TRAY_ICON_ID: u32 = 1;
const TRAY_CALLBACK_MESSAGE: u32 = WM_APP + 1;
const MENU_SHOW_HIDE: usize = 1;
const MENU_SETTINGS: usize = 2;
const MENU_QUIT: usize = 3;
const TRAY_WINDOW_CLASS: &str = "KestrelTrayWindow";

static TRAY_STARTED: AtomicBool = AtomicBool::new(false);
static TRAY_HWND: AtomicIsize = AtomicIsize::new(0);

struct TrayState {
    hwnd: HWND,
    hicon: HICON,
    toggle: ToggleCallback,
    settings: SettingsCallback,
    quit: QuitCallback,
    taskbar_created_message: u32,
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Build a 32-bit icon resource (RT_ICON layout: BITMAPINFOHEADER, bottom-up
/// BGRA pixels, then the AND mask) from the RGBA application mark.
fn icon_resource(size: u32) -> Vec<u8> {
    let icon = crate::icons::app_icon_sized(size);
    let width = icon.width;
    let height = icon.height;
    let xor_size = width * height * 4;
    let mask_stride = width.div_ceil(32) * 4;
    let and_size = mask_stride * height;
    let mut out = Vec::with_capacity(40 + (xor_size + and_size) as usize);
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(width as i32).to_le_bytes());
    out.extend_from_slice(&((height * 2) as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(xor_size + and_size).to_le_bytes());
    for _ in 0..4 {
        out.extend_from_slice(&0u32.to_le_bytes());
    }
    for y in (0..height).rev() {
        let row = (y * width * 4) as usize;
        for x in 0..width as usize {
            let pixel = &icon.rgba[row + x * 4..row + x * 4 + 4];
            out.push(pixel[2]);
            out.push(pixel[1]);
            out.push(pixel[0]);
            out.push(pixel[3]);
        }
    }
    out.resize(out.len() + and_size as usize, 0);
    out
}

unsafe fn create_tray_icon(size: u32) -> Result<HICON, String> {
    let resource = icon_resource(size);
    let hicon = CreateIconFromResourceEx(
        resource.as_ptr(),
        resource.len() as u32,
        1,
        0x0003_0000,
        size as i32,
        size as i32,
        LR_DEFAULTCOLOR,
    );
    if hicon.is_null() {
        Err(format!(
            "Could not build the tray icon: {}",
            std::io::Error::last_os_error()
        ))
    } else {
        Ok(hicon)
    }
}

fn notify_data(hwnd: HWND, hicon: HICON) -> NOTIFYICONDATAW {
    let mut data: NOTIFYICONDATAW = unsafe { zeroed() };
    data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = hwnd;
    data.uID = TRAY_ICON_ID;
    data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    data.uCallbackMessage = TRAY_CALLBACK_MESSAGE;
    data.hIcon = hicon;
    let tip = wide("Kestrel");
    for (slot, unit) in data.szTip.iter_mut().zip(tip) {
        *slot = unit;
    }
    data
}

unsafe fn show_context_menu(state: &TrayState) {
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }
    let show = wide("Show / Hide Kestrel");
    let settings = wide("Settings…");
    let quit = wide("Quit Kestrel");
    AppendMenuW(menu, MF_STRING, MENU_SHOW_HIDE, show.as_ptr());
    AppendMenuW(menu, MF_STRING, MENU_SETTINGS, settings.as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, null());
    AppendMenuW(menu, MF_STRING, MENU_QUIT, quit.as_ptr());
    let mut point = POINT { x: 0, y: 0 };
    GetCursorPos(&mut point);
    SetForegroundWindow(state.hwnd);
    let command = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN | TPM_LEFTALIGN,
        point.x,
        point.y,
        0,
        state.hwnd,
        null(),
    ) as usize;
    DestroyMenu(menu);
    PostMessageW(state.hwnd, WM_NULL, 0, 0);
    match command {
        MENU_SHOW_HIDE => (state.toggle)(None),
        MENU_SETTINGS => (state.settings)(None),
        MENU_QUIT => (state.quit)(),
        _ => {}
    }
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let state_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut TrayState;
    if msg == TRAY_CALLBACK_MESSAGE {
        if !state_ptr.is_null() {
            let state = &*state_ptr;
            match lparam as u32 {
                WM_LBUTTONUP => (state.toggle)(None),
                WM_RBUTTONUP => show_context_menu(state),
                _ => {}
            }
        }
        return 0;
    }
    if !state_ptr.is_null() {
        let state = &*state_ptr;
        if msg != 0 && msg == state.taskbar_created_message {
            let data = notify_data(state.hwnd, state.hicon);
            Shell_NotifyIconW(NIM_ADD, &data);
            return 0;
        }
    }
    match msg {
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            if !state_ptr.is_null() {
                let state = Box::from_raw(state_ptr);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                let data = notify_data(state.hwnd, state.hicon);
                Shell_NotifyIconW(NIM_DELETE, &data);
                DestroyIcon(state.hicon);
            }
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn create_tray_window(
    toggle: ToggleCallback,
    settings: SettingsCallback,
    quit: QuitCallback,
) -> Result<HWND, String> {
    let hinstance = GetModuleHandleW(null()) as HINSTANCE;
    if hinstance.is_null() {
        return Err("Could not obtain the module handle".into());
    }
    let class_name = wide(TRAY_WINDOW_CLASS);
    let window_title = wide("Kestrel Tray");
    let class = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(tray_wnd_proc),
        hInstance: hinstance,
        lpszClassName: class_name.as_ptr(),
        ..zeroed()
    };
    if RegisterClassExW(&class) == 0 {
        let error = GetLastError();
        if error != ERROR_CLASS_ALREADY_EXISTS {
            return Err(format!(
                "Could not register the tray window class ({error})"
            ));
        }
    }
    let hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW,
        class_name.as_ptr(),
        window_title.as_ptr(),
        WS_OVERLAPPED,
        0,
        0,
        0,
        0,
        null_mut(),
        null_mut(),
        hinstance,
        null(),
    );
    if hwnd.is_null() {
        let error = std::io::Error::last_os_error();
        UnregisterClassW(class_name.as_ptr(), hinstance);
        return Err(format!("Could not create the tray window: {error}"));
    }
    let small = GetSystemMetrics(SM_CXSMICON);
    let icon_size = if small > 0 { small as u32 } else { 32 }.clamp(16, 64);
    let hicon = match create_tray_icon(icon_size) {
        Ok(hicon) => hicon,
        Err(error) => {
            DestroyWindow(hwnd);
            UnregisterClassW(class_name.as_ptr(), hinstance);
            return Err(error);
        }
    };
    let taskbar_name = wide("TaskbarCreated");
    let taskbar_created_message = RegisterWindowMessageW(taskbar_name.as_ptr());
    let state = Box::new(TrayState {
        hwnd,
        hicon,
        toggle,
        settings,
        quit,
        taskbar_created_message,
    });
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);
    let data = notify_data(hwnd, hicon);
    if Shell_NotifyIconW(NIM_ADD, &data) == 0 {
        let error = std::io::Error::last_os_error();
        DestroyWindow(hwnd);
        return Err(format!("Could not add the notification-area icon: {error}"));
    }
    Ok(hwnd)
}

unsafe fn run_message_loop() {
    let mut message: MSG = zeroed();
    while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
        TranslateMessage(&message);
        DispatchMessageW(&message);
    }
}

/// Start the notification-area icon. Calling this more than once is a no-op.
pub fn spawn(
    toggle: ToggleCallback,
    settings: SettingsCallback,
    quit: QuitCallback,
) -> Result<(), String> {
    if TRAY_STARTED
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Ok(());
    }
    let (ready_tx, ready_rx) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("kestrel-tray".into())
        .spawn(move || unsafe {
            match create_tray_window(toggle, settings, quit) {
                Ok(hwnd) => {
                    TRAY_HWND.store(hwnd as isize, Ordering::SeqCst);
                    if ready_tx.send(Ok(())).is_err() {
                        DestroyWindow(hwnd);
                        return;
                    }
                    run_message_loop();
                }
                Err(error) => {
                    let _ = ready_tx.send(Err(error));
                }
            }
        });
    if let Err(error) = spawned {
        TRAY_STARTED.store(false, Ordering::SeqCst);
        return Err(format!("Could not start the tray thread: {error}"));
    }
    match ready_rx.recv() {
        Ok(Ok(())) => Ok(()),
        Ok(Err(error)) => {
            TRAY_STARTED.store(false, Ordering::SeqCst);
            Err(error)
        }
        Err(_) => {
            TRAY_STARTED.store(false, Ordering::SeqCst);
            Err("The tray thread stopped before it was ready".into())
        }
    }
}

/// Remove the notification-area icon and stop the tray thread.
pub fn shutdown() {
    let raw = TRAY_HWND.swap(0, Ordering::SeqCst);
    if raw == 0 {
        return;
    }
    let hwnd = raw as HWND;
    unsafe {
        let mut data: NOTIFYICONDATAW = zeroed();
        data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = hwnd;
        data.uID = TRAY_ICON_ID;
        Shell_NotifyIconW(NIM_DELETE, &data);
        PostMessageW(hwnd, WM_CLOSE, 0, 0);
    }
    TRAY_STARTED.store(false, Ordering::SeqCst);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_resource_is_a_32_bit_bottom_up_icon() {
        let size = 16u32;
        let resource = icon_resource(size);
        let header = &resource[..40];
        let u32_at =
            |offset: usize| u32::from_le_bytes(header[offset..offset + 4].try_into().unwrap());
        let u16_at =
            |offset: usize| u16::from_le_bytes(header[offset..offset + 2].try_into().unwrap());
        assert_eq!(u32_at(0), 40);
        assert_eq!(u32_at(4), 16);
        assert_eq!(u32_at(8), 32);
        assert_eq!(u16_at(12), 1);
        assert_eq!(u16_at(14), 32);
        assert_eq!(u32_at(16), 0);
        let and_size = 4 * size;
        assert_eq!(u32_at(20), size * size * 4 + and_size);
        assert_eq!(resource.len(), 40 + (size * size * 4 + and_size) as usize);

        let source = crate::icons::app_icon_sized(size);
        let last_row = (size as usize - 1) * size as usize * 4;
        let first_pixel = &resource[40..44];
        assert_eq!(first_pixel[0], source.rgba[last_row + 2]);
        assert_eq!(first_pixel[1], source.rgba[last_row + 1]);
        assert_eq!(first_pixel[2], source.rgba[last_row]);
        assert_eq!(first_pixel[3], source.rgba[last_row + 3]);
    }

    #[test]
    fn tray_window_creates_and_destroys_the_icon() {
        let toggle: ToggleCallback = Arc::new(|_| {});
        let settings: SettingsCallback = Arc::new(|_| {});
        let quit: QuitCallback = Arc::new(|| {});
        let hwnd = unsafe {
            create_tray_window(toggle, settings, quit).expect("tray window should be created")
        };
        assert!(!hwnd.is_null());
        assert!(unsafe { DestroyWindow(hwnd) } != 0);
        let class_name = wide(TRAY_WINDOW_CLASS);
        let hinstance = unsafe { GetModuleHandleW(null()) as HINSTANCE };
        unsafe {
            UnregisterClassW(class_name.as_ptr(), hinstance);
        }
    }
}
