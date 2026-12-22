use lifeline_proto::*;
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

const MAX_WALK: usize = 200_000;

fn fail(msg: impl Into<String>) -> io::Error {
    io::Error::other(msg.into())
}

/// Only absolute paths without ".." are accepted, so what is logged is what is touched.
fn absolute(path: &str) -> io::Result<PathBuf> {
    // "C:" alone means "current directory on C:" to Windows.
    let path = if cfg!(windows) && path.len() == 2 && path.ends_with(':') { format!("{path}\\") } else { path.into() };
    let p = PathBuf::from(path);
    if !p.is_absolute() || p.components().any(|c| c == Component::ParentDir) {
        return Err(fail("A full path is required"));
    }
    Ok(p)
}

fn modified(m: &Metadata) -> u64 {
    m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0)
}

#[cfg(windows)]
fn hidden(_: &str, m: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    m.file_attributes() & 0x2 != 0
}

#[cfg(unix)]
fn hidden(name: &str, _: &Metadata) -> bool {
    name.starts_with('.')
}

pub fn list(path: &str) -> io::Result<Listing> {
    let dir = absolute(path)?;
    let mut entries = Vec::new();
    for e in fs::read_dir(&dir)?.flatten() {
        let Ok(own) = e.metadata() else { continue };
        let link = own.file_type().is_symlink();
        let meta = if link { fs::metadata(e.path()).unwrap_or(own) } else { own };
        let name = e.file_name().to_string_lossy().into_owned();
        entries.push(Entry {
            path: e.path().to_string_lossy().into_owned(),
            dir: meta.is_dir(),
            link,
            hidden: hidden(&name, &meta),
            size: if meta.is_dir() { 0 } else { meta.len() },
            modified: modified(&meta),
            name,
        });
    }
    entries.sort_by_cached_key(|e| (!e.dir, e.name.to_lowercase()));
    Ok(Listing {
        path: dir.to_string_lossy().into_owned(),
        parent: dir.parent().map(|p| p.to_string_lossy().into_owned()),
        entries,
    })
}

/// Every regular file below `path`. Links are not followed, so the walk cannot loop or escape.
pub fn walk(path: &str) -> io::Result<WalkReport> {
    let root = absolute(path)?;
    let mut report = WalkReport { files: vec![], skipped: vec![] };
    let mut todo: Vec<(PathBuf, Vec<String>)> = vec![(root.clone(), vec![])];
    while let Some((dir, relative)) = todo.pop() {
        let entries = match fs::read_dir(&dir) {
            Ok(r) => r,
            Err(e) if dir == root => return Err(e),
            Err(e) => {
                report.skipped.push(format!("{}: {e}", dir.display()));
                continue;
            }
        };
        for e in entries.flatten() {
            let Ok(kind) = e.file_type() else { continue };
            let mut rel = relative.clone();
            rel.push(e.file_name().to_string_lossy().into_owned());
            if kind.is_dir() {
                todo.push((e.path(), rel));
            } else if kind.is_file() {
                if report.files.len() >= MAX_WALK {
                    return Err(fail(format!("More than {MAX_WALK} files. Download a smaller folder.")));
                }
                report.files.push(WalkFile {
                    path: e.path().to_string_lossy().into_owned(),
                    relative: rel,
                    size: e.metadata().map(|m| m.len()).unwrap_or(0),
                });
            }
        }
    }
    Ok(report)
}

pub fn make_dir(path: &str) -> io::Result<()> {
    fs::create_dir(absolute(path)?)
}

pub fn rename(from: &str, to: &str) -> io::Result<()> {
    let (from, to) = (absolute(from)?, absolute(to)?);
    protect(&from)?;
    // Changing only the letter case of a name on Windows finds the file itself.
    let same = from.to_string_lossy().to_lowercase() == to.to_string_lossy().to_lowercase();
    if fs::symlink_metadata(&to).is_ok() && !(cfg!(windows) && same) {
        return Err(fail("Something with that name already exists"));
    }
    fs::rename(from, to)
}

pub fn delete(path: &str) -> io::Result<()> {
    let p = absolute(path)?;
    protect(&p)?;
    let meta = fs::symlink_metadata(&p)?;
    if meta.is_dir() {
        fs::remove_dir_all(&p)
    } else {
        // On Windows a link to a folder is removed as a folder.
        fs::remove_file(&p).or_else(|e| if meta.file_type().is_symlink() { fs::remove_dir(&p) } else { Err(e) })
    }
}

/// Refuse to delete or move folders the operating system cannot run without.
fn protect(p: &Path) -> io::Result<()> {
    let parts: Vec<String> = p
        .components()
        .filter_map(|c| match c {
            Component::Normal(n) => Some(n.to_string_lossy().trim_end_matches(['.', ' ']).to_lowercase()),
            _ => None,
        })
        .collect();
    let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
    let critical = if cfg!(windows) {
        match parts.as_slice() {
            [] => true,
            [top] => ["windows", "users", "program files", "program files (x86)", "programdata", "boot", "bootmgr", "progra~1", "progra~2", "progra~3"].contains(top),
            ["windows", sub] => ["system32", "syswow64", "winsxs", "boot", "system32.", "servicing"].contains(sub),
            ["windows", "system32", sub] => ["config", "drivers"].contains(sub),
            _ => false,
        }
    } else {
        match parts.as_slice() {
            [] => true,
            [top] => ["bin", "boot", "dev", "etc", "home", "lib", "lib64", "proc", "root", "run", "sbin", "sys", "usr", "var"].contains(top),
            ["usr", sub] => ["bin", "sbin", "lib", "lib64"].contains(sub),
            _ => false,
        }
    };
    if critical {
        return Err(fail("This is a system folder. Deleting or moving it would break the machine."));
    }
    Ok(())
}

fn open_for_read(path: &Path) -> io::Result<File> {
    let mut o = OpenOptions::new();
    o.read(true);
    #[cfg(windows)]
    {
        // With SeBackupPrivilege this reads files whose permissions shut out administrators.
        use std::os::windows::fs::OpenOptionsExt;
        o.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS);
    }
    #[cfg(unix)]
    {
        // Opening a named pipe would otherwise wait forever for a writer.
        use std::os::unix::fs::OpenOptionsExt;
        o.custom_flags(libc::O_NONBLOCK);
    }
    let f = o.open(path)?;
    if !f.metadata()?.is_file() {
        return Err(fail("Not a regular file"));
    }
    Ok(f)
}

type Rx = SecureReader<TcpStream>;
type Tx = SecureWriter<TcpStream>;

/// Serve file transfers until the client hangs up.
pub fn serve(rx: &mut Rx, tx: &mut Tx, log: &dyn Fn(String, bool)) -> io::Result<()> {
    loop {
        match rx.json::<TransferRequest>()? {
            TransferRequest::Get { path } => {
                let opened = absolute(&path).and_then(|p| open_for_read(&p)).and_then(|f| Ok((f.metadata()?.len(), f)));
                log(format!("Downloaded {path}"), opened.is_ok());
                match opened {
                    Err(e) => tx.json(&TransferReply::Error { message: e.to_string() })?,
                    Ok((size, mut f)) => {
                        tx.json(&TransferReply::Ready { size })?;
                        let mut buf = vec![0u8; CHUNK];
                        let end = loop {
                            match f.read(&mut buf) {
                                Ok(0) => break TransferReply::Done,
                                Ok(n) => tx.data(&buf[..n])?,
                                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                                Err(e) => break TransferReply::Error { message: e.to_string() },
                            }
                        };
                        tx.json(&end)?;
                    }
                }
            }
            TransferRequest::Put { path, size, overwrite } => {
                let result = receive(rx, tx, &path, size, overwrite);
                log(format!("Uploaded {path}"), result.is_ok());
                match result {
                    Ok(()) => tx.json(&TransferReply::Done)?,
                    Err(e) => {
                        let _ = tx.json(&TransferReply::Error { message: e.to_string() });
                        // Data may still be in flight, so this connection cannot be reused.
                        return Ok(());
                    }
                }
            }
        }
    }
}

/// A full system disk can stop a server from working or starting, so uploads leave some room.
/// Small files always go through: replacing a damaged settings file must work on a full disk.
fn fits(size: u64, free: u64, total: u64) -> bool {
    size <= 1 << 20 || size.saturating_add((total / 20).min(1 << 30)) <= free
}

fn receive(rx: &mut Rx, tx: &mut Tx, path: &str, size: u64, overwrite: bool) -> io::Result<()> {
    let target = absolute(path)?;
    if target.is_dir() {
        return Err(fail("A folder with that name already exists"));
    }
    if target.exists() && !overwrite {
        return Err(fail("A file with that name already exists"));
    }
    if let Some((free, total)) = target.parent().and_then(crate::platform::disk_space) {
        if !fits(size, free, total) {
            return Err(fail("There is not enough free space on that disk. Uploads leave some free, so the machine keeps working."));
        }
    }
    let name = target.file_name().ok_or_else(|| fail("A file name is required"))?.to_string_lossy();
    let part = target.with_file_name(format!("{name}.{:08x}.part", rand::random::<u32>()));
    let result = (|| {
        let mut f = OpenOptions::new().write(true).create_new(true).open(&part)?;
        tx.json(&TransferReply::Ready { size })?;
        let mut left = size;
        while left > 0 {
            match rx.next()? {
                Record::Data(d) if d.len() as u64 <= left => {
                    f.write_all(&d)?;
                    left -= d.len() as u64;
                }
                _ => return Err(fail("Upload interrupted")),
            }
        }
        f.sync_all()?;
        drop(f);
        #[cfg(unix)]
        if let Ok(old) = fs::metadata(&target) {
            // A web server's own settings file must not end up belonging to root. The owner goes
            // first, because changing it clears some permissions.
            use std::os::unix::fs::MetadataExt;
            let _ = std::os::unix::fs::chown(&part, Some(old.uid()), Some(old.gid()));
            fs::set_permissions(&part, old.permissions())?;
        }
        crate::platform::replace(&part, &target)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uploads_leave_room() {
        const GB: u64 = 1 << 30;
        assert!(fits(5 * GB, 10 * GB, 100 * GB) && fits(1000, 0, 100 * GB));
        assert!(!fits(10 * GB, 10 * GB, 100 * GB) && !fits(u64::MAX, 10 * GB, 100 * GB));
        let (free, total) = crate::platform::disk_space(&std::env::temp_dir()).unwrap();
        assert!(free > 0 && free <= total);
    }

    #[test]
    fn system_folders_are_protected() {
        let (blocked, allowed): (&[&str], &[&str]) = if cfg!(windows) {
            (&["C:\\", "C:\\Windows", "c:\\WINDOWS\\system32", "C:\\Users", "D:\\", "C:\\Windows."], &["C:\\Users\\bob\\x", "D:\\backup", "C:\\Windows\\Temp\\x"])
        } else {
            (&["/", "/etc", "/usr/lib", "/home"], &["/etc/hosts.bak", "/home/bob", "/opt/x"])
        };
        for p in blocked {
            assert!(protect(Path::new(p)).is_err(), "{p}");
        }
        for p in allowed {
            assert!(protect(Path::new(p)).is_ok(), "{p}");
        }
        assert!(absolute("relative").is_err());
        assert!(absolute(if cfg!(windows) { "C:\\a\\..\\Windows" } else { "/a/../etc" }).is_err());
    }
}
