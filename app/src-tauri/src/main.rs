#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bundle;
mod store;
mod text;

use lifeline_client::proto::{Open, Quality, Record, Request, ScreenInput, SecureWriter, ShellMessage, Welcome};
use lifeline_client::{Client, Closer, Conn, Failure};
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use store::{LoginView, MachineView, SnippetView, Store};
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{Manager, State};
use zeroize::Zeroizing;

type Result<T> = std::result::Result<T, String>;

struct Stream {
    session: String,
    tx: Mutex<SecureWriter<TcpStream>>,
    closer: Closer,
}

struct App {
    store: Store,
    next: AtomicU64,
    sessions: Mutex<HashMap<String, Arc<Client>>>,
    /// Open terminals and screens.
    streams: Mutex<HashMap<String, Arc<Stream>>>,
    transfers: Mutex<HashMap<String, Arc<AtomicBool>>>,
}

type Shared<'a> = State<'a, Arc<App>>;

impl App {
    fn id(&self, kind: &str) -> String {
        format!("{kind}{}", self.next.fetch_add(1, Ordering::Relaxed))
    }

    fn client(&self, session: &str) -> Result<Arc<Client>> {
        self.sessions.lock().unwrap().get(session).cloned().ok_or("This machine is no longer connected.".into())
    }

    fn stream(&self, id: &str) -> Result<Arc<Stream>> {
        self.streams.lock().unwrap().get(id).cloned().ok_or("This connection is closed.".into())
    }
}

/// Network work happens off the interface's thread.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())?
}

#[derive(Serialize)]
struct Connected {
    session: String,
    machine: String,
    welcome: Welcome,
}

#[tauri::command]
fn machines(app: Shared) -> Vec<MachineView> {
    app.store.views()
}

/// Save an account password for a machine, so the owner can read it later.
#[tauri::command]
fn save_login(app: Shared, machine: String, user: String, password: String) -> Result<()> {
    app.store.save_login(&machine, &user, &password)
}

#[tauri::command]
fn logins(app: Shared, machine: String) -> Vec<LoginView> {
    app.store.logins(&machine)
}

#[tauri::command]
fn forget_login(app: Shared, machine: String, user: String) -> Result<()> {
    app.store.forget_login(&machine, &user)
}

/// Named texts to type on the remote screen, saved per machine.
#[tauri::command]
fn save_snippet(app: Shared, machine: String, label: String, text: String) -> Result<()> {
    app.store.save_snippet(&machine, &label, &text)
}

#[tauri::command]
fn snippets(app: Shared, machine: String) -> Vec<SnippetView> {
    app.store.snippets(&machine)
}

#[tauri::command]
fn forget_snippet(app: Shared, machine: String, label: String) -> Result<()> {
    app.store.forget_snippet(&machine, &label)
}

#[tauri::command]
fn rename_machine(app: Shared, id: String, name: String) -> Result<()> {
    app.store.rename(&id, &name)
}

#[tauri::command]
fn remove_machine(app: Shared, id: String) -> Result<()> {
    app.store.remove(&id)
}

/// Milliseconds to reach the agent's port, or an error when it does not answer.
#[tauri::command]
async fn probe(host: String, port: u16) -> Result<u32> {
    blocking(move || lifeline_client::probe(&host, port).map(|d| d.as_millis() as u32)).await
}

#[tauri::command]
async fn connect(app: Shared<'_>, address: String, password: String, remember: bool) -> Result<Connected> {
    let (app, password) = (app.inner().clone(), Zeroizing::new(password));
    blocking(move || {
        let (host, port) = lifeline_client::parse_address(&address)?;
        if password.is_empty() {
            return Err("Enter the LL password for this machine.".into());
        }
        sign_in(&app, &host, port, &password, remember)
    })
    .await
}

#[tauri::command]
async fn connect_saved(app: Shared<'_>, id: String) -> Result<Connected> {
    let app = app.inner().clone();
    blocking(move || {
        let views = serde_json::to_value(app.store.views()).map_err(|e| e.to_string())?;
        let m = views.as_array().and_then(|a| a.iter().find(|m| m["id"] == id.as_str())).ok_or("That machine is no longer in the list.")?;
        let password = app.store.password(&id).ok_or("The remembered password could not be read. Enter it again.")?;
        sign_in(&app, m["host"].as_str().unwrap_or(""), m["port"].as_u64().unwrap_or(0) as u16, &password, true)
    })
    .await
}

fn sign_in(app: &App, host: &str, port: u16, password: &str, remember: bool) -> Result<Connected> {
    let client = Client::connect(host, port, password)?;
    let welcome = client.welcome.clone();
    let machine = app.store.remember(host, port, &welcome.hostname, &welcome.platform, &welcome.os, remember.then_some(password))?;
    let session = app.id("session");
    app.sessions.lock().unwrap().insert(session.clone(), Arc::new(client));
    Ok(Connected { session, machine, welcome })
}

#[tauri::command]
fn disconnect(app: Shared, session: String) {
    app.sessions.lock().unwrap().remove(&session);
    app.streams.lock().unwrap().retain(|_, s| {
        let keep = s.session != session;
        if !keep {
            s.closer.close();
        }
        keep
    });
}

#[tauri::command]
async fn call(app: Shared<'_>, session: String, request: Request) -> Result<Value> {
    let client = app.client(&session)?;
    blocking(move || client.call(&request)).await
}

/// Pass everything a terminal or screen sends on to the interface. The first byte
/// tells messages (0) from data (1).
fn relay(app: Arc<App>, session: String, conn: Conn, out: Channel<InvokeResponseBody>) -> Result<String> {
    let closer = conn.closer()?;
    let Conn { mut rx, tx } = conn;
    let id = app.id("stream");
    app.streams.lock().unwrap().insert(id.clone(), Arc::new(Stream { session, tx: Mutex::new(tx), closer }));
    let key = id.clone();
    thread::spawn(move || {
        let forward = |kind: u8, body: &[u8]| {
            let mut b = Vec::with_capacity(body.len() + 1);
            b.push(kind);
            b.extend_from_slice(body);
            out.send(InvokeResponseBody::Raw(b)).is_ok()
        };
        while let Ok(r) = rx.next() {
            let sent = match &r {
                Record::Json(b) => forward(0, b),
                Record::Data(b) => forward(1, b),
            };
            if !sent {
                break;
            }
        }
        forward(0, br#"{"t":"closed"}"#);
        if let Some(s) = app.streams.lock().unwrap().remove(&key) {
            s.closer.close();
        }
    });
    Ok(id)
}

#[tauri::command]
async fn open_shell(app: Shared<'_>, session: String, shell: String, cols: u16, rows: u16, out: Channel<InvokeResponseBody>) -> Result<String> {
    let app = app.inner().clone();
    let client = app.client(&session)?;
    blocking(move || relay(app, session, client.open(&Open::Shell { shell, cols, rows })?, out)).await
}

#[tauri::command]
async fn open_screen(app: Shared<'_>, session: String, target: Option<u32>, quality: Quality, out: Channel<InvokeResponseBody>) -> Result<String> {
    let app = app.inner().clone();
    let client = app.client(&session)?;
    blocking(move || relay(app, session, client.open(&Open::Screen { session: target, quality })?, out)).await
}

#[tauri::command]
fn shell_write(app: Shared, id: String, data: String) -> Result<()> {
    app.stream(&id)?.tx.lock().unwrap().data(data.as_bytes()).map_err(|e| e.to_string())
}

#[tauri::command]
fn shell_resize(app: Shared, id: String, cols: u16, rows: u16) -> Result<()> {
    app.stream(&id)?.tx.lock().unwrap().json(&ShellMessage::Resize { cols, rows }).map_err(|e| e.to_string())
}

/// Several inputs at once, in order.
#[tauri::command]
fn screen_input(app: Shared, id: String, inputs: Vec<ScreenInput>) -> Result<()> {
    let s = app.stream(&id)?;
    let mut tx = s.tx.lock().unwrap();
    inputs.iter().try_for_each(|i| tx.json(i)).map_err(|e| e.to_string())
}

#[tauri::command]
fn close_stream(app: Shared, id: String) {
    if let Some(s) = app.streams.lock().unwrap().remove(&id) {
        s.closer.close();
    }
}

#[derive(serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Transfer {
    Download { path: String, dir: bool, to: PathBuf },
    Upload { from: PathBuf, path: String, overwrite: bool },
    /// Pack several files and folders into one archive on this computer.
    Zip { items: Vec<bundle::Item>, to: PathBuf },
}

#[tauri::command]
async fn transfer(app: Shared<'_>, session: String, id: String, job: Transfer, progress: Channel<lifeline_client::Progress>) -> Result<lifeline_client::Summary> {
    let app = app.inner().clone();
    let client = app.client(&session)?;
    let cancel = Arc::new(AtomicBool::new(false));
    app.transfers.lock().unwrap().insert(id.clone(), cancel.clone());
    blocking(move || {
        // Ten updates a second are plenty for a progress bar.
        let mut last = Instant::now() - Duration::from_secs(1);
        let mut report = |p: lifeline_client::Progress| {
            if last.elapsed() > Duration::from_millis(100) {
                last = Instant::now();
                let _ = progress.send(p);
            }
        };
        let result = match job {
            Transfer::Download { path, dir, to } => client.download(&path, dir, &to, &cancel, &mut report),
            Transfer::Upload { from, path, overwrite } => client.upload(&from, &path, overwrite, &cancel, &mut report),
            Transfer::Zip { items, to } => bundle::plan(items, &cancel, &mut |path| client.get(&Request::Walk { path: path.into() }))
                .and_then(|plan| bundle::write(plan, &to, &mut client.fetcher()?, &cancel, &mut report)),
        };
        app.transfers.lock().unwrap().remove(&id);
        result
    })
    .await
}

#[tauri::command]
fn cancel_transfer(app: Shared, id: String) {
    if let Some(c) = app.transfers.lock().unwrap().get(&id) {
        c.store(true, Ordering::Relaxed);
    }
}

#[derive(Serialize)]
struct TextFile {
    text: String,
    encoding: text::Encoding,
    /// Given back when saving, to notice changes made by someone else in between.
    stamp: String,
}

/// Collects a file in memory, but no more than the editor takes. A file can grow while it is read.
struct Limited(Vec<u8>);

impl std::io::Write for Limited {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        if (self.0.len() + b.len()) as u64 > text::LIMIT {
            return Err(std::io::Error::other(TOO_BIG));
        }
        self.0.extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

const TOO_BIG: &str = "This file is over 5 MB, too big to edit here. Download it instead.";

fn fetch_small(client: &Client, path: &str) -> std::result::Result<Vec<u8>, Failure> {
    let mut remote = client.fetcher().map_err(Failure::Stop)?;
    if remote.begin(path)? > text::LIMIT {
        return Err(Failure::File(TOO_BIG.into()));
    }
    let mut out = Limited(Vec::new());
    remote.copy(&mut out, &AtomicBool::new(false), &mut |_| {})?;
    Ok(out.0)
}

#[tauri::command]
async fn read_text(app: Shared<'_>, session: String, path: String) -> Result<TextFile> {
    let client = app.client(&session)?;
    blocking(move || {
        let bytes = fetch_small(&client, &path)?;
        let (text, encoding) = text::decode(&bytes)?;
        Ok(TextFile { text, encoding, stamp: text::stamp(&bytes) })
    })
    .await
}

/// Replace a file with this text and return its new stamp. With the stamp it had when it was opened,
/// nothing is written if the file has changed since, and the answer is `None`.
#[tauri::command]
async fn save_text(app: Shared<'_>, session: String, path: String, text: String, encoding: text::Encoding, stamp: Option<String>) -> Result<Option<String>> {
    let client = app.client(&session)?;
    blocking(move || {
        let bytes = text::encode(&text, encoding)?;
        if let Some(stamp) = stamp {
            match fetch_small(&client, &path) {
                Ok(now) if text::stamp(&now) == stamp => {}
                Err(Failure::Stop(e)) if e != TOO_BIG => return Err(e),
                _ => return Ok(None),
            }
        }
        client.send(&mut bytes.as_slice(), bytes.len() as u64, &path, true, &AtomicBool::new(false), &mut |_| {})?;
        Ok(Some(text::stamp(&bytes)))
    })
    .await
}

/// Open a local folder in Explorer. Never opens files: downloads may be hostile.
#[tauri::command]
fn show_folder(path: PathBuf) -> Result<()> {
    if !path.is_dir() {
        return Err("That folder no longer exists.".into());
    }
    let program = if cfg!(windows) { "explorer.exe" } else { "xdg-open" };
    std::process::Command::new(program).arg(path).spawn().map(|_| ()).map_err(|e| e.to_string())
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            // The tests point this at a scratch folder, away from the real list.
            let dir = match std::env::var_os("LL_DATA") {
                Some(d) => PathBuf::from(d),
                None => app.path().app_config_dir()?,
            };
            app.manage(Arc::new(App {
                store: Store::open(dir.join("machines.json"))?,
                next: AtomicU64::new(1),
                sessions: Mutex::default(),
                streams: Mutex::default(),
                transfers: Mutex::default(),
            }));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            machines, rename_machine, remove_machine, probe, connect, connect_saved, disconnect, call, open_shell, open_screen, shell_write,
            shell_resize, screen_input, close_stream, transfer, cancel_transfer, read_text, save_text, show_folder, save_login, logins, forget_login,
            save_snippet, snippets, forget_snippet
        ])
        .run(tauri::generate_context!())
        .expect("LL Controller could not start");
}
