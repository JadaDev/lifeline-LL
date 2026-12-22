//! Fetch a selection of files and folders and write them into one .zip on this computer. The machine
//! needs no room for it, and receivers that are already installed do not have to know about it.

use lifeline_client::proto::{WalkFile, WalkReport};
use lifeline_client::{base_name, safe_name, unique, Failure, Fetcher, Progress, Summary};
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{BufWriter, Seek, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

type Result<T> = std::result::Result<T, String>;

#[derive(serde::Deserialize)]
pub struct Item {
    path: String,
    dir: bool,
    size: u64,
}

pub trait Source {
    fn begin(&mut self, path: &str) -> std::result::Result<u64, Failure>;
    fn copy(&mut self, out: &mut dyn Write, cancel: &AtomicBool, read: &mut dyn FnMut(u64)) -> std::result::Result<(), Failure>;
}

impl Source for Fetcher {
    fn begin(&mut self, path: &str) -> std::result::Result<u64, Failure> {
        Fetcher::begin(self, path)
    }
    fn copy(&mut self, out: &mut dyn Write, cancel: &AtomicBool, read: &mut dyn FnMut(u64)) -> std::result::Result<(), Failure> {
        Fetcher::copy(self, out, cancel, read)
    }
}

/// Everything that goes into the archive, under the names it gets there.
#[derive(Default)]
pub struct Plan {
    folders: Vec<String>,
    files: Vec<(String, WalkFile)>,
    skipped: Vec<String>,
}

pub fn plan(items: Vec<Item>, cancel: &AtomicBool, walk: &mut dyn FnMut(&str) -> Result<WalkReport>) -> Result<Plan> {
    let mut plan = Plan::default();
    let mut taken = HashSet::new();
    for item in items {
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled".into());
        }
        let name = free(&mut taken, safe_name(base_name(&item.path)));
        if !item.dir {
            plan.files.push((name, WalkFile { path: item.path, relative: vec![], size: item.size }));
            continue;
        }
        match walk(&item.path) {
            Ok(report) => {
                plan.skipped.extend(report.skipped);
                for f in report.files {
                    // The machine chooses these names. Cleaned, none can point outside the
                    // folder the archive is unpacked into.
                    let inner: Vec<String> = f.relative.iter().map(|c| safe_name(c)).collect();
                    plan.files.push((free(&mut taken, format!("{name}/{}", inner.join("/"))), f));
                }
                plan.folders.push(name);
            }
            Err(e) => plan.skipped.push(format!("{}: {e}", item.path)),
        }
    }
    Ok(plan)
}

/// `name`, or "name (2).ext" when the archive already has it. Windows unpacks "A" over "a".
fn free(taken: &mut HashSet<String>, name: String) -> String {
    if taken.insert(name.to_lowercase()) {
        return name;
    }
    let base = name.rfind('/').map_or(0, |i| i + 1);
    let dot = name[base..].rfind('.').filter(|i| *i > 0).map_or(name.len(), |i| base + i);
    (2..).map(|n| format!("{} ({n}){}", &name[..dot], &name[dot..])).find(|n| taken.insert(n.to_lowercase())).unwrap()
}

pub fn write(plan: Plan, to: &Path, source: &mut dyn Source, cancel: &AtomicBool, progress: &mut dyn FnMut(Progress)) -> Result<Summary> {
    let mut part = to.as_os_str().to_owned();
    part.push(".part");
    // Never write over something of the user's that happens to have this name.
    let part = unique(Path::new(&part));
    let result = fill(plan, &part, source, cancel, progress).and_then(|s| fs::rename(&part, to).map(|_| s).map_err(|e| format!("{}: {e}", to.display())));
    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result
}

fn fill(plan: Plan, part: &Path, source: &mut dyn Source, cancel: &AtomicBool, progress: &mut dyn FnMut(Progress)) -> Result<Summary> {
    let Plan { folders, files, mut skipped } = plan;
    let text = |e: zip::result::ZipError| e.to_string();
    let out = File::create(part).map_err(|e| format!("{}: {e}", part.display()))?;
    let mut zip = ZipWriter::new(BufWriter::with_capacity(1 << 20, out));
    let options = SimpleFileOptions::default().last_modified_time(now());
    // Keeps chosen folders that turn out to be empty.
    for f in &folders {
        zip.add_directory(f.as_str(), options).map_err(text)?;
    }
    let total = files.iter().map(|(_, f)| f.size).sum();
    let (mut done, mut saved) = (0u64, 0usize);
    let count = files.len();
    for (i, (name, f)) in files.iter().enumerate() {
        let size = match source.begin(&f.path) {
            Ok(size) => size,
            Err(Failure::File(e)) => {
                skipped.push(format!("{}: {e}", f.path));
                continue;
            }
            Err(e) => return Err(e.into()),
        };
        // Entries over 4 GB need a longer header, decided up front. A log may still be growing.
        zip.start_file(name.as_str(), options.large_file(size >= 1 << 31)).map_err(text)?;
        let copied = source.copy(&mut zip, cancel, &mut |n| {
            done += n;
            progress(Progress { done, total, file: i + 1, files: count });
        });
        match copied {
            Ok(()) => saved += 1,
            Err(Failure::File(e)) => {
                // Half a file would look like a whole one to whoever unpacks this.
                zip.abort_file().map_err(text)?;
                skipped.push(format!("{}: {e}", f.path));
            }
            Err(e) => return Err(e.into()),
        }
    }
    if saved == 0 && !skipped.is_empty() {
        return Err(format!("Nothing could be read. {}", skipped[0]));
    }
    let disk = |e: std::io::Error| e.to_string();
    let mut out = zip.finish().map_err(text)?;
    // An entry given up at the end leaves bytes behind that do not belong to the archive.
    let end = out.stream_position().map_err(disk)?;
    let out = out.into_inner().map_err(|e| e.to_string())?;
    out.set_len(end).map_err(disk)?;
    out.sync_all().map_err(disk)?;
    Ok(Summary { files: saved, bytes: done, skipped })
}

/// Zip files hold local time.
#[cfg(windows)]
fn now() -> zip::DateTime {
    let t = unsafe {
        let mut t = std::mem::zeroed();
        windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t);
        t
    };
    zip::DateTime::from_date_and_time(t.wYear, t.wMonth as u8, t.wDay as u8, t.wHour as u8, t.wMinute as u8, t.wSecond as u8).unwrap_or_default()
}

#[cfg(not(windows))]
fn now() -> zip::DateTime {
    zip::DateTime::default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    /// Serves "/a/b" with its own path as content. Paths with "locked" do not open, "broken" ones stop halfway.
    struct Fake(String);

    impl Source for Fake {
        fn begin(&mut self, path: &str) -> std::result::Result<u64, Failure> {
            self.0 = path.into();
            if path.contains("locked") { Err(Failure::File("denied".into())) } else { Ok(path.len() as u64) }
        }
        fn copy(&mut self, out: &mut dyn Write, cancel: &AtomicBool, read: &mut dyn FnMut(u64)) -> std::result::Result<(), Failure> {
            if cancel.load(Ordering::Relaxed) {
                return Err(Failure::Stop("Cancelled".into()));
            }
            if self.0.contains("broken") {
                out.write_all(&[7; 100_000]).unwrap();
                return Err(Failure::File("read error".into()));
            }
            out.write_all(self.0.as_bytes()).unwrap();
            read(self.0.len() as u64);
            Ok(())
        }
    }

    fn item(path: &str, dir: bool) -> Item {
        Item { path: path.into(), dir, size: path.len() as u64 }
    }

    fn walk(path: &str) -> Result<WalkReport> {
        let names: &[&[&str]] = match path {
            "/srv/site" => &[&["index.php"], &["css", "a.css"], &["css", "locked.css"], &["..", "..", "evil"], &["z-broken"]],
            "/srv/empty" => &[],
            _ => return Err("Access is denied.".into()),
        };
        let files = names.iter().map(|r| WalkFile { path: format!("{path}/{}", r.join("/")), relative: r.iter().map(|s| s.to_string()).collect(), size: 5 }).collect();
        Ok(WalkReport { files, skipped: vec![] })
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("lifeline-zip-{name}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn files_and_folders_go_into_one_archive() {
        let dir = scratch("mixed");
        let to = dir.join("out.zip");
        fs::write(&to, "an older archive, which the save dialog asked about").unwrap();
        fs::write(dir.join("out.zip.part"), "not ours").unwrap();
        let go = AtomicBool::new(false);
        let items = vec![item("/srv/readme.md", false), item("/srv/README.md", false), item("/srv/site", true), item("/srv/empty", true), item("/srv/secret", true)];
        let plan = plan(items, &go, &mut walk).unwrap();
        let mut last = 0;
        let s = write(plan, &to, &mut Fake(String::new()), &go, &mut |p| last = p.done).unwrap();
        assert_eq!((s.files, s.skipped.len()), (5, 3), "{:?}", s.skipped);
        assert_eq!(s.bytes, last);

        let mut z = zip::ZipArchive::new(File::open(&to).unwrap()).unwrap();
        let mut names: Vec<String> = z.file_names().map(|n| n.unwrap().into_owned()).collect();
        names.sort();
        assert_eq!(names, ["README (2).md", "empty/", "readme.md", "site/", "site/_/_/evil", "site/css/a.css", "site/index.php"]);
        let mut text = String::new();
        z.by_name("site/css/a.css").unwrap().read_to_string(&mut text).unwrap();
        assert_eq!(text, "/srv/site/css/a.css");
        assert_eq!(fs::read_to_string(dir.join("out.zip.part")).unwrap(), "not ours");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_failed_archive_leaves_nothing_behind() {
        let dir = scratch("failed");
        let to = dir.join("out.zip");
        fs::write(&to, "old").unwrap();
        let (go, stop) = (AtomicBool::new(false), AtomicBool::new(true));
        let one = |p: &str| plan(vec![item(p, false)], &go, &mut walk).unwrap();
        assert_eq!(write(one("/a"), &to, &mut Fake(String::new()), &stop, &mut |_| {}).unwrap_err(), "Cancelled");
        assert!(write(one("/locked"), &to, &mut Fake(String::new()), &go, &mut |_| {}).unwrap_err().contains("denied"));
        assert!(plan(vec![item("/a", false)], &stop, &mut walk).is_err());
        assert_eq!(fs::read_to_string(&to).unwrap(), "old");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(dir).unwrap();
    }
}
