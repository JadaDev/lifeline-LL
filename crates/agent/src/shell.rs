use crate::platform;
use lifeline_proto::*;
use portable_pty::{native_pty_system, PtySize};
use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

type Tx = Arc<Mutex<SecureWriter<TcpStream>>>;

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize { cols: cols.clamp(2, 1000), rows: rows.clamp(1, 1000), pixel_width: 0, pixel_height: 0 }
}

fn pump(mut from: Box<dyn Read + Send>, tx: Tx) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let mut buf = [0u8; 16 * 1024];
        while let Ok(n) = from.read(&mut buf) {
            if n == 0 || tx.lock().unwrap().data(&buf[..n]).is_err() {
                break;
            }
        }
    })
}

pub fn serve(mut rx: SecureReader<TcpStream>, tx: SecureWriter<TcpStream>, shell: &str, cols: u16, rows: u16) -> io::Result<()> {
    let tx = Arc::new(Mutex::new(tx));
    let report = |e: String| tx.lock().unwrap().json(&ShellMessage::Error { message: e });
    if !platform::has_pty() {
        return report("This Windows version has no terminal support (it needs Windows Server 2019 or later). Use Remote control instead.".into());
    }
    let pair = match native_pty_system().openpty(size(cols, rows)) {
        Ok(p) => p,
        Err(e) => return report(e.to_string()),
    };
    let mut child = match pair.slave.spawn_command(platform::shell_command(shell)) {
        Ok(c) => c,
        Err(e) => return report(e.to_string()),
    };
    drop(pair.slave);
    let mut killer = child.clone_killer();
    let reader = pair.master.try_clone_reader().map_err(io::Error::other)?;
    let mut writer = pair.master.take_writer().map_err(io::Error::other)?;
    let master = Arc::new(Mutex::new(Some(pair.master)));

    let output = pump(reader, tx.clone());
    let waiter = {
        let (tx, master) = (tx.clone(), master.clone());
        thread::spawn(move || {
            let code = child.wait().map(|s| s.exit_code()).unwrap_or(1);
            // Let the last output through, then close the terminal, which ends the pump.
            thread::sleep(Duration::from_millis(150));
            drop(master.lock().unwrap().take());
            let _ = output.join();
            let mut tx = tx.lock().unwrap();
            let _ = tx.json(&ShellMessage::Exit { code });
            let _ = tx.get_ref().shutdown(Shutdown::Both);
        })
    };
    loop {
        match rx.next() {
            Ok(Record::Data(d)) => {
                if writer.write_all(&d).and_then(|_| writer.flush()).is_err() {
                    break;
                }
            }
            Ok(r) => {
                if let Ok(ShellMessage::Resize { cols, rows }) = r.parse() {
                    if let Some(m) = master.lock().unwrap().as_ref() {
                        let _ = m.resize(size(cols, rows));
                    }
                }
            }
            Err(_) => break,
        }
    }
    let _ = killer.kill();
    // The pump may be stuck sending to a client that has gone away.
    let _ = rx.get_ref().shutdown(Shutdown::Both);
    let _ = waiter.join();
    Ok(())
}
