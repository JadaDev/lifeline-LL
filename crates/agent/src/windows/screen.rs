//! Remote control. Services cannot see the desktop, so the service starts a helper inside
//! the chosen session. The helper runs as SYSTEM, which lets it follow the sign-in screen,
//! the lock screen and UAC prompts. The two talk over a pair of private named pipes.

use super::sessions::console_session;
use super::{own_token, wide, Owned};
use jpeg_encoder::{ColorType, Encoder, SamplingFactor};
use lifeline_proto::*;
use std::collections::HashSet;
use std::ffi::c_void;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::os::windows::io::FromRawHandle;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
use windows_sys::Win32::Security::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};
use windows_sys::Win32::System::Pipes::*;
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::StationsAndDesktops::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use winreg::enums::*;
use winreg::RegKey;

// ---- framing on the pipes ----

fn send(w: &mut impl Write, r: &Record) -> io::Result<()> {
    let (kind, body) = match r {
        Record::Json(b) => (0u8, b),
        Record::Data(b) => (1u8, b),
    };
    let mut out = Vec::with_capacity(body.len() + 5);
    out.push(kind);
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(body);
    w.write_all(&out)
}

fn receive(r: &mut impl Read) -> io::Result<Record> {
    let mut head = [0u8; 5];
    r.read_exact(&mut head)?;
    let mut body = vec![0u8; u32::from_le_bytes(head[1..].try_into().unwrap()) as usize];
    r.read_exact(&mut body)?;
    Ok(if head[0] == 0 { Record::Json(body) } else { Record::Data(body) })
}

fn json<T: serde::Serialize>(v: &T) -> Record {
    Record::Json(serde_json::to_vec(v).unwrap_or_default())
}

fn last() -> io::Error {
    io::Error::last_os_error()
}

// ---- service side ----

struct Helper {
    process: Owned,
    session: u32,
    to: Option<File>,
}

impl Drop for Helper {
    fn drop(&mut self) {
        // Closing the pipe asks the helper to let go of held keys and exit by itself.
        drop(self.to.take());
        unsafe {
            if WaitForSingleObject(self.process.0, 1000) != WAIT_OBJECT_0 {
                TerminateProcess(self.process.0, 0);
            }
        }
    }
}

fn own_session() -> u32 {
    let mut id = 0;
    unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut id) };
    id
}

/// Each pipe carries data one way only: Windows blocks a write on a handle that is busy
/// reading. It is opened for both because a read-only end may not change its own mode.
fn make_pipe(name: &str) -> io::Result<Owned> {
    unsafe {
        // Owner and SYSTEM only. A random name plus "first instance" rules out an impostor.
        let mut sd: PSECURITY_DESCRIPTOR = null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(wide("D:P(A;;GA;;;SY)(A;;GA;;;OW)").as_ptr(), 1, &mut sd, null_mut()) == 0 {
            return Err(last());
        }
        let sa = SECURITY_ATTRIBUTES { nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd, bInheritHandle: 0 };
        let h = CreateNamedPipeW(
            wide(name).as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_NOWAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            1 << 20,
            1 << 20,
            0,
            &sa,
        );
        let e = last();
        LocalFree(sd);
        if h == INVALID_HANDLE_VALUE { Err(e) } else { Ok(Owned(h)) }
    }
}

/// Wait for our helper, and nobody else, to open the pipe.
fn accept(pipe: Owned, process: &Owned, pid: u32) -> io::Result<File> {
    let end = Instant::now() + Duration::from_secs(10);
    unsafe {
        loop {
            // On a non-blocking pipe success only means "ready"; this error means "connected".
            if ConnectNamedPipe(pipe.0, null_mut()) == 0 && GetLastError() == ERROR_PIPE_CONNECTED {
                break;
            }
            if WaitForSingleObject(process.0, 10) == WAIT_OBJECT_0 || Instant::now() > end {
                return Err(io::Error::other("The screen helper did not start."));
            }
        }
        let mut client = 0;
        if GetNamedPipeClientProcessId(pipe.0, &mut client) == 0 || client != pid {
            return Err(io::Error::other("An unexpected program answered instead of the screen helper."));
        }
        let mode = PIPE_READMODE_BYTE | PIPE_WAIT;
        if SetNamedPipeHandleState(pipe.0, &mode, null(), null()) == 0 {
            return Err(last());
        }
        let h = pipe.0;
        std::mem::forget(pipe);
        Ok(File::from_raw_handle(h as _))
    }
}

fn spawn(session: u32, quality: Quality) -> io::Result<(Helper, File)> {
    let name = format!(r"\\.\pipe\ll-rdp-{:032x}", rand::random::<u128>());
    let up = make_pipe(&format!("{name}-up"))?;
    let down = make_pipe(&format!("{name}-down"))?;
    let q = match quality {
        Quality::Fast => "fast",
        Quality::Balanced => "balanced",
        Quality::Sharp => "sharp",
    };
    let exe = std::env::current_exe()?;
    let mut cmd = wide(&format!("\"{}\" screen-helper {name} {q}", exe.display()));
    let mut desktop = wide(r"winsta0\default");
    unsafe {
        let mut si: STARTUPINFOW = std::mem::zeroed();
        si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
        si.lpDesktop = desktop.as_mut_ptr();
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        let ok = if session == own_session() {
            CreateProcessW(null(), cmd.as_mut_ptr(), null(), null(), 0, CREATE_NO_WINDOW, null(), null(), &si, &mut pi)
        } else {
            let own = own_token(TOKEN_DUPLICATE | TOKEN_QUERY)?;
            let mut t: HANDLE = null_mut();
            if DuplicateTokenEx(own.0, TOKEN_ALL_ACCESS, null(), SecurityImpersonation, TokenPrimary, &mut t) == 0 {
                return Err(last());
            }
            let t = Owned(t);
            if SetTokenInformation(t.0, TokenSessionId, &session as *const u32 as *const c_void, 4) == 0 {
                return Err(last());
            }
            CreateProcessAsUserW(t.0, null(), cmd.as_mut_ptr(), null(), null(), 0, CREATE_NO_WINDOW, null(), null(), &si, &mut pi)
        };
        if ok == 0 {
            return Err(last());
        }
        drop(Owned(pi.hThread));
        let process = Owned(pi.hProcess);
        let opened = accept(up, &process, pi.dwProcessId).and_then(|u| Ok((u, accept(down, &process, pi.dwProcessId)?)));
        match opened {
            Ok((from, to)) => Ok((Helper { process, session, to: Some(to) }, from)),
            Err(e) => {
                TerminateProcess(process.0, 1);
                Err(e)
            }
        }
    }
}

type Slot = Arc<Mutex<Option<Helper>>>;

pub fn screen(mut rx: SecureReader<TcpStream>, mut tx: SecureWriter<TcpStream>, session: Option<u32>, quality: Quality) -> io::Result<()> {
    let slot: Slot = Arc::default();
    let closed = Arc::new(AtomicBool::new(false));
    let quality = Arc::new(Mutex::new(quality));
    let target = move || session.or_else(console_session).unwrap_or_else(own_session);

    let input = {
        let (slot, closed, quality) = (slot.clone(), closed.clone(), quality.clone());
        thread::spawn(move || {
            while let Ok(r) = rx.next() {
                match r.parse::<ScreenInput>() {
                    Ok(ScreenInput::SecureAttention) => {
                        let at_console = slot.lock().unwrap().as_ref().is_none_or(|h| Some(h.session) == console_session());
                        allow_sas();
                        if at_console {
                            send_sas();
                            continue;
                        }
                        // For a Remote Desktop session it has to come from inside that session.
                    }
                    Ok(ScreenInput::Quality { quality: q }) => *quality.lock().unwrap() = q,
                    Ok(_) => {}
                    Err(_) => continue,
                }
                if let Some(to) = slot.lock().unwrap().as_mut().and_then(|h| h.to.as_mut()) {
                    let _ = send(to, &r);
                }
            }
            closed.store(true, Ordering::Relaxed);
            drop(slot.lock().unwrap().take());
        })
    };
    // When someone connects over RDP the console moves to a new session. Follow it.
    {
        let (slot, closed) = (slot.clone(), closed.clone());
        thread::spawn(move || {
            while session.is_none() && !closed.load(Ordering::Relaxed) {
                thread::sleep(Duration::from_millis(700));
                let mut s = slot.lock().unwrap();
                if s.as_ref().is_some_and(|h| h.session != target()) {
                    drop(s.take());
                }
            }
        });
    }

    let mut failures = 0;
    while !closed.load(Ordering::Relaxed) {
        let begun = Instant::now();
        let q = *quality.lock().unwrap();
        let error = match spawn(target(), q) {
            Ok((helper, mut from)) => {
                *slot.lock().unwrap() = Some(helper);
                if closed.load(Ordering::Relaxed) {
                    break;
                }
                while let Ok(r) = receive(&mut from) {
                    if tx.record(&r).is_err() {
                        closed.store(true, Ordering::Relaxed);
                        break;
                    }
                }
                "The screen of this session cannot be read.".to_string()
            }
            Err(e) => e.to_string(),
        };
        drop(slot.lock().unwrap().take());
        failures = if begun.elapsed() > Duration::from_secs(5) { 0 } else { failures + 1 };
        if failures >= 5 {
            let _ = tx.json(&ScreenEvent::Error { message: error });
            break;
        }
        thread::sleep(Duration::from_millis(300));
    }
    closed.store(true, Ordering::Relaxed);
    drop(slot.lock().unwrap().take());
    let _ = tx.get_ref().shutdown(Shutdown::Both);
    let _ = input.join();
    Ok(())
}

/// Windows ignores Ctrl+Alt+Del from programs unless a policy allows it. Allow it for
/// a moment, then put the policy back as it was.
fn allow_sas() {
    static BUSY: AtomicBool = AtomicBool::new(false);
    const KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System";
    const NAME: &str = "SoftwareSASGeneration";
    if BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    let key = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(KEY, KEY_READ | KEY_SET_VALUE);
    let Ok(key) = key else {
        BUSY.store(false, Ordering::SeqCst);
        return;
    };
    let before = key.get_value::<u32, _>(NAME).ok();
    let _ = key.set_value(NAME, &3u32);
    thread::spawn(move || {
        thread::sleep(Duration::from_secs(2));
        let _ = match before {
            Some(v) => key.set_value(NAME, &v),
            None => key.delete_value(NAME),
        };
        BUSY.store(false, Ordering::SeqCst);
    });
}

fn send_sas() {
    unsafe {
        let lib = LoadLibraryExW(wide("sas.dll").as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        if !lib.is_null() {
            if let Some(f) = GetProcAddress(lib, c"SendSAS".as_ptr() as *const u8) {
                let f: unsafe extern "system" fn(BOOL) = std::mem::transmute(f);
                f(0);
            }
        }
    }
}

// ---- helper side ----

/// Keeps the calling thread on whichever desktop is receiving input right now.
struct Desktop {
    current: HDESK,
    name: String,
}

impl Desktop {
    fn new() -> Self {
        Desktop { current: null_mut(), name: String::new() }
    }

    /// Returns true when the thread moved to another desktop.
    fn follow(&mut self) -> bool {
        unsafe {
            let d = OpenInputDesktop(0, 0, GENERIC_ALL);
            if d.is_null() {
                return false;
            }
            let mut buf = [0u16; 128];
            let mut n = 0;
            GetUserObjectInformationW(d as _, UOI_NAME, buf.as_mut_ptr() as *mut c_void, 256, &mut n);
            let name = super::from_wide(buf.as_ptr());
            if name == self.name || SetThreadDesktop(d) == 0 {
                CloseDesktop(d);
                return false;
            }
            if !self.current.is_null() {
                CloseDesktop(self.current);
            }
            self.current = d;
            self.name = name;
            true
        }
    }
}

struct Capture {
    screen: HDC,
    mem: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    x: i32,
    y: i32,
    w: usize,
    h: usize,
}

fn screen_rect() -> (i32, i32, usize, usize) {
    unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1) as usize,
            GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1) as usize,
        )
    }
}

impl Capture {
    fn new() -> Option<Self> {
        unsafe {
            let (x, y, w, h) = screen_rect();
            let screen = GetDC(null_mut());
            if screen.is_null() {
                return None;
            }
            let mem = CreateCompatibleDC(screen);
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = w as i32;
            info.bmiHeader.biHeight = -(h as i32);
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            let mut bits: *mut c_void = null_mut();
            let bitmap = CreateDIBSection(screen, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bitmap.is_null() || bits.is_null() {
                DeleteDC(mem);
                ReleaseDC(null_mut(), screen);
                return None;
            }
            let old = SelectObject(mem, bitmap as _);
            Some(Capture { screen, mem, bitmap, old, bits: bits as *mut u8, x, y, w, h })
        }
    }

    fn grab(&mut self) -> Option<&[u8]> {
        unsafe {
            if BitBlt(self.mem, 0, 0, self.w as i32, self.h as i32, self.screen, self.x, self.y, SRCCOPY | CAPTUREBLT) == 0 {
                return None;
            }
            GdiFlush();
            Some(std::slice::from_raw_parts(self.bits, self.w * self.h * 4))
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.mem, self.old);
            DeleteObject(self.bitmap as _);
            DeleteDC(self.mem);
            ReleaseDC(null_mut(), self.screen);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

const TILE: usize = 64;

/// The areas that differ between two frames, as few rectangles made of whole tiles.
fn dirty(now: &[u8], before: &[u8], w: usize, h: usize) -> Vec<Rect> {
    let stride = w * 4;
    let mut done: Vec<Rect> = Vec::new();
    let mut open: Vec<Rect> = Vec::new();
    for ty in (0..h).step_by(TILE) {
        let th = TILE.min(h - ty);
        let mut row: Vec<Rect> = Vec::new();
        for tx in (0..w).step_by(TILE) {
            let tw = TILE.min(w - tx);
            let changed = (ty..ty + th).any(|y| {
                let a = y * stride + tx * 4;
                now[a..a + tw * 4] != before[a..a + tw * 4]
            });
            if changed {
                match row.last_mut() {
                    Some(r) if r.x + r.w == tx => r.w += tw,
                    _ => row.push(Rect { x: tx, y: ty, w: tw, h: th }),
                }
            }
        }
        // Grow a rectangle downwards while the row below has the same shape.
        let mut next = Vec::new();
        for r in row {
            match open.iter().position(|o| o.x == r.x && o.w == r.w) {
                Some(i) => {
                    let mut o = open.swap_remove(i);
                    o.h += r.h;
                    next.push(o);
                }
                None => next.push(r),
            }
        }
        done.append(&mut open);
        open = next;
    }
    done.append(&mut open);
    done
}

fn encode(seq: u32, frame: &[u8], w: usize, rects: &[Rect], quality: Quality) -> io::Result<Vec<u8>> {
    let (q, sampling) = match quality {
        Quality::Fast => (45, SamplingFactor::F_2_2),
        Quality::Balanced => (72, SamplingFactor::F_2_2),
        Quality::Sharp => (92, SamplingFactor::F_1_1),
    };
    let mut out = Vec::with_capacity(64 * 1024);
    out.push(1);
    out.extend_from_slice(&seq.to_le_bytes());
    out.extend_from_slice(&(rects.len() as u16).to_le_bytes());
    let mut pixels = Vec::new();
    for r in rects {
        pixels.clear();
        for y in r.y..r.y + r.h {
            let a = (y * w + r.x) * 4;
            pixels.extend_from_slice(&frame[a..a + r.w * 4]);
        }
        let mut jpeg = Vec::with_capacity(r.w * r.h / 6 + 1024);
        let mut e = Encoder::new(&mut jpeg, q);
        e.set_sampling_factor(sampling);
        e.encode(&pixels, r.w as u16, r.h as u16, ColorType::Bgra).map_err(io::Error::other)?;
        for v in [r.x, r.y, r.w, r.h] {
            out.extend_from_slice(&(v as u16).to_le_bytes());
        }
        out.extend_from_slice(&(jpeg.len() as u32).to_le_bytes());
        out.extend_from_slice(&jpeg);
    }
    Ok(out)
}

pub fn helper(args: &[String]) -> io::Result<()> {
    let [name, quality] = args else { return Err(io::Error::other("This command is only used by the receiver itself.")) };
    let quality = Mutex::new(serde_json::from_value::<Quality>(quality.as_str().into())?);
    let mut up = OpenOptions::new().write(true).open(format!("{name}-up"))?;
    let mut down = OpenOptions::new().read(true).open(format!("{name}-down"))?;
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };

    let shared = Arc::new((quality, AtomicU32::new(0), AtomicU32::new(0)));
    let for_input = shared.clone();
    thread::spawn(move || {
        let (quality, sent, acked) = &*for_input;
        let mut desktop = Desktop::new();
        let mut held = Held::default();
        while let Ok(r) = receive(&mut down) {
            let Ok(input) = r.parse::<ScreenInput>() else { continue };
            match input {
                // An acknowledgement may still belong to a helper that ran before this one.
                ScreenInput::Ack { seq } if seq <= sent.load(Ordering::Relaxed) => acked.store(seq, Ordering::Relaxed),
                ScreenInput::Ack { .. } => {}
                ScreenInput::Quality { quality: q } => *quality.lock().unwrap() = q,
                ScreenInput::SecureAttention => send_sas(),
                other => {
                    desktop.follow();
                    held.apply(other);
                }
            }
        }
        held.release();
        std::process::exit(0);
    });

    let result = capture_loop(&mut up, &shared);
    // Give the input thread time to release held keys; it ends the process.
    thread::sleep(Duration::from_millis(600));
    result
}

type Shared = (Mutex<Quality>, AtomicU32, AtomicU32);

fn capture_loop(up: &mut File, shared: &Shared) -> io::Result<()> {
    let (quality, sent, acked) = shared;
    let mut desktop = Desktop::new();
    let mut capture: Option<Capture> = None;
    let mut before: Vec<u8> = Vec::new();
    let mut used = *quality.lock().unwrap();
    let mut size = (0, 0);
    let mut quiet = 0u32;
    let mut blind = Instant::now();
    loop {
        let tick = Instant::now();
        // Two frames in flight keep it smooth without building up delay on slow lines.
        if sent.load(Ordering::Relaxed).wrapping_sub(acked.load(Ordering::Relaxed)) >= 2 {
            thread::sleep(Duration::from_millis(3));
            continue;
        }
        let q = *quality.lock().unwrap();
        if q != used {
            used = q;
            before.clear();
        }
        let moved = desktop.follow();
        if moved || capture.as_ref().is_some_and(|c| (c.x, c.y, c.w, c.h) != screen_rect()) {
            capture = None;
        }
        if capture.is_none() {
            capture = Capture::new();
            before.clear();
        }
        let Some((frame, w, h)) = capture.as_mut().and_then(|c| {
            let (w, h) = (c.w, c.h);
            c.grab().map(|f| (f, w, h))
        }) else {
            capture = None;
            if blind.elapsed() > Duration::from_secs(8) {
                return Err(io::Error::other("no picture"));
            }
            thread::sleep(Duration::from_millis(150));
            continue;
        };
        blind = Instant::now();
        if size != (w, h) {
            size = (w, h);
            before.clear();
            send(up, &json(&ScreenEvent::Size { width: w as u32, height: h as u32 }))?;
        }
        let rects = if before.len() == frame.len() { dirty(frame, &before, w, h) } else { vec![Rect { x: 0, y: 0, w, h }] };
        if rects.is_empty() {
            quiet += 1;
        } else {
            quiet = 0;
            let seq = sent.load(Ordering::Relaxed) + 1;
            let data = encode(seq, frame, w, &rects, used)?;
            before.clear();
            before.extend_from_slice(frame);
            sent.store(seq, Ordering::Relaxed);
            send(up, &Record::Data(data))?;
        }
        // About 25 pictures a second while things move, 8 when the screen is still.
        let pace = Duration::from_millis(if quiet > 25 { 125 } else { 40 });
        thread::sleep(pace.saturating_sub(tick.elapsed()));
    }
}

/// Keys and buttons that are down, so none stays stuck when the connection drops.
#[derive(Default)]
struct Held {
    keys: HashSet<(u16, bool)>,
    buttons: HashSet<u8>,
}

fn inject(inputs: &[INPUT]) {
    unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
}

fn mouse(flags: MOUSE_EVENT_FLAGS, x: i32, y: i32, data: i32) -> INPUT {
    INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: x, dy: y, mouseData: data as _, dwFlags: flags, time: 0, dwExtraInfo: 0 } } }
}

fn key(scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: 0, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 } } }
}

impl Held {
    fn key(&mut self, scan: u16, ext: bool, down: bool) {
        if down {
            self.keys.insert((scan, ext));
        } else {
            self.keys.remove(&(scan, ext));
        }
        inject(&[key(scan, KEYEVENTF_SCANCODE | if ext { KEYEVENTF_EXTENDEDKEY } else { 0 } | if down { 0 } else { KEYEVENTF_KEYUP })]);
    }

    fn button(&mut self, button: u8, down: bool) {
        let flag = match (button, down) {
            (0, true) => MOUSEEVENTF_LEFTDOWN,
            (0, false) => MOUSEEVENTF_LEFTUP,
            (1, true) => MOUSEEVENTF_MIDDLEDOWN,
            (1, false) => MOUSEEVENTF_MIDDLEUP,
            (2, true) => MOUSEEVENTF_RIGHTDOWN,
            (2, false) => MOUSEEVENTF_RIGHTUP,
            _ => return,
        };
        if down {
            self.buttons.insert(button);
        } else {
            self.buttons.remove(&button);
        }
        inject(&[mouse(flag, 0, 0, 0)]);
    }

    fn apply(&mut self, input: ScreenInput) {
        match input {
            ScreenInput::Move { x, y } => inject(&[mouse(MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK, x as i32, y as i32, 0)]),
            ScreenInput::Button { button, down } => self.button(button, down),
            ScreenInput::Wheel { dx, dy } => {
                if dy != 0 {
                    inject(&[mouse(MOUSEEVENTF_WHEEL, 0, 0, dy)]);
                }
                if dx != 0 {
                    inject(&[mouse(MOUSEEVENTF_HWHEEL, 0, 0, dx)]);
                }
            }
            ScreenInput::Key { scan, ext, down } => self.key(scan, ext, down),
            ScreenInput::Text { text } => {
                for unit in text.replace("\r\n", "\n").encode_utf16() {
                    if unit == b'\n' as u16 {
                        inject(&[key(0x1c, KEYEVENTF_SCANCODE), key(0x1c, KEYEVENTF_SCANCODE | KEYEVENTF_KEYUP)]);
                    } else {
                        inject(&[key(unit, KEYEVENTF_UNICODE), key(unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP)]);
                    }
                    // The sign-in screen drops characters that arrive all at once.
                    thread::sleep(Duration::from_millis(4));
                }
            }
            ScreenInput::ReleaseKeys => self.release(),
            _ => {}
        }
    }

    fn release(&mut self) {
        for (scan, ext) in self.keys.clone() {
            self.key(scan, ext, false);
        }
        for b in self.buttons.clone() {
            self.button(b, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changed_areas_are_found_and_merged() {
        let (w, h) = (200, 150);
        let a = vec![0u8; w * h * 4];
        assert!(dirty(&a, &a, w, h).is_empty());
        let mut b = a.clone();
        b[(70 * w + 10) * 4] = 1;
        assert_eq!(dirty(&b, &a, w, h), [Rect { x: 0, y: 64, w: 64, h: 64 }]);
        // The last, partly filled tile in the corner.
        b = a.clone();
        b[(149 * w + 199) * 4 + 3] = 1;
        assert_eq!(dirty(&b, &a, w, h), [Rect { x: 192, y: 128, w: 8, h: 22 }]);
        // Everything changed: one rectangle, not a dozen tiles.
        assert_eq!(dirty(&vec![9u8; w * h * 4], &a, w, h), [Rect { x: 0, y: 0, w, h }]);
    }
}
