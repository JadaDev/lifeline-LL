//! A small, organized native window for the Windows receiver: set it up, change its password,
//! and remove it with buttons. Every button runs the same code the command line does, so
//! uninstalling here leaves Remote Desktop, accounts, the firewall and your files untouched.
//! The window fades in and out so it feels quick, and needs no runtime beyond Windows itself.

use super::{wide, SERVICE};
use lifeline_proto::DEFAULT_PORT;
use std::cell::Cell;
use std::ffi::c_void;
use std::io;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{CreateFontW, CreateSolidBrush, DeleteObject, GetStockObject, SetBkColor, SetTextColor, COLOR_WINDOW, DEFAULT_GUI_FONT, WHITE_BRUSH};
use windows_sys::Win32::System::Console::GetConsoleWindow;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Services::SERVICE_AUTO_START;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const WS_CHILD: u32 = 0x4000_0000;
const SW_SHOW: i32 = 5;
const WM_CTLCOLORSTATIC: u32 = 0x0138;
const WM_CTLCOLORBTN: u32 = 0x0135;
const BS_MULTILINE: u32 = 0x2000;

const ACCENT: u32 = 0x00C7_631D; // #1D63C7, the controller's accent, as COLORREF (0x00BBGGRR)
const WHITE: u32 = 0x00FF_FFFF;

const FADE_IN: usize = 1;
const FADE_OUT: usize = 2;
const STEP: i32 = 32;

const ID_GENERATE: usize = 10;
const ID_INSTALL: usize = 11;
const ID_CHANGE: usize = 12;
const ID_UNINSTALL: usize = 13;
const ID_REFRESH: usize = 14;
const ID_CLOSE: usize = 15;

type Ptr = *mut c_void;

thread_local! {
    static STATUS: Cell<HWND> = const { Cell::new(null_mut()) };
    static PASS: Cell<HWND> = const { Cell::new(null_mut()) };
    static PORT: Cell<HWND> = const { Cell::new(null_mut()) };
    static KEEP: Cell<HWND> = const { Cell::new(null_mut()) };
    static HEADER: Cell<[HWND; 3]> = const { Cell::new([null_mut(); 3]) };
    static ACCENT_BRUSH: Cell<Ptr> = const { Cell::new(null_mut()) };
    static TITLE_FONT: Cell<Ptr> = const { Cell::new(null_mut()) };
    static ALPHA: Cell<i32> = const { Cell::new(0) };
    static CLOSING: Cell<bool> = const { Cell::new(false) };
}

/// Hide the console that double-clicking a console program briefly shows.
pub fn hide_console() {
    unsafe {
        let c = GetConsoleWindow();
        if !c.is_null() {
            ShowWindow(c, SW_HIDE);
        }
    }
}

pub fn message_box(title: &str, text: &str, error: bool) {
    unsafe {
        MessageBoxW(null_mut(), wide(text).as_ptr(), wide(title).as_ptr(), if error { MB_ICONERROR } else { MB_ICONINFORMATION });
    }
}

fn status_text() -> String {
    let admin = if super::privileged() { "" } else { "\r\nNot administrator — Install, Change password and Uninstall need administrator rights." };
    match super::services::query(SERVICE) {
        Err(_) => format!("Not installed on this machine.\r\nChoose a password and port, then Install.{admin}"),
        Ok((running, start)) => {
            let port = crate::config::Config::load(&crate::config::default_path()).map(|c| c.port).unwrap_or(0);
            format!(
                "Installed and {}.\r\nStarts with the machine: {}\r\nListening on port {}.{admin}",
                if running { "running" } else { "STOPPED" },
                if start == SERVICE_AUTO_START { "yes" } else { "NO" },
                port
            )
        }
    }
}

unsafe fn text_of(h: HWND) -> String {
    let n = GetWindowTextLengthW(h);
    if n <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; n as usize + 1];
    let got = GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32);
    let s = String::from_utf16_lossy(&buf[..got.max(0) as usize]);
    buf.iter_mut().for_each(|c| *c = 0); // do not leave the password in memory
    s
}

unsafe fn refresh() {
    let s = STATUS.with(|c| c.get());
    if !s.is_null() {
        SetWindowTextW(s, wide(&status_text()).as_ptr());
    }
}

unsafe fn ctl(parent: HWND, class: &str, text: &str, style: u32, x: i32, y: i32, w: i32, h: i32, id: usize, font: Ptr) -> HWND {
    let handle = CreateWindowExW(
        0,
        wide(class).as_ptr(),
        wide(text).as_ptr(),
        WS_CHILD | WS_VISIBLE | style,
        x,
        y,
        w,
        h,
        parent,
        id as Ptr,
        GetModuleHandleW(null()),
        null(),
    );
    SendMessageW(handle, WM_SETFONT, font as usize, 1);
    handle
}

unsafe fn create_controls(hwnd: HWND) {
    let font = GetStockObject(DEFAULT_GUI_FONT);
    let title_font = CreateFontW(-21, 0, 0, 0, 600, 0, 0, 0, 1, 0, 0, 5, 0, wide("Segoe UI").as_ptr());
    TITLE_FONT.with(|c| c.set(title_font));
    ACCENT_BRUSH.with(|c| c.set(CreateSolidBrush(ACCENT)));
    let cfg = crate::config::Config::load(&crate::config::default_path()).ok();

    // Accent header band, with the title and credit drawn white on top of it.
    let band = ctl(hwnd, "STATIC", "", 0, 0, 0, 496, 64, 90, font);
    let title = ctl(hwnd, "STATIC", "JadaDev LL Receiver", 0, 22, 12, 452, 28, 91, title_font);
    let sub = ctl(hwnd, "STATIC", concat!("v", env!("CARGO_PKG_VERSION"), "   ·   Made by JadaDev (JADOVEX)"), 0, 23, 40, 452, 18, 92, font);
    HEADER.with(|c| c.set([band, title, sub]));

    // Status
    ctl(hwnd, "BUTTON", "Status", WS_GROUP | BS_GROUPBOX as u32, 16, 78, 464, 92, 100, font);
    let status = ctl(hwnd, "STATIC", "", 0, 30, 98, 436, 64, 101, font);
    SetWindowTextW(status, wide(&status_text()).as_ptr());
    STATUS.with(|c| c.set(status));

    // Set up
    ctl(hwnd, "BUTTON", "Set up", WS_GROUP | BS_GROUPBOX as u32, 16, 182, 464, 158, 102, font);
    ctl(hwnd, "STATIC", "LL password", 0, 30, 212, 100, 20, 103, font);
    let pass = ctl(hwnd, "EDIT", "", WS_BORDER | ES_PASSWORD as u32 | ES_AUTOHSCROLL as u32, 134, 210, 246, 26, ID_GENERATE + 50, font);
    PASS.with(|c| c.set(pass));
    ctl(hwnd, "BUTTON", "Generate", WS_TABSTOP | BS_PUSHBUTTON as u32, 388, 209, 76, 28, ID_GENERATE, font);
    ctl(hwnd, "STATIC", "Port", 0, 30, 250, 100, 20, 104, font);
    let port = ctl(hwnd, "EDIT", &cfg.as_ref().map(|c| c.port).unwrap_or(DEFAULT_PORT).to_string(), WS_BORDER | ES_NUMBER as u32 | ES_AUTOHSCROLL as u32, 134, 248, 90, 26, 105, font);
    PORT.with(|c| c.set(port));
    let keep = ctl(hwnd, "BUTTON", "Keep the receiver reachable — undo firewall rules that would block its own port", WS_TABSTOP | BS_AUTOCHECKBOX as u32 | BS_MULTILINE, 30, 286, 436, 40, 106, font);
    SendMessageW(keep, BM_SETCHECK, usize::from(cfg.as_ref().map(|c| c.keep_reachable).unwrap_or(true)), 0);
    KEEP.with(|c| c.set(keep));

    // Actions
    ctl(hwnd, "BUTTON", "Install / Upgrade", WS_TABSTOP | BS_DEFPUSHBUTTON as u32, 16, 356, 150, 36, ID_INSTALL, font);
    ctl(hwnd, "BUTTON", "Change password", WS_TABSTOP | BS_PUSHBUTTON as u32, 174, 356, 150, 36, ID_CHANGE, font);
    ctl(hwnd, "BUTTON", "Uninstall", WS_TABSTOP | BS_PUSHBUTTON as u32, 332, 356, 148, 36, ID_UNINSTALL, font);
    ctl(hwnd, "BUTTON", "Refresh status", WS_TABSTOP | BS_PUSHBUTTON as u32, 16, 400, 150, 32, ID_REFRESH, font);
    ctl(hwnd, "BUTTON", "Close", WS_TABSTOP | BS_PUSHBUTTON as u32, 332, 400, 148, 32, ID_CLOSE, font);
}

unsafe fn on_command(hwnd: HWND, id: usize) {
    match id {
        ID_GENERATE => {
            let p = crate::generate();
            PASS.with(|c| SetWindowTextW(c.get(), wide(p.as_str()).as_ptr()));
            message_box("Generated LL password", &format!("This password is now in the box. Save it in your password manager:\r\n\r\n    {}", *p), false);
        }
        ID_INSTALL => {
            let port: u16 = PORT.with(|c| text_of(c.get())).trim().parse().unwrap_or(0);
            if port == 0 {
                return message_box("JadaDev LL Receiver", "Enter a port from 1 to 65535.", true);
            }
            let keep = KEEP.with(|c| SendMessageW(c.get(), BM_GETCHECK, 0, 0)) == 1;
            let pass = PASS.with(|c| text_of(c.get()));
            match crate::gui_install(port, keep, &pass) {
                Ok(s) => {
                    PASS.with(|c| SetWindowTextW(c.get(), wide("").as_ptr()));
                    message_box("LL Receiver installed", &s, false);
                }
                Err(e) => message_box("Install did not finish", &e.to_string(), true),
            }
            refresh();
        }
        ID_CHANGE => {
            let pass = PASS.with(|c| text_of(c.get()));
            match crate::gui_set_password(&pass) {
                Ok(s) => {
                    PASS.with(|c| SetWindowTextW(c.get(), wide("").as_ptr()));
                    message_box("Password changed", &s, false);
                }
                Err(e) => message_box("Could not change the password", &e.to_string(), true),
            }
            refresh();
        }
        ID_UNINSTALL => {
            let text = "Remove LL Receiver from this machine?\r\n\r\nYour files, accounts, Remote Desktop and firewall rules are left exactly as they are. Only the receiver's own service, scheduled task, firewall rule and folder are removed.";
            if MessageBoxW(hwnd, wide(text).as_ptr(), wide("Uninstall LL Receiver").as_ptr(), MB_YESNO | MB_ICONQUESTION) == IDYES {
                match super::uninstall() {
                    Ok(()) => message_box("LL Receiver removed", "Done. Everything else on the machine is untouched.", false),
                    Err(e) => message_box("Could not remove it", &e.to_string(), true),
                }
                refresh();
            }
        }
        ID_REFRESH => refresh(),
        ID_CLOSE => {
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        }
        _ => {}
    }
}

/// Step the window's opacity for the fade in or out.
unsafe fn fade(hwnd: HWND, timer: usize) {
    let target = if timer == FADE_IN { 255 } else { 0 };
    let a = (ALPHA.get() + if timer == FADE_IN { STEP } else { -STEP }).clamp(0, 255);
    ALPHA.set(a);
    SetLayeredWindowAttributes(hwnd, 0, a as u8, LWA_ALPHA);
    if a == target {
        KillTimer(hwnd, timer);
        if timer == FADE_OUT {
            DestroyWindow(hwnd);
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            create_controls(hwnd);
            0
        }
        WM_COMMAND => {
            on_command(hwnd, wp & 0xffff);
            0
        }
        WM_TIMER => {
            fade(hwnd, wp);
            0
        }
        // Header text is white on the accent band; every other label sits on white.
        WM_CTLCOLORSTATIC => {
            let on_header = HEADER.with(|c| c.get()).contains(&(lp as HWND));
            if on_header {
                SetTextColor(wp as _, WHITE);
                SetBkColor(wp as _, ACCENT);
                ACCENT_BRUSH.with(|c| c.get()) as LRESULT
            } else {
                GetStockObject(WHITE_BRUSH) as LRESULT
            }
        }
        WM_CTLCOLORBTN => GetStockObject(WHITE_BRUSH) as LRESULT,
        WM_CLOSE => {
            // Fade out, then destroy. Guard against being asked twice.
            if !CLOSING.replace(true) {
                KillTimer(hwnd, FADE_IN);
                SetTimer(hwnd, FADE_OUT, 12, None);
            }
            0
        }
        WM_DESTROY => {
            ACCENT_BRUSH.with(|c| { if !c.get().is_null() { DeleteObject(c.get()); } });
            TITLE_FONT.with(|c| { if !c.get().is_null() { DeleteObject(c.get()); } });
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// Create the window and run its message loop until it is closed. Must run on the main thread.
pub fn show_window() -> io::Result<()> {
    unsafe {
        hide_console();
        let instance = GetModuleHandleW(null());
        let class = wide("JadaDevLLReceiverWindow");
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(wndproc);
        wc.hInstance = instance;
        wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        wc.hbrBackground = (COLOR_WINDOW as usize + 1) as Ptr;
        wc.lpszClassName = class.as_ptr();
        RegisterClassW(&wc);

        let (w, h) = (496, 486);
        let x = (GetSystemMetrics(SM_CXSCREEN) - w) / 2;
        let y = (GetSystemMetrics(SM_CYSCREEN) - h) / 2;
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED,
            class.as_ptr(),
            wide("JadaDev LL Receiver").as_ptr(),
            WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
            x.max(0),
            y.max(0),
            w,
            h,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            return Err(io::Error::last_os_error());
        }
        // Start invisible, show, then fade in.
        SetLayeredWindowAttributes(hwnd, 0, 0, LWA_ALPHA);
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        SetTimer(hwnd, FADE_IN, 12, None);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}
