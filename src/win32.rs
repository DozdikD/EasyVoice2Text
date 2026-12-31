//! Win32 plumbing: glass window chrome (LWA_ALPHA, DWM corners/dark mode),
//! the mic icon, the tray icon, the low-level keyboard hook thread, synthetic
//! Ctrl+V paste and the hotkey-capture key mapping.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::mpsc;
use std::sync::Mutex;

use eframe::egui::Context;
use global_hotkey::hotkey::{Code, Modifiers};

use windows_sys::Win32::Foundation::{ERROR_CLASS_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, SetLastError, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_SYSTEMBACKDROP_TYPE,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
};
use windows_sys::Win32::Graphics::Gdi::{
    CreateDIBSection, DeleteObject, GetDC, GetDeviceCaps, GetStockObject, ReleaseDC, BITMAPINFO,
    BITMAPINFOHEADER, BLACK_BRUSH, DIB_RGB_COLORS, LOGPIXELSX, RGBQUAD,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetDoubleClickTime, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
    KEYEVENTF_KEYUP, VK_CONTROL, VK_V,
};
use windows_sys::Win32::UI::Shell::{NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, Shell_NotifyIconW, NOTIFYICONDATAW};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::app::{app, Mode};

/// Program name shown in UI headers.
pub const APP_NAME: &str = "EasyVoice2Text";
pub const APP_HEADER: &str = "EasyVoice2Text By Dozdik";

/// Window titles of the viewports (shared with the window lookups).
pub const WIDGET_TITLE: &str = APP_NAME;
pub const MENU_TITLE: &str = "EasyVoice2Text — настройки";
pub const BUBBLE_TITLE: &str = "EasyVoice2Text — текст";
pub const LOG_TITLE: &str = "EasyVoice2Text — отладка";

/// Local wall-clock time as `HH:MM:SS` (console log timestamps).
pub fn now_hms() -> String {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    unsafe {
        let mut t: SYSTEMTIME = std::mem::zeroed();
        GetLocalTime(&mut t);
        format!("{:02}:{:02}:{:02}", t.wHour, t.wMinute, t.wSecond)
    }
}

/// Per-monitor DPI awareness so egui/winit get physical-pixel geometry.
pub fn set_dpi_awareness() {
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

/// Single-instance guard: a named session mutex. Returns true when this is
/// the FIRST instance; a second launch finds it held and exits quietly. The
/// handle is leaked on purpose — it must live for the whole process.
pub fn first_instance() -> bool {
    use windows_sys::Win32::Foundation::ERROR_ALREADY_EXISTS;
    use windows_sys::Win32::System::Threading::CreateMutexW;
    // Restart race: the update bat relaunches after ~2 s (ping), but the
    // old process can still be winding down — a paste worker holding the
    // 2 s exit cap releases the mutex right around the child's
    // CreateMutexW. A quiet exit on the first ERROR_ALREADY_EXISTS would
    // lose the update relaunch entirely, so retry for ~1.5 s before
    // believing we are the second instance. A genuine double launch just
    // pays the same wait once.
    for attempt in 0..6u32 {
        let already = unsafe {
            let name = widestr("Local\\EasyVoice2Text.SingleInstance");
            // Clear the stale error first: GetLastError reflects the LAST
            // failed call, so a leftover error from earlier startup code
            // would misreport ERROR_ALREADY_EXISTS.
            SetLastError(0);
            let h = CreateMutexW(std::ptr::null_mut(), 1, name.as_ptr());
            if h.is_null() {
                return true; // mutex failed: let the app run anyway
            }
            let already = GetLastError() == ERROR_ALREADY_EXISTS;
            // The handle is a raw pointer (no Drop): it simply stays open
            // for the process lifetime, which is exactly what the mutex
            // needs.
            let _ = h;
            already
        };
        if !already {
            return true;
        }
        if attempt == 5 {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
    false
}

/// Modal error dialog for the pre-window phase: with the windows subsystem
/// there is no console, so a broken install (e.g. missing models/) would
/// otherwise die silently with no clue on screen.
pub fn error_box(text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    let t = widestr(APP_NAME);
    let x = widestr(text);
    unsafe { MessageBoxW(std::ptr::null_mut(), x.as_ptr(), t.as_ptr(), MB_OK | MB_ICONERROR) };
}

/// System UI language as a decode code: "ru" for Russian locales, "en" for
/// everything else (the two interface languages the app has).
pub fn system_lang() -> &'static str {
    use windows_sys::Win32::Globalization::GetUserDefaultLocaleName;
    // LOCALE_NAME_MAX_LENGTH (85) from winnls.h.
    let mut buf = [0u16; 85];
    let n = unsafe { GetUserDefaultLocaleName(buf.as_mut_ptr(), 85) };
    if n <= 0 {
        return "en";
    }
    let s = String::from_utf16_lossy(&buf[..n as usize]);
    if s.to_lowercase().starts_with("ru") {
        "ru"
    } else {
        "en"
    }
}

/// Autostart with Windows: a `Run` value pointing at this exe (HKCU, so no
/// admin rights). Idempotent — safe to call on every launch to re-point a
/// moved build at its new path.
pub fn set_autostart(on: bool) {
    use windows_sys::Win32::Foundation::ERROR_FILE_NOT_FOUND;
    use windows_sys::Win32::System::Registry::{
        HKEY_CURRENT_USER, KEY_SET_VALUE, RegCloseKey, RegDeleteValueW, RegOpenKeyExW,
        RegSetValueExW, REG_SZ,
    };
    let path = widestr("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    let name = widestr(APP_NAME);
    unsafe {
        let mut h = std::ptr::null_mut();
        let open_rc = RegOpenKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, KEY_SET_VALUE, &mut h);
        if open_rc != 0 {
            // Same silent-lie class as the write failures below: a
            // restricted HKCU would drop autostart without a trace.
            let u = crate::i18n::ui(&hook_lang());
            crate::app::log_line(&crate::i18n::fill(u.autostart_err, &[&open_rc]));
            return;
        }
        if on {
            // current_exe() failing is not fatal (the app keeps running),
            // but silently skipping the Run entry would leave the checkbox
            // lying — log it so the user sees why autostart did not stick.
            match std::env::current_exe() {
                Ok(exe) => {
                    // Encode through OsStr, not Display: a non-UTF-8 path
                    // would turn into U+FFFD and the Run entry would point at
                    // a path that does not exist.
                    use std::os::windows::ffi::OsStrExt;
                    let mut cmd: Vec<u16> = "\"".encode_utf16().collect();
                    cmd.extend(exe.as_os_str().encode_wide());
                    cmd.extend("\"".encode_utf16().chain(std::iter::once(0)));
                    let rc = RegSetValueExW(
                        h,
                        name.as_ptr(),
                        0,
                        REG_SZ,
                        cmd.as_ptr() as *const u8,
                        (cmd.len() * 2) as u32,
                    );
                    // Same class of silent lie as current_exe failing: a
                    // restricted HKCU would drop the entry without a trace.
                    if rc != 0 {
                        let u = crate::i18n::ui(&hook_lang());
                        crate::app::log_line(&crate::i18n::fill(u.autostart_err, &[&rc]));
                    }
                }
                Err(e) => {
                    let u = crate::i18n::ui(&hook_lang());
                    crate::app::log_line(&crate::i18n::fill(u.autostart_err, &[&e]));
                }
            }
        } else {
            // A missing value on the second-off is the normal case:
            // idempotent off, nothing to report.
            let rc = RegDeleteValueW(h, name.as_ptr());
            if rc != 0 && rc != ERROR_FILE_NOT_FOUND {
                let u = crate::i18n::ui(&hook_lang());
                crate::app::log_line(&crate::i18n::fill(u.autostart_err, &[&rc]));
            }
        }
        RegCloseKey(h);
    }
}

fn widestr(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

// ---------------------------------------------------------------------------
// Paste / focus helpers
// ---------------------------------------------------------------------------

/// Send Ctrl+V to the focused window, so the recognized text lands directly
/// in its input field (OpenCode prompt, browser, editor — anywhere).
/// Returns the number of input events injected (0 = SendInput failed).
pub fn send_ctrl_v() -> u32 {
    unsafe {
        let key = |vk: u16, flags: u32| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        // Ctrl already physically held (text selection, sticky keys): a
        // second Ctrl down followed by its up would cancel the user's own
        // hold — press only V, the modifier is already down.
        let v_down = key(VK_V, 0);
        let v_up = key(VK_V, KEYEVENTF_KEYUP);
        let inputs: Vec<INPUT> = if key_down(VK_CONTROL as i32) {
            vec![v_down, v_up]
        } else {
            vec![
                key(VK_CONTROL, 0),
                v_down,
                v_up,
                key(VK_CONTROL, KEYEVENTF_KEYUP),
            ]
        };
        let n = SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        );
        // Partial injection (rare: the input queue was momentarily full):
        // the missing events are lost, which would leave a stuck Ctrl or
        // a dropped V. One retry of the whole batch; worst case the V
        // lands twice, which beats a stuck modifier.
        if (n as usize) < inputs.len() {
            let second = SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                std::mem::size_of::<INPUT>() as i32,
            );
            // Report the better attempt: a retry that also came back empty
            // would otherwise log paste_fail even though the first attempt
            // already delivered the V press.
            if second > n { second } else { n }
        } else {
            n
        }
    }
}

/// Handle of the window that currently has the keyboard focus (0 = none).
pub fn foreground_hwnd() -> usize {
    unsafe { GetForegroundWindow() as usize }
}

/// True if `hwnd` belongs to this process (widget, menu, log window).
pub fn own_hwnd(hwnd: usize) -> bool {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd as HWND, &mut pid) != 0 && pid == std::process::id() }
}

/// Force `hwnd` to the foreground. Attach the input threads first (standard
/// Win32 trick). Returns true on success.
pub fn set_foreground(hwnd: usize) -> bool {
    use windows_sys::Win32::Foundation::{FALSE, TRUE};
    use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    unsafe {
        if hwnd == 0 {
            return false;
        }
        let fg = GetForegroundWindow();
        if fg as usize == hwnd {
            return true;
        }
        let my_tid = GetCurrentThreadId();
        let fg_tid = GetWindowThreadProcessId(fg, std::ptr::null_mut());
        let attached = fg_tid != 0 && fg_tid != my_tid;
        if attached {
            AttachThreadInput(my_tid, fg_tid, TRUE);
        }
        let ok = SetForegroundWindow(hwnd as HWND);
        if attached {
            AttachThreadInput(my_tid, fg_tid, FALSE);
        }
        ok != FALSE
    }
}

/// Title of the focused window (diagnostics: where Ctrl+V actually lands).
pub fn foreground_title() -> String {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return "<none>".to_string();
        }
        let len = GetWindowTextLengthW(hwnd);
        let mut buf = vec![0u16; (len + 1) as usize];
        let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), (len + 1) as i32);
        if n <= 0 {
            return "<untitled>".to_string();
        }
        String::from_utf16_lossy(&buf[..n as usize])
    }
}

/// Whether Windows is in light mode (per-app theme preference).
pub fn os_light_theme() -> bool {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    let path = widestr("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    let name = widestr("AppsUseLightTheme");
    let mut val: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    let ok = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            path.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            &mut val as *mut u32 as *mut _,
            &mut size,
        )
    };
    ok == 0 && val != 0
}

// ---------------------------------------------------------------------------
// Glass window chrome
// ---------------------------------------------------------------------------

/// Win11 chrome: square window corners + a dark title bar matching the
/// theme. The glass cards round themselves (egui); DWM's own corner rounding
/// showed through the transparent surface as a stray arc around the card.
fn apply_dwm(hwnd: usize, dark: bool) {
    let h = hwnd as HWND;
    let corner: i32 = 1; // DWMWCP_DONOT_ROUND
    let d: i32 = dark as i32;
    unsafe {
        DwmSetWindowAttribute(
            h,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            &corner as *const i32 as *const _,
            std::mem::size_of::<i32>() as u32,
        );
        DwmSetWindowAttribute(
            h,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            &d as *const i32 as *const _,
            std::mem::size_of::<i32>() as u32,
        );
    }
}

/// Original window procs of the subclassed glass windows (HWND -> WNDPROC),
/// so the NCCALCSIZE hook can chain every other message back to winit.
static ORIG_PROCS: Mutex<Option<HashMap<usize, WNDPROC>>> = Mutex::new(None);

/// Window proc that cancels winit's undecorated-shadow client-area tweak.
///
/// winit insets the client rect by 1 px on the top and bottom in
/// WM_NCCALCSIZE to make room for the borderless drop shadow, which leaves a
/// 1 px non-client strip along the top edge — the stray outline that shows up
/// around the glass card. The hook lets winit handle the message, then puts
/// the client rect back the way it arrived, so the egui surface runs flush to
/// the window edge on every side.
unsafe extern "system" fn glass_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        let nccalc = msg == WM_NCCALCSIZE && wparam == 1;
        let before = if nccalc {
            let p = &*(lparam as *const NCCALCSIZE_PARAMS);
            Some(p.rgrc[0])
        } else {
            None
        };
        let orig = ORIG_PROCS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .and_then(|m| m.get(&(hwnd as usize)))
            .copied();
        let result = match orig {
            Some(Some(p)) => CallWindowProcW(Some(p), hwnd, msg, wparam, lparam),
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        };
        if let Some(before) = before {
            let p = &mut *(lparam as *mut NCCALCSIZE_PARAMS);
            p.rgrc[0].top = before.top;
            p.rgrc[0].bottom = before.bottom;
        }
        result
    }
}

/// Subclass a glass window once and re-fire the frame calculation so the
/// hook takes effect on the already-created window. Idempotence is decided
/// by the CURRENT wndproc, not by a stale map entry: Windows recycles HWND
/// values, and a recycled handle carries winit's fresh wndproc — skipping
/// on `contains_key` would silently drop the NCCALCSIZE hook.
fn subclass_glass_window(h: HWND) {
    let my_proc = glass_subclass_proc as *const () as isize;
    if unsafe { GetWindowLongPtrW(h, GWL_WNDPROC) } == my_proc {
        return;
    }
    let key = h as usize;
    let mut guard = ORIG_PROCS.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    // Drop dead entries: Windows recycles HWND values, and a destroyed
    // window's key would otherwise linger in the map for the whole
    // process lifetime (one more stale entry per recreated glass window).
    map.retain(|&k, _| unsafe { IsWindow(k as HWND) } != 0);
    let orig = unsafe { SetWindowLongPtrW(h, GWL_WNDPROC, my_proc) };
    // A zero return means the set FAILED and the wndproc is untouched:
    // storing null as the "original" would make the subclass proc fall
    // through to DefWindowProc on every message, silently dropping winit's
    // handling (and the NCCALCSIZE fix) instead. Drop any stale entry for
    // this key too: a recycled HWND value can carry a previous window's
    // "original" that the failed set would otherwise leave chained.
    if orig != 0 {
        map.insert(key, unsafe { std::mem::transmute::<isize, WNDPROC>(orig) });
    } else {
        map.remove(&key);
    }
    drop(guard);
    frame_changed(key);
}

/// Win11 chrome for a glass viewport window: square corners (the glass card
/// rounds itself), no DWM border, theme-matched dark mode, and layered-window
/// LWA_ALPHA transparency. The alpha dims the whole window; the egui surface
/// paints the glass tint on top.
fn style_glass_window(title: &str, light: bool, alpha: u8) {
    let wtitle = widestr(title);
    unsafe {
        let h = FindWindowW(std::ptr::null(), wtitle.as_ptr());
        if h.is_null() {
            return;
        }
        let dark = !light;
        apply_dwm(h as usize, dark);
        // No DWM border: on a transparent surface the default border reads
        // as a stray grey outline running around the glass card, separate
        // from the card's own rounded stroke.
        let color_none: i32 = -2; // DWMWA_COLOR_NONE (0xFFFFFFFE)
        DwmSetWindowAttribute(
            h,
            DWMWA_BORDER_COLOR as u32,
            &color_none as *const i32 as *const _,
            std::mem::size_of::<i32>() as u32,
        );
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as i32;
        if ex & WS_EX_LAYERED as i32 == 0 {
            SetWindowLongPtrW(h, GWL_EXSTYLE, (ex | WS_EX_LAYERED as i32) as isize);
        }
        SetLayeredWindowAttributes(h, 0, alpha, LWA_ALPHA);
        subclass_glass_window(h);
    }
}

/// Whether a glass viewport window with this title currently exists. Used to
/// anchor a window next to the widget only on the frame it is created.
pub fn glass_window_exists(title: &str) -> bool {
    find_window(title) != 0
}

/// Find a top-level window by title (0 = none).
pub fn find_window(title: &str) -> usize {
    let wtitle = widestr(title);
    unsafe { FindWindowW(std::ptr::null(), wtitle.as_ptr()) as usize }
}

/// Restyle a glass window only when a new window appears or the theme
/// flips: calling the DWM attribute stack every frame made the backdrop
/// flicker (worst on the light theme, where the milky tint exposes the
/// churn). Tracks the HWND so a recreated window gets styled again.
pub fn style_glass_once(
    title: &str,
    light: bool,
    alpha: u8,
    styled: &mut Option<(bool, usize)>,
) {
    let h = find_window(title);
    if h == 0 {
        // Window closed: drop the cache so a recreated window (possibly
        // reusing the same HWND value) is styled from scratch.
        *styled = None;
        return;
    }
    if styled.is_some_and(|(l, wh)| l == light && wh == h) {
        // Cache hit: also require OUR subclass to still be on the window.
        // Windows recycles HWND values, and a recycled handle carries
        // winit's fresh wndproc — the stale (light, h) key would
        // otherwise skip styling for the new window (square corners,
        // no LWA_ALPHA, no NCCALCSIZE hook).
        let my_proc = glass_subclass_proc as *const () as isize;
        if unsafe { GetWindowLongPtrW(h as HWND, GWL_WNDPROC) } == my_proc {
            return;
        }
    }
    style_glass_window(title, light, alpha);
    *styled = Some((light, h));
}

/// Win11 chrome for the root (widget) window. Fully transparent backdrop:
/// the widget draws a themed plate with a halo and no tile, so the window
/// must contribute nothing behind it. Full window alpha — the see-through
/// comes from the egui surface itself, not from a global dim.
/// AUTO backdrop paints a light Mica tile behind the transparent surface,
/// so pin it to NONE; also erase the winit class brush for the same reason.
pub fn style_widget_window(light: bool) {
    style_glass_window(WIDGET_TITLE, light, 255);
    let wtitle = widestr(WIDGET_TITLE);
    unsafe {
        let h = FindWindowW(std::ptr::null(), wtitle.as_ptr());
        if !h.is_null() {
            let none: i32 = 1; // DWMSBT_NONE
            DwmSetWindowAttribute(
                h as HWND,
                DWMWA_SYSTEMBACKDROP_TYPE as u32,
                &none as *const i32 as *const _,
                std::mem::size_of::<i32>() as u32,
            );
            // The GDI redirection surface under the DComp visual would
            // composite as an opaque tile. Black counts as transparent on a
            // blur-behind window (winit enables it for transparent windows),
            // so the desktop shows through wherever the egui surface is
            // empty. A colorkey erase hides the tile too but leaves the
            // window click-transparent, which it must not be.
            SetClassLongPtrW(h, GCLP_HBRBACKGROUND, GetStockObject(BLACK_BRUSH) as isize);
        }
    }
}

/// Force DWM to recompute the frame of a window (e.g. after turning off
/// winit's undecorated shadow, whose 1px strip survives until the frame is
/// recomputed).
pub fn frame_changed(hwnd: usize) {
    unsafe {
        SetWindowPos(
            hwnd as HWND,
            std::ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}

/// Virtual screen bounds (all monitors combined) in physical pixels:
/// `(x, y, w, h)`. Viewport rects are global virtual-screen coordinates,
/// so clamps must use these, not a single monitor's size.
pub fn virtual_screen_px() -> (i32, i32, i32, i32) {
    unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    }
}

/// Pixels-per-point of the PRIMARY monitor. Windows places freshly created
/// (CW_USEDEFAULT) windows there, and winit/egui-winit convert their builder
/// position and inner size with the BIRTH window's scale factor — under
/// mixed DPI that differs from the widget's monitor scale, so creation-frame
/// placements computed in the widget's point space must be converted into
/// the primary's (see `shared::to_birth_pt`). Falls back to 1.0 without a DC.
pub fn primary_ppp() -> f32 {
    unsafe {
        let hdc = GetDC(std::ptr::null_mut());
        if hdc.is_null() {
            return 1.0;
        }
        let dpi = GetDeviceCaps(hdc, LOGPIXELSX as i32);
        ReleaseDC(std::ptr::null_mut(), hdc);
        (dpi.max(1) as f32) / 96.0
    }
}

// ---------------------------------------------------------------------------
// Hotkey-capture key mapping
// ---------------------------------------------------------------------------

pub fn vk_to_code(vk: u32) -> Option<Code> {
    Some(match vk {
        0x20 => Code::Space,
        0x0D => Code::Enter,
        0x09 => Code::Tab,
        0x1B => Code::Escape,
        0x08 => Code::Backspace,
        0x2D => Code::Insert,
        0x2E => Code::Delete,
        0x24 => Code::Home,
        0x23 => Code::End,
        0x21 => Code::PageUp,
        0x22 => Code::PageDown,
        0x25 => Code::ArrowLeft,
        0x26 => Code::ArrowUp,
        0x27 => Code::ArrowRight,
        0x28 => Code::ArrowDown,
        0x2C => Code::PrintScreen,
        0xDE => Code::Quote,
        0xC0 => Code::Backquote,
        0xDB => Code::BracketLeft,
        0xDD => Code::BracketRight,
        0xDC => Code::Backslash,
        0xBA => Code::Semicolon,
        0xBC => Code::Comma,
        0xBD => Code::Minus,
        0xBB => Code::Equal,
        0xBE => Code::Period,
        0xBF => Code::Slash,
        k @ 0x41..=0x5A => match k - 0x41 {
            0 => Code::KeyA,
            1 => Code::KeyB,
            2 => Code::KeyC,
            3 => Code::KeyD,
            4 => Code::KeyE,
            5 => Code::KeyF,
            6 => Code::KeyG,
            7 => Code::KeyH,
            8 => Code::KeyI,
            9 => Code::KeyJ,
            10 => Code::KeyK,
            11 => Code::KeyL,
            12 => Code::KeyM,
            13 => Code::KeyN,
            14 => Code::KeyO,
            15 => Code::KeyP,
            16 => Code::KeyQ,
            17 => Code::KeyR,
            18 => Code::KeyS,
            19 => Code::KeyT,
            20 => Code::KeyU,
            21 => Code::KeyV,
            22 => Code::KeyW,
            23 => Code::KeyX,
            24 => Code::KeyY,
            _ => Code::KeyZ,
        },
        k @ 0x30..=0x39 => match k - 0x30 {
            0 => Code::Digit0,
            1 => Code::Digit1,
            2 => Code::Digit2,
            3 => Code::Digit3,
            4 => Code::Digit4,
            5 => Code::Digit5,
            6 => Code::Digit6,
            7 => Code::Digit7,
            8 => Code::Digit8,
            _ => Code::Digit9,
        },
        k @ 0x60..=0x69 => match k - 0x60 {
            0 => Code::Numpad0,
            1 => Code::Numpad1,
            2 => Code::Numpad2,
            3 => Code::Numpad3,
            4 => Code::Numpad4,
            5 => Code::Numpad5,
            6 => Code::Numpad6,
            7 => Code::Numpad7,
            8 => Code::Numpad8,
            _ => Code::Numpad9,
        },
        k @ 0x70..=0x87 => match k - 0x70 {
            0 => Code::F1,
            1 => Code::F2,
            2 => Code::F3,
            3 => Code::F4,
            4 => Code::F5,
            5 => Code::F6,
            6 => Code::F7,
            7 => Code::F8,
            8 => Code::F9,
            9 => Code::F10,
            10 => Code::F11,
            11 => Code::F12,
            12 => Code::F13,
            13 => Code::F14,
            14 => Code::F15,
            15 => Code::F16,
            16 => Code::F17,
            17 => Code::F18,
            18 => Code::F19,
            19 => Code::F20,
            20 => Code::F21,
            21 => Code::F22,
            22 => Code::F23,
            _ => Code::F24,
        },
        // Numpad operators (VK_MULTIPLY..VK_DIVIDE).
        0x6A => Code::NumpadMultiply,
        0x6B => Code::NumpadAdd,
        0x6C => Code::NumpadComma,
        0x6D => Code::NumpadSubtract,
        0x6E => Code::NumpadDecimal,
        0x6F => Code::NumpadDivide,
        // VK_OEM_103: the "<>" key on ISO layouts (re-registers as
        // VK_OEM_102 — the closest code global-hotkey maps back).
        0xE2 => Code::IntlBackslash,
        _ => return None,
    })
}

/// Is the given virtual key physically down right now?
fn key_down(vk: i32) -> bool {
    unsafe { GetAsyncKeyState(vk) < 0 }
}

/// Modifier keys currently held down, for the capture hook.
pub fn held_modifiers() -> Modifiers {
    let mut m = Modifiers::empty();
    if key_down(0x11) {
        m |= Modifiers::CONTROL;
    }
    if key_down(0x10) {
        m |= Modifiers::SHIFT;
    }
    if key_down(0x12) {
        m |= Modifiers::ALT;
    }
    if key_down(0x5B) || key_down(0x5C) {
        m |= Modifiers::META;
    }
    m
}

// ---------------------------------------------------------------------------
// Low-level keyboard hook: hotkey capture
// ---------------------------------------------------------------------------

thread_local! {
    /// Sender used by the hook-thread callback to forward captured keys
    /// (vk code + the modifiers held AT THE MOMENT of the event, read on
    /// the hook thread so a fast tap is never recorded without them).
    static HOOK_TX: RefCell<Option<mpsc::Sender<(u32, Modifiers)>>> = const { RefCell::new(None) };
    /// egui context clone for the hook thread: tray clicks must wake the UI
    /// even while the root window is hidden (no frames would run otherwise).
    static HOOK_CTX: RefCell<Option<Context>> = const { RefCell::new(None) };
}

/// Tick of the last LL-hook delivery. The capture fallback polls
/// GetAsyncKeyState only while the hook chain has gone quiet, so a
/// captured key is never delivered to the UI twice.
static HOOK_TICK: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

unsafe extern "system" fn kbd_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if code >= 0 {
            let k = &*(lp as *const KBDLLHOOKSTRUCT);
            // Only REAL key events mark the chain alive: the paste
            // worker's injected Ctrl+V must not reset the quiet timer,
            // or the capture fallback would stay muted behind the echo.
            if (k.flags & LLKHF_INJECTED) == 0 {
                HOOK_TICK.store(GetTickCount64(), std::sync::atomic::Ordering::Relaxed);
            }
            if app().mode() == Mode::Capture {
                // An injected event (the paste worker's own Ctrl+V) must
                // REACH the target window: swallowing it would leave the
                // dictated text sitting in the clipboard while the capture
                // combo assembles around it. It also skips the capture
                // feed — the paste keystrokes are not hotkey input.
                if (k.flags & LLKHF_INJECTED) != 0 {
                    return CallNextHookEx(std::ptr::null_mut(), code, wp, lp);
                }
                // Modifiers are read HERE, on the hook thread, at the moment
                // of the event: reading them later on the UI thread would
                // miss a modifier released within the same frame.
                let mods = held_modifiers();
                HOOK_TX.with(|t| {
                    if let Some(tx) = t.borrow().as_ref() {
                        let _ = tx.send((k.vkCode, mods));
                    }
                });
                // The hook SWALLOWS the key (winit never sees it), so a
                // quiet UI would only drain the combo at its 1 s poll:
                // wake it now and the capture ends on the key itself.
                wake_ui();
                return 1; // swallow everything while capturing
            }
        }
        CallNextHookEx(std::ptr::null_mut(), code, wp, lp)
    }
}

/// Dedicated thread owning the LL keyboard hook with its own message pump.
/// A hook installed on the UI thread gets dropped by Windows whenever that
/// thread stalls past the hook timeout (e.g. while eframe creates the
/// settings-menu window), and never comes back; this pump never stalls.
pub struct AppPtr(pub *mut crate::app::App);
unsafe impl Send for AppPtr {}
impl AppPtr {
    pub fn get(self) -> *mut crate::app::App {
        self.0
    }
}

pub fn start_hook_thread(app_ptr: AppPtr, tx: mpsc::Sender<(u32, Modifiers)>, ctx: Context) {
    std::thread::spawn(move || {
        crate::app::APP.with(|c| c.set(app_ptr.get()));
        HOOK_TX.with(|t| t.replace(Some(tx)));
        HOOK_CTX.with(|c| c.replace(Some(ctx.clone())));
        unsafe {
            if SetWindowsHookExW(WH_KEYBOARD_LL, Some(kbd_hook), std::ptr::null_mut(), 0).is_null()
            {
                let u = crate::i18n::ui(&hook_lang());
                crate::app::log_line(&crate::i18n::fill(
                    u.hook_err,
                    &[&GetLastError()],
                ));
            }
        };
        // Register BEFORE create_tray: an explorer restart landing in
        // between would broadcast TaskbarCreated while the id is still 0,
        // tray_proc would ignore it, and the icon (window alive, ICON_OK
        // latched) would never come back — no retry branch covers it.
        let tb = widestr("TaskbarCreated");
        TASKBAR_CREATED.store(
            unsafe { RegisterWindowMessageW(tb.as_ptr()) },
            std::sync::atomic::Ordering::Relaxed,
        );
        unsafe { create_tray() };
        let mut msg: MSG = unsafe { std::mem::zeroed() };
        // Capture fallback state: per-vk down flags + previous capture mode.
        let mut last = [false; 255];
        let mut prev_cap = false;
        let mut tick = 0u32;
        loop {
            while unsafe { PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE) } > 0 {
                if msg.message == WM_QUIT {
                    // Nothing posts WM_QUIT today (the thread is detached
                    // and dies with the process); the break only matters
                    // once a graceful shutdown wants to join this thread.
                    return;
                }
                unsafe {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            // Confirm a pending tray toggle: the double-click window passed
            // without a DBLCLK, so the click was a single click after all.
            // CAS, not load+store: a second UP landing between the read
            // and the clear would have its fresh timestamp wiped by a
            // blind store(0), losing one of two slow "double" clicks.
            // A failed CAS means UP2 overwrote the slot — the new pend
            // confirms on a later iteration by its own schedule.
            let pend = TRAY_PEND_AT.load(std::sync::atomic::Ordering::Relaxed);
            if pend != 0
                && unsafe { GetTickCount64() } - pend
                    >= unsafe { GetDoubleClickTime() } as u64
                && TRAY_PEND_AT
                    .compare_exchange(
                        pend,
                        0,
                        std::sync::atomic::Ordering::Relaxed,
                        std::sync::atomic::Ordering::Relaxed,
                    )
                    .is_ok()
            {
                TRAY_TOGGLE.store(true, std::sync::atomic::Ordering::Relaxed);
                wake_ui();
            }
            // Track the user's last external window as the paste target:
            // clicking the mic widget steals the foreground, and idle
            // widgets render no frames, so this thread owns the tracking.
            tick += 1;
            if tick % 10 == 0 {
                let fg = unsafe { GetForegroundWindow() } as usize;
                if fg != 0 && own_hwnd(fg) {
                    // keep the previous target
                } else if fg != 0 {
                    crate::app::APP.with(|c| unsafe {
                        (*c.get())
                            .target_hwnd
                            .store(fg, std::sync::atomic::Ordering::Relaxed)
                    });
                }
            }
            // Tray icon retry: NIM_ADD went out without an icon (the first
            // mic_icon() failed on a transient DIB/DC error) — retry with
            // exponential backoff and hot-swap the icon in once one is
            // created. The MODIFY result is checked too: a rejected swap
            // keeps the retry alive (and drops the orphan icon) instead of
            // latching TRAY_ICON_OK on a failure.
            let tries = TRAY_ICON_TRIES.load(std::sync::atomic::Ordering::Relaxed);
            let tray_h = *TRAY_HWND.lock().unwrap_or_else(|e| e.into_inner());
            if tray_h == 0
                && tick.is_multiple_of(640)
                && !TRAY_EXITING.load(std::sync::atomic::Ordering::Relaxed)
            {
                // create_tray() runs once: a failure there (desktop-heap
                // exhaustion at a heavy login) would cost the tray for the
                // whole session — the icon retry below is gated on the
                // window existing. Re-run it on a slow schedule while the
                // window is missing.
                unsafe { create_tray() };
            } else if !TRAY_ICON_OK.load(std::sync::atomic::Ordering::Relaxed)
                && (tries < 6 || tick.is_multiple_of(640))
                && tick.is_multiple_of(40u32 << tries.min(4))
                && tray_h != 0
            {
                // Burn the budget on EVERY attempt, not only when the mic
                // icon exists: a permanently failing icon creation (desktop
                // heap exhaustion) would otherwise keep tries at 0 and spin
                // NIM_ADD every 40 ticks forever. Past the six fast tries
                // the schedule falls back to a slow 640-tick retry that
                // still hot-swaps the icon once creation recovers.
                TRAY_ICON_TRIES.store((tries + 1).min(6), std::sync::atomic::Ordering::Relaxed);
                unsafe { tray_notify_add(tray_h as HWND) };
            }
            // Capture fallback: LL-hook notifications can stop being
            // delivered (Windows drops the chain); poll key transitions
            // so hotkey capture never depends on the hook staying alive.
            let cap = crate::app::APP.with(|c| unsafe { (*c.get()).mode() }) == Mode::Capture;
            if cap && !prev_cap {
                // Seed from the CURRENT key states: keys already held when
                // capture starts (the hotkey combo's own modifiers, most
                // often) must not read as fresh transitions — the poll
                // would otherwise send them into the captured combo.
                for vk in 0..=254i32 {
                    last[vk as usize] = key_down(vk);
                }
            }
            prev_cap = cap;
            // Only when the hook has gone quiet: with a live chain both
            // sources would deliver the same keypress (the hook fires on
            // the transition, the poll would fire on it too).
            let hook_silent = unsafe {
                GetTickCount64()
                    .saturating_sub(HOOK_TICK.load(std::sync::atomic::Ordering::Relaxed))
                    > 400
            };
            if cap {
                for vk in 0..=254i32 {
                    let down = key_down(vk);
                    let was = last[vk as usize];
                    if down && !was && !hook_silent {
                        // Fresh transition inside the 400 ms grace: do NOT
                        // track it. The chain may have died between its last
                        // notification and this press — tracking would lose
                        // the key until release+re-press. Leaving it untracked
                        // delivers it on the first quiet iteration; when the
                        // hook DID deliver it, the re-send lands after the
                        // capture already ended (the consumer skips keys
                        // outside Capture mode), so the duplicate is inert.
                        continue;
                    }
                    last[vk as usize] = down;
                    // Send only while the hook has gone quiet: with a live
                    // chain the hook itself delivers the keypress, and the
                    // poll must not duplicate it.
                    if down && !was && hook_silent {
                        // Same as the LL hook: snapshot the modifiers on
                        // this thread while the key (and its modifiers) are
                        // still physically held.
                        let mods = held_modifiers();
                        HOOK_TX.with(|t| {
                            if let Some(tx) = t.borrow().as_ref() {
                                let _ = tx.send((vk as u32, mods));
                            }
                        });
                        // Wake the UI thread so the captured key is drained
                        // while still held.
                        ctx.request_repaint();
                    }
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    });
}

// ---------------------------------------------------------------------------
// Tray icon: the restore path for the hidden mic.
// ---------------------------------------------------------------------------

/// Tray callback message (WM_APP + 1).
const WM_TRAY: u32 = 0x8001;
/// Set by the tray window proc, consumed by the UI thread each frame.
pub static TRAY_TOGGLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// A double-click or right-click also reopens the settings menu.
pub static TRAY_MENU: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Tick of the pending single-click toggle (ms, GetTickCount64; 0 = none):
/// a click only counts once the double-click window expires without a
/// DBLCLK (shell sends UP, then DBLCLK, then a second UP). One atomic
/// instead of a PEND/PEND_AT pair: the pair was never read atomically,
/// so a third UP inside the window could re-arm the timer against a
/// stale flag read.
static TRAY_PEND_AT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// Set by DBLCLK, consumed by the SECOND UP of the double-click: that UP
/// must not arm a stray toggle, and the old time-based guard (TRAY_LAST_DBL)
/// could not tell it apart from a fresh single click — it dropped the click
/// landing right after a double-click.
static TRAY_DBL_CONSUME: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Wake the UI thread: a hidden root window renders no frames on its own,
/// so a pending tray action would sit unconsumed forever.
fn wake_ui() {
    HOOK_CTX.with(|c| {
        if let Some(ctx) = c.borrow().as_ref() {
            ctx.request_repaint();
        }
    });
}

unsafe extern "system" fn tray_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // Explorer (re)started: re-add the tray icon with a fresh tries
    // budget (the old one was rejected along with everything else).
    let tb = TASKBAR_CREATED.load(std::sync::atomic::Ordering::Relaxed);
    if tb != 0 && msg == tb {
        if !TRAY_EXITING.load(std::sync::atomic::Ordering::Relaxed) {
            let h = *TRAY_HWND.lock().unwrap_or_else(|e| e.into_inner());
            if h != 0 {
                TRAY_ICON_TRIES.store(0, std::sync::atomic::Ordering::Relaxed);
                unsafe { tray_notify_add(h as HWND) };
            }
        }
        return 0;
    }
    if msg == WM_TRAY {
        let now = unsafe { GetTickCount64() };
        // LOWORD only: the tray callback's lParam can carry key-modifier
        // flags in the higher word (a click while Ctrl/Shift is held), and
        // the raw value would miss every WM_LBUTTON* arm.
        match (lp & 0xFFFF) as u32 {
            WM_LBUTTONDOWN => {
                // A fresh press invalidates a stuck TRAY_DBL_CONSUME: if
                // the UP#2 of a double-click never arrived (menu grabbed
                // it, slow click), the flag would otherwise swallow the
                // first single click after the double-click forever —
                // only an UP ever cleared it.
                TRAY_DBL_CONSUME.store(false, std::sync::atomic::Ordering::Relaxed);
            }
            WM_LBUTTONUP => {
                // Consume the second UP of a double-click: the DBLCLK
                // already fired the menu gesture. Any other UP arms a
                // pending toggle; the pump loop confirms it after the
                // double-click window, cancelling it when a DBLCLK
                // arrives. The old TRAY_LAST_DBL guard could not tell
                // UP#2 from a fresh single click right after a double
                // and dropped that click.
                if !TRAY_DBL_CONSUME.swap(false, std::sync::atomic::Ordering::Relaxed) {
                    TRAY_PEND_AT.store(now, std::sync::atomic::Ordering::Relaxed);
                }
            }
            WM_LBUTTONDBLCLK => {
                // Same action as the single click: the pair toggles the
                // widget once, exactly like a lone click. The pending
                // single-click toggle is cancelled (the pump would
                // otherwise confirm it after the double-click window and
                // the pair would toggle twice), and the second UP is
                // consumed so it does not arm another toggle.
                TRAY_DBL_CONSUME.store(true, std::sync::atomic::Ordering::Relaxed);
                TRAY_PEND_AT.store(0, std::sync::atomic::Ordering::Relaxed);
                TRAY_TOGGLE.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            // The right click opens the menu; cancel a pending single-click
            // toggle, or one gesture would fire both actions. The DOWN arm
            // matters too: a right press held longer than the double-click
            // window would let the pump confirm the pending toggle BEFORE
            // the UP (and the menu) fired, giving one gesture both actions.
            WM_RBUTTONDOWN | WM_RBUTTONUP => {
                TRAY_PEND_AT.store(0, std::sync::atomic::Ordering::Relaxed);
                // The button code lives in the LOWORD of lParam: `msg` is
                // the callback message (WM_TRAY) on every arm of this
                // match, so comparing it here would never fire and the
                // right click would silently open nothing.
                if (lp & 0xFFFF) as u32 == WM_RBUTTONUP {
                    TRAY_MENU.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            }
            _ => {}
        }
        wake_ui();
        return 0;
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

/// Shared mic icon handle (tray + taskbar): created once and reused by the
/// tray retry, the taskbar icon and the widget window — never destroyed
/// while any of them still references it; the OS reclaims it at exit.
static MIC_ICON: Mutex<Option<usize>> = Mutex::new(None);
/// Cap for the icon-creation error log: BOTH the tray retry loop (on an
/// exponential 0.2–3.2 s backoff) and the widget's taskbar-icon path call
/// make_mic_icon while the icon is missing, and a permanently failing
/// creation would otherwise fill the whole console history with one
/// repeated line. The cap is SHARED between the two sources, so three
/// useful lines survive for either of them.
static ICON_ERR_LOGS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// The cached mic icon, created on first use (hook or UI thread). A failed
/// creation is NOT cached: the next call retries instead of pinning the
/// empty icon for the whole run.
pub fn mic_icon() -> usize {
    let mut g = MIC_ICON.lock().unwrap_or_else(|e| e.into_inner());
    if g.is_none() {
        let h = unsafe { make_mic_icon() };
        if h != 0 {
            *g = Some(h);
        }
        return h;
    }
    g.unwrap()
}

/// 32x32 app icon: light mic with a red recording glow on a dark gradient
/// rounded square (the widget's palette). Rendered at runtime, 4x
/// supersampled for smooth edges.
pub unsafe fn make_mic_icon() -> usize {
    const N: i32 = 32;
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: N,
            biHeight: N, // bottom-up (CreateIconIndirect rejects top-down)
            biPlanes: 1,
            biBitCount: 32,
            biCompression: 0,
            biSizeImage: 0,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        },
        bmiColors: [RGBQUAD {
            rgbBlue: 0,
            rgbGreen: 0,
            rgbRed: 0,
            rgbReserved: 0,
        }; 1],
    };
    let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
    let hdc = unsafe { GetDC(HWND::default()) };
    unsafe { SetLastError(0) };
    let hbmp =
        unsafe { CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0) };
    // Capture BEFORE ReleaseDC: its success can overwrite the last error.
    let dib_err = unsafe { GetLastError() };
    unsafe { ReleaseDC(HWND::default(), hdc) };
    if bits.is_null() {
        // DIB allocation failed: nothing to paint into, hand back no
        // icon. Same budget + log as the CreateIconIndirect failure
        // below — a permanently failing desktop (exhausted heap) must
        // not be silent: the tray retry loop and the taskbar path both
        // spin around the missing icon.
        unsafe { DeleteObject(hbmp as _) };
        if ICON_ERR_LOGS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 3 {
            let u = crate::i18n::ui(&hook_lang());
            crate::app::log_line(&crate::i18n::fill(u.icon_err, &[&dib_err]));
        }
        return 0;
    }
    let px = bits as *mut u32;
    // Signed distance to a rounded box (negative inside).
    let rbox = |fx: f32, fy: f32, cx: f32, cy: f32, hx: f32, hy: f32, r: f32| -> f32 {
        let qx = (fx - cx).abs() - (hx - r);
        let qy = (fy - cy).abs() - (hy - r);
        let ox = qx.max(0.0);
        let oy = qy.max(0.0);
        (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
    };
    let cov = |d: f32| (0.5 - d).clamp(0.0, 1.0); // anti-aliased coverage
    let ss = 4u32; // supersampling factor
    for y in 0..N {
        for x in 0..N {
            let mut acc = [0.0f32; 4]; // r, g, b, a accumulated over samples
            for sy in 0..ss {
                for sx in 0..ss {
                    let fx = x as f32 + (sx as f32 + 0.5) / ss as f32;
                    let fy = y as f32 + (sy as f32 + 0.5) / ss as f32;
                    // Background: dark vertical-gradient rounded square.
                    let d = rbox(fx, fy, 16.0, 16.0, 16.0, 16.0, 8.0);
                    let a_bg = cov(d);
                    if a_bg <= 0.0 {
                        continue;
                    }
                    let t = (fy / 32.0).clamp(0.0, 1.0);
                    let (mut r, mut g, mut b) = (
                        64.0 + (38.0 - 64.0) * t,
                        64.0 + (38.0 - 64.0) * t,
                        78.0 + (48.0 - 78.0) * t,
                    );
                    // Soft red glow radiating from the capsule.
                    let dc = rbox(fx, fy, 16.0, 11.0, 4.4, 6.6, 3.6);
                    let glow = (1.0 - dc / 7.0).clamp(0.0, 1.0) * 0.55;
                    r += (240.0 - r) * glow;
                    g += (80.0 - g) * glow;
                    b += (66.0 - b) * glow;
                    // Glyph: capsule, cradle arc, stem, base — light gray.
                    let capsule = rbox(fx, fy, 16.0, 11.0, 4.4, 6.6, 3.6);
                    let stem = rbox(fx, fy, 16.0, 19.0, 1.6, 2.8, 1.0);
                    let base = rbox(fx, fy, 16.0, 22.8, 6.0, 1.4, 1.0);
                    let ring = ((fx - 16.0).powi(2) + (fy - 11.0).powi(2)).sqrt() - 7.8;
                    let cradle = (ring.abs() - 1.5).max(12.0 - fy); // lower arc only
                    let glyph = capsule.min(stem).min(base).min(cradle);
                    let a_g = cov(glyph);
                    r += (250.0 - r) * a_g;
                    g += (246.0 - g) * a_g;
                    b += (246.0 - b) * a_g;
                    // Light rim so the dark square stays visible on dark bars.
                    if d > -1.4 && d < -0.2 {
                        r += 60.0;
                        g += 60.0;
                        b += 66.0;
                    }
                    acc[0] += r * a_bg;
                    acc[1] += g * a_bg;
                    acc[2] += b * a_bg;
                    acc[3] += a_bg;
                }
            }
            let n = (ss * ss) as f32;
            let a = (acc[3] / n * 255.0).round() as u8;
            let (r, g, b) = if acc[3] > 0.0 {
                (
                    (acc[0] / acc[3]).round() as u8,
                    (acc[1] / acc[3]).round() as u8,
                    (acc[2] / acc[3]).round() as u8,
                )
            } else {
                (0, 0, 0)
            };
            // 32-bit DIB memory order is BGRA; bottom-up layout.
            let c = ((a as u32) << 24) | ((r as u32) << 16) | ((g as u32) << 8) | b as u32;
            unsafe { *px.add(((N - 1 - y) * N + x) as usize) = c };
        }
    }
    let hdc2 = unsafe { GetDC(HWND::default()) };
    let (ii, mask) = {
        let mut mbits: *mut std::ffi::c_void = std::ptr::null_mut();
        let mask = {
            // Explicit 1bpp AND-mask (all zero = opaque); alpha still rounds
            // the corners.
            let mb = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: N,
                    biHeight: N,
                    biPlanes: 1,
                    biBitCount: 1,
                    biCompression: 0,
                    biSizeImage: 0,
                    biXPelsPerMeter: 0,
                    biYPelsPerMeter: 0,
                    biClrUsed: 0,
                    biClrImportant: 0,
                },
                bmiColors: [RGBQUAD {
                    rgbBlue: 0,
                    rgbGreen: 0,
                    rgbRed: 0,
                    rgbReserved: 0,
                }; 1],
            };
            let h = unsafe {
                CreateDIBSection(hdc2, &mb, DIB_RGB_COLORS, &mut mbits, std::ptr::null_mut(), 0)
            };
            if !mbits.is_null() {
                unsafe { std::slice::from_raw_parts_mut(mbits as *mut u8, 128).fill(0) };
            }
            h
        };
        (
            ICONINFO {
                fIcon: 1,
                xHotspot: 0,
                yHotspot: 0,
                hbmMask: mask,
                hbmColor: hbmp,
            },
            mask,
        )
    };
    unsafe { SetLastError(0) };
    let icon = unsafe { CreateIconIndirect(&ii) };
    if icon.is_null()
        && ICON_ERR_LOGS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 3
    {
        // Capture BEFORE hook_lang(): its Mutex lock can overwrite the
        // last-error with a wait code, so the log would name the mutex
        // contention instead of the CreateIconIndirect failure.
        let err = unsafe { GetLastError() };
        let u = crate::i18n::ui(&hook_lang());
        crate::app::log_line(&crate::i18n::fill(u.icon_err, &[&err]));
    }
    // CreateIconIndirect copies both bitmaps: release the DIB sections and
    // the screen DC so neither leaks across the two call sites.
    unsafe {
        DeleteObject(hbmp as _);
        DeleteObject(mask as _);
        ReleaseDC(HWND::default(), hdc2);
    }
    icon as usize
}

/// The UI language for hook-thread output: LANG_MIRROR, which select_lang
/// keeps in sync, instead of a raw `settings.lang` read — the hook thread
/// must not tear the String (ptr+len) against the UI thread's write.
fn hook_lang() -> String {
    crate::app::LANG_MIRROR
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

/// Cap for the tray-creation error log: the pump retries create_tray
/// every ~3.2 s while the tray window is missing, and a permanent
/// CreateWindowExW failure would otherwise flood the console history.
static TRAY_ERR_LOGS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Log a tray-window creation failure with the last error code.
fn tray_err() {
    if TRAY_ERR_LOGS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= 3 {
        return;
    }
    // Capture before hook_lang(): see the icon_err comment above.
    let err = unsafe { GetLastError() };
    let u = crate::i18n::ui(&hook_lang());
    crate::app::log_line(&crate::i18n::fill(u.tray_err, &[&err]));
}

/// Message-only window owning the tray icon. It lives on the hook thread,
/// which is the thread that pumps its messages.
unsafe fn create_tray() {
    let cls = widestr("v2t_tray");
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: 0,
        lpfnWndProc: Some(tray_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: unsafe { GetModuleHandleW(std::ptr::null()) },
        hIcon: std::ptr::null_mut(),
        hCursor: std::ptr::null_mut(),
        hbrBackground: std::ptr::null_mut(),
        lpszMenuName: std::ptr::null(),
        lpszClassName: cls.as_ptr(),
        hIconSm: std::ptr::null_mut(),
    };
    if unsafe { RegisterClassExW(&wc) } == 0 {
        // A retry after a failed CreateWindowExW below hits the already-
        // registered class: that is success, not failure — without this
        // every retry would die here and the tray would stay lost for
        // the whole session (plus an error line every 3.2 s).
        if unsafe { GetLastError() } != ERROR_CLASS_ALREADY_EXISTS {
            tray_err();
            return;
        }
    }
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            cls.as_ptr(),
            std::ptr::null(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            std::ptr::null_mut(),
            wc.hInstance,
            std::ptr::null(),
        )
    };
    if hwnd.is_null() {
        tray_err();
        return;
    }
    let u = crate::i18n::ui(&hook_lang());
    *TRAY_HWND.lock().unwrap_or_else(|e| e.into_inner()) = hwnd as usize;
    let added = unsafe { tray_notify_add(hwnd) };
    crate::app::log_line(&crate::i18n::fill(u.tray_added, &[&added]));
}

/// Full NIM_ADD (icon + tip + callback) for the tray window: latches
/// TRAY_ICON_OK on success, and the caller keeps retrying while it is
/// false. Shared by create_tray, the pump-loop icon retry and the
/// TaskbarCreated handler — an explorer restart drops every tray icon
/// silently, and this is the one signal that they must come back.
unsafe fn tray_notify_add(h: HWND) -> bool {
    let u = crate::i18n::ui(&hook_lang());
    let mut tip = [0u16; 128];
    let t: Vec<u16> = u.tray_tip.encode_utf16().chain(Some(0)).collect();
    for (i, c) in t.iter().take(127).enumerate() {
        tip[i] = *c;
    }
    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = h;
    nid.uID = 1;
    // Full flags, not a bare NIM_MODIFY: the first NIM_ADD
    // may have been REJECTED outright (explorer not ready),
    // in which case there is no icon to modify — ADD with
    // the same (hwnd, uID) lands it (or refreshes it).
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    nid.uCallbackMessage = WM_TRAY;
    let icon = mic_icon();
    nid.hIcon = icon as _;
    nid.szTip = tip;
    let added = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) } != 0;
    // The icon is the SHARED cached handle (MIC_ICON), still referenced
    // by the taskbar icon and by the next retry — never destroy it here
    // (the process exit reclaims it).
    TRAY_ICON_OK.store(icon != 0 && added, std::sync::atomic::Ordering::Relaxed);
    // Exit-race cleanup: remove_tray() may have run NIM_DELETE while this
    // add was already in flight (the pump passed its gates before the flag
    // was set, or create_tray saved the hwnd after remove_tray read it as
    // zero). Re-adding after the delete would leave a ghost icon until
    // hover — undo it here so every re-add site is covered by one check.
    if added && TRAY_EXITING.load(std::sync::atomic::Ordering::Relaxed) {
        nid.uFlags = NIF_MESSAGE;
        unsafe { Shell_NotifyIconW(NIM_DELETE, &nid) };
        // The undo means the icon is NOT in the tray — report that, or
        // create_tray logs "tray_added: true" for a deleted ghost.
        return false;
    }
    added
}

/// Re-apply the tray tooltip after an interface-language switch: the tip
/// lives in the tray icon data (outside egui), so nothing repaints it.
pub fn refresh_tray_tip() {
    let h = *TRAY_HWND.lock().unwrap_or_else(|e| e.into_inner());
    if h == 0 {
        return;
    }
    let mut tip = [0u16; 128];
    let t: Vec<u16> = crate::i18n::ui(&hook_lang())
        .tray_tip
        .encode_utf16()
        .chain(Some(0))
        .collect();
    for (i, c) in t.iter().take(127).enumerate() {
        tip[i] = *c;
    }
    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = h as HWND;
    nid.uID = 1;
    nid.uFlags = NIF_TIP;
    nid.szTip = tip;
    unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) };
}

/// Tray message window (set by create_tray on the hook thread).
static TRAY_HWND: Mutex<usize> = Mutex::new(0);
/// `TaskbarCreated` message id (0 until registered in start_hook_thread):
/// explorer's restart signal — the notification area drops every icon when
/// explorer restarts, and only this message says they must come back.
static TASKBAR_CREATED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// True once the tray icon exists: create_tray records whether the first
/// `mic_icon()` succeeded AND the NIM_ADD was accepted, and the pump loop
/// retries a full NIM_ADD while it is false — a failed or rejected tray
/// entry would otherwise stay blank all session.
static TRAY_ICON_OK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Set by remove_tray() on the exit path: every re-add site (the pump's
/// create_tray/icon retry and the TaskbarCreated handler) checks it, or a
/// retry landing in the wind-down window would resurrect the icon after
/// the delete — a ghost until hover. Note this must NOT be folded into
/// TRAY_ICON_OK: a working tray has OK=true and an explorer restart during
/// the session still has to re-add the icon.
static TRAY_EXITING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Attempts left in the tray-icon retry above: each failure doubles the
/// backoff (40 → 80 → 160 → 320 → 640 → 640 pump ticks, clamped at the
/// 640-tick ceiling ≈ 0.2–3.2 s apart), so a permanent failure (headless
/// session, exhausted desktop heap) drops to a slow 640-tick heartbeat
/// instead of fast-retrying — and the shared icon-error log cap mutes
/// the spam either way.
static TRAY_ICON_TRIES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Remove the tray icon on app exit so no ghost icon lingers in the
/// notification area until hover.
pub fn remove_tray() {
    // Burn the retry budget FIRST, before reading TRAY_HWND and sending
    // NIM_DELETE: the pump thread can pass its retry gates just before
    // this store and re-add the icon after the delete — with the flags
    // already burned, tray_notify_add's own EXITING check (the last line
    // of defence) is guaranteed to see true and undo the add. Storing
    // after the delete would leave a window where the pump's false-load
    // slips past both the gates and the self-delete.
    TRAY_EXITING.store(true, std::sync::atomic::Ordering::Relaxed);
    TRAY_ICON_OK.store(true, std::sync::atomic::Ordering::Relaxed);
    TRAY_ICON_TRIES.store(6, std::sync::atomic::Ordering::Relaxed);
    let h = *TRAY_HWND.lock().unwrap_or_else(|e| e.into_inner());
    if h != 0 {
        let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = h as HWND;
        nid.uID = 1;
        nid.uFlags = NIF_MESSAGE;
        unsafe { Shell_NotifyIconW(NIM_DELETE, &nid) };
    }
    // The shared HICON (MIC_ICON) is NOT destroyed here: the widget window
    // still references it through WM_SETICON until it closes a few frames
    // later, and destroying it now would garble the taskbar icon in the
    // meantime. The process is exiting anyway — the OS reclaims the handle.
}