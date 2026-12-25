use super::quicklook::Content;
use super::*;
use std::{
    fs,
    io::{Read, Seek},
    os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{SystemTime, UNIX_EPOCH},
};
use windows::Win32::System::Threading::*;

pub enum Task {
    Catalog,
    Files(String),
    Rate(f64, String, String),
    Look(PathBuf, (u32, u32)),
    Cancel,
}
pub enum Reply {
    Files(Vec<PathBuf>),
    Rate(String),
    Look(Content),
}
type Request = (u64, Task);
struct Queue {
    event: OwnedHandle,
    catalog: std::sync::OnceLock<Vec<(String, PathBuf)>>,
    response: Mutex<Option<(u64, Reply)>>,
}
impl Queue {
    fn signal(&self) -> HANDLE {
        HANDLE(self.event.as_raw_handle())
    }
    fn execute(&self, cmd: &mut Command) -> Option<String> {
        // No command interpreter. Wait for exit or immediate query cancellation.
        // ES can return long Unicode paths that exceed the pipe's kernel
        // buffer. Redirect to a private, delete-on-close handle so we can
        // wait on the process and the cancellation event without a reader.
        use std::os::windows::fs::OpenOptionsExt;
        static SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let id = SERIAL.fetch_add(1, Ordering::Relaxed);
        let tmp = std::env::temp_dir().join(format!("Frostbar-{}-{id}.tmp", std::process::id()));
        let mut stdout = fs::OpenOptions::new()
            .create_new(true)
            .read(true)
            .write(true)
            .custom_flags(windows::Win32::Storage::FileSystem::FILE_FLAG_DELETE_ON_CLOSE.0)
            .open(tmp)
            .ok()?;
        let mut child = cmd
            .creation_flags(CREATE_NO_WINDOW.0)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .stdout(Stdio::from(stdout.try_clone().ok()?))
            .spawn()
            .ok()?;
        let done = unsafe {
            WaitForMultipleObjects(&[self.signal(), HANDLE(child.as_raw_handle())], false, 6000)
        };
        if done.0 != WAIT_OBJECT_0.0 + 1 {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        if !child.wait().ok()?.success() {
            return None;
        }
        let mut buf = Vec::new();
        stdout.rewind().ok()?;
        stdout.take(65536).read_to_end(&mut buf).ok()?;
        Some(
            String::from_utf8_lossy(&buf)
                .trim_start_matches('\u{feff}')
                .trim()
                .to_owned(),
        )
    }
}

pub struct Worker {
    tx: Option<mpsc::Sender<Request>>,
    queue: Arc<Queue>,
    thread: Option<thread::JoinHandle<()>>,
    seq: u64,
}
impl Worker {
    pub fn new(es: Option<PathBuf>) -> Result<Self> {
        let event =
            unsafe { OwnedHandle::from_raw_handle(CreateEventW(None, true, false, None)?.0) };
        let queue = Arc::new(Queue {
            event,
            catalog: Default::default(),
            response: Mutex::new(None),
        });
        let q = queue.clone();
        let (tx, rx) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("Frostbar search".into())
            .spawn(move || {
                unsafe {
                    if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
                        return;
                    }
                }

                while let Ok(mut job) = rx.recv() {
                    let guard = q.response.lock().unwrap();
                    while let Ok(next) = rx.try_recv() {
                        job = next;
                    }
                    // Reset atomically with respect to a producer replacing the query.
                    unsafe {
                        let _ = ResetEvent(q.signal());
                    }
                    drop(guard);
                    let (id, task) = job;
                    if q.catalog.get().is_none() && !matches!(task, Task::Cancel) {
                        let _ = q.catalog.set(apps());
                        notify(SEARCH_READY);
                    }
                    let response = match task {
                        Task::Cancel => continue,
                        Task::Catalog => continue,
                        Task::Look(path, limit) => Reply::Look(Content::read(path, limit)),
                        Task::Files(ref query) => {
                            if unsafe { WaitForSingleObject(q.signal(), 110) } != WAIT_TIMEOUT {
                                continue;
                            }
                            let cli = es.as_deref().unwrap_or(Path::new("es.exe"));
                            let results = files(&q, cli, query);
                            Reply::Files(results)
                        }
                        Task::Rate(amount, base, quote) => {
                            if unsafe { WaitForSingleObject(q.signal(), 450) } != WAIT_TIMEOUT {
                                continue;
                            }
                            Reply::Rate(rate(&q, amount, &base, &quote))
                        }
                    };
                    let mut out = q.response.lock().unwrap();
                    if unsafe { WaitForSingleObject(q.signal(), 0) } == WAIT_TIMEOUT {
                        *out = Some((id, response));
                        notify(SEARCH_READY);
                    }
                }
                unsafe {
                    CoUninitialize();
                }
            })
            .map_err(|e| Error::new(E_FAIL, e.to_string()))?;
        Ok(Self {
            tx: Some(tx),
            queue,
            thread: Some(thread),
            seq: 0,
        })
    }
    pub fn submit(&mut self, t: Task) {
        self.seq += 1;
        let mut output = self.queue.response.lock().unwrap();
        output.take();
        let _ = self.tx.as_ref().unwrap().send((self.seq, t));
        unsafe {
            let _ = SetEvent(self.queue.signal());
        }
    }
    pub fn catalog(&self) -> &[(String, PathBuf)] {
        self.queue.catalog.get().map_or(&[], Vec::as_slice)
    }
    pub fn receive(&self) -> Option<Reply> {
        self.queue
            .response
            .lock()
            .unwrap()
            .take()
            .filter(|(id, _)| *id == self.seq)
            .map(|(_, r)| r)
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        {
            let _guard = self
                .queue
                .response
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            self.tx.take();
            unsafe {
                let _ = SetEvent(self.queue.signal());
            }
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn apps() -> Vec<(String, PathBuf)> {
    let mut items = Vec::new();
    let mut pending = Vec::new();
    for key in ["APPDATA", "PROGRAMDATA"] {
        if let Some(root) = std::env::var_os(key) {
            pending.push(PathBuf::from(root).join(r"Microsoft\Windows\Start Menu\Programs"));
        }
    }
    while let Some(dir) = pending.pop() {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() && !kind.is_symlink() {
                pending.push(path);
            } else if kind.is_file()
                && path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
            {
                let name = path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                items.push((name, path));
            }
        }
    }
    items.sort_by_cached_key(|(s, _)| s.to_lowercase());
    items.dedup_by(|a, b| a.0.eq_ignore_ascii_case(&b.0));
    items
}

fn files(q: &Queue, cli: &Path, query: &str) -> Vec<PathBuf> {
    // Explicit local paths also work when Everything is absent. Even the
    // metadata check stays on the worker, never in the input handler.
    let direct = Path::new(query.trim_matches('"'));
    if let Some(std::path::Component::Prefix(prefix)) = direct.components().next()
        && matches!(
            prefix.kind(),
            std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)
        )
        && direct.is_absolute()
        && direct.is_file()
    {
        return vec![direct.to_owned()];
    }
    if cli
        .file_name()
        .is_none_or(|s| !s.eq_ignore_ascii_case("es.exe"))
        || (!cli.is_absolute() && cli != Path::new("es.exe"))
    {
        return vec![];
    }
    // Pass only literal search terms, never ES output/administration switches.
    let words: Vec<_> = query
        .split_whitespace()
        .filter(|s| !s.starts_with(['-', '/', '@']) && !s.contains(['"', ':', '|', '<', '>']))
        .collect();
    if words.is_empty() {
        return vec![];
    }
    let Some(exe) = (if cli.is_absolute() {
        Some(cli.to_owned())
    } else {
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .filter(|p| p.is_absolute())
            .map(|p| p.join("es.exe"))
            .find(|p| p.is_file())
    }) else {
        return vec![];
    };
    let out = q
        .execute(
            Command::new(exe)
                .args(["-n", "8", "-timeout", "2200", "/a-d"])
                .arg(words.join(" ")),
        )
        .unwrap_or_default();
    out.lines()
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .take(8)
        .collect()
}

fn rate(q: &Queue, amount: f64, base: &str, quote: &str) -> String {
    if base == quote {
        return format!("{amount} {quote}");
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let path = PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default())
        .join("Frostbar")
        .join(format!("rate-{base}-{quote}.txt"));
    let cached = fs::read_to_string(&path)
        .ok()
        .and_then(|s| {
            let (stamp, value) = s.split_once(' ')?;
            Some((stamp.parse::<u64>().ok()?, value.parse::<f64>().ok()?))
        })
        .filter(|(_, r)| r.is_finite() && *r > 0.);
    let format_rate = |r: f64, label: &str| format!("{:.4} {quote}    {label}", amount * r);
    if let Some((stamp, r)) = cached
        && now.saturating_sub(stamp) < 21600
    {
        return format_rate(r, "Cached rate");
    }
    let endpoint = format!("https://api.frankfurter.dev/v2/rate/{base}/{quote}");
    let curl = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_default())
        .join(r"System32\curl.exe");
    if let Some(json) = q.execute(Command::new(curl).args([
        "--disable",
        "--fail",
        "--silent",
        "--max-time",
        "5",
        "--max-filesize",
        "2048",
        &endpoint,
    ])) && let Some((_, value)) = json.split_once("\"rate\"")
        && let Some(rate) = value
            .trim()
            .strip_prefix(':')
            .and_then(|v| v.split([',', '}']).next())
            .and_then(|v| v.trim().parse::<f64>().ok())
            .filter(|r| r.is_finite() && *r > 0.)
    {
        let _ = fs::write(path, format!("{now} {rate}"));
        return format_rate(rate, "Frankfurter");
    }
    cached.map_or_else(
        || "Exchange rate unavailable offline".into(),
        |(_, r)| format_rate(r, "Offline • saved rate"),
    )
}
