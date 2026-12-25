use super::*;
use crate::config::DockOptions;
use std::{
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
};
use today::DAYS;
use windows::Win32::UI::Shell::*;

pub const SHELL_DOWNLOAD: u32 = WM_APP + 30;
pub const SHELL_BIN: u32 = WM_APP + 31;
pub const SHELL_STACK: u32 = WM_APP + 32;
pub const DOCK_READY: u32 = WM_APP + 33;
pub const PIN_FOLDER: u32 = WM_APP + 34;
pub const REFRESH_TILES: u32 = WM_APP + 35;
pub const DEBOUNCE: usize = 9;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tile {
    Clock,
    Calendar,
    Downloads(PathBuf),
    Recycle,
    Stack(PathBuf),
}
pub fn known(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let value = PathBuf::from(p.to_hstring().to_os_string());
        CoTaskMemFree(Some(p.0.cast()));
        Some(value)
    }
}

struct Watch(u32);
impl Watch {
    fn register(h: HWND, pidl: *mut Common::ITEMIDLIST, msg: u32) -> Option<Self> {
        unsafe {
            let entry = SHChangeNotifyEntry {
                pidl,
                fRecursive: TRUE,
            };
            let flags = SHCNRF_ShellLevel | SHCNRF_InterruptLevel | SHCNRF_NewDelivery;
            let code = SHChangeNotifyRegister(
                h,
                flags,
                (SHCNE_DISKEVENTS | SHCNE_UPDATEITEM | SHCNE_UPDATEDIR).0 as i32,
                msg,
                1,
                &entry,
            );
            CoTaskMemFree(Some(pidl.cast()));
            (code != 0).then_some(Self(code))
        }
    }
    fn path(h: HWND, p: &Path, msg: u32) -> Option<Self> {
        let mut pidl = std::ptr::null_mut();
        unsafe {
            SHParseDisplayName(&HSTRING::from(p.as_os_str()), None, &mut pidl, 0, None).ok()?;
        }
        Self::register(h, pidl, msg)
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        unsafe {
            let _ = SHChangeNotifyDeregister(self.0);
        }
    }
}

// The Shell owns both PIDLs; consume the new-delivery packet during dispatch.
pub fn acknowledge(w: WPARAM, l: LPARAM) {
    unsafe {
        let mut ids = std::ptr::null_mut();
        let mut kind = 0;
        let lock =
            SHChangeNotification_Lock(HANDLE(w.0 as _), l.0 as _, Some(&mut ids), Some(&mut kind));
        if !lock.is_invalid() {
            let _ = SHChangeNotification_Unlock(lock);
        }
    }
}
thread_local! {static DROPS:std::cell::RefCell<Vec<PathBuf>>=const{std::cell::RefCell::new(Vec::new())};}
pub fn drop_paths(w: WPARAM) {
    unsafe {
        let handle = HDROP(w.0 as _);
        for i in 0..DragQueryFileW(handle, u32::MAX, None).min(32) {
            let len = DragQueryFileW(handle, i, None);
            let mut value = vec![0; len as usize + 1];
            if len > 0 && DragQueryFileW(handle, i, Some(&mut value)) == len {
                let p = PathBuf::from(String::from_utf16_lossy(&value[..len as usize]));
                if p.is_dir() {
                    DROPS.with_borrow_mut(|q| q.push(p));
                }
            }
        }
        DragFinish(handle);
    }
    notify(PIN_FOLDER);
}
pub fn dropped() -> Vec<PathBuf> {
    DROPS.with_borrow_mut(std::mem::take)
}

fn recycle() -> Option<i64> {
    let mut info = SHQUERYRBINFO {
        cbSize: size_of::<SHQUERYRBINFO>() as _,
        ..Default::default()
    };
    unsafe {
        SHQueryRecycleBinW(None, &mut info).ok()?;
    }
    Some(info.i64NumItems)
}
fn entries(path: &Path, limit: usize) -> std::io::Result<(usize, Vec<PathBuf>)> {
    use std::{cmp::Reverse, collections::BinaryHeap, os::windows::fs::MetadataExt};
    let mut newest = BinaryHeap::new();
    let mut count = 0;
    for item in std::fs::read_dir(path)?.flatten() {
        let Ok(m) = item.metadata() else {
            continue;
        };
        if m.file_attributes() & 6 != 0 {
            continue;
        }
        if m.is_file() {
            count += 1;
        }
        if limit == 0 {
            continue;
        }
        newest.push(Reverse((m.last_write_time(), item.path())));
        if newest.len() > limit {
            newest.pop();
        }
    }
    Ok((
        count,
        newest
            .into_sorted_vec()
            .into_iter()
            .map(|Reverse((_, p))| p)
            .collect(),
    ))
}
pub struct FileTile {
    pub path: PathBuf,
    pub image: Option<quicklook::Image>,
}
fn picture(p: &Path) -> Option<quicklook::Image> {
    let ext = p
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "bmp")
        && let Ok(image) = quicklook::decode(p, (144, 144))
    {
        return Some(image);
    }
    unsafe {
        let mut info = SHFILEINFOW::default();
        if SHGetFileInfoW(
            &HSTRING::from(p.as_os_str()),
            Default::default(),
            Some(&mut info),
            size_of::<SHFILEINFOW>() as _,
            SHGFI_ICON | SHGFI_LARGEICON,
        ) == 0
        {
            return None;
        }
        let h = info.hIcon;
        let bitmap = (|| -> Result<_> {
            use windows::Win32::Graphics::Imaging::*;
            let wic: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let b = wic.CreateBitmapFromHICON(h)?;
            let convert = wic.CreateFormatConverter()?;
            convert.Initialize(
                &b,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.,
                WICBitmapPaletteTypeCustom,
            )?;
            let (mut w, mut h) = (0, 0);
            convert.GetSize(&mut w, &mut h)?;
            if w > 256 || h > 256 {
                return Err(Error::new(E_FAIL, "Oversized shell icon"));
            }
            let mut pixels = vec![0; (w * h * 4) as usize];
            convert.CopyPixels(std::ptr::null(), 4 * w, &mut pixels)?;
            Ok(quicklook::Image { w, h, pixels })
        })();
        let _ = DestroyIcon(h);
        bitmap.ok()
    }
}

pub enum Work {
    Downloads(PathBuf),
    Bin,
    Stack(PathBuf, u64),
    Recent(String),
}
pub enum Data {
    Downloads(Option<usize>),
    Bin(Option<i64>),
    Stack(u64, Option<Vec<FileTile>>),
    Recent(String, Vec<PathBuf>),
}
pub struct Dock {
    pub now: SYSTEMTIME,
    pub downloads: Option<PathBuf>,
    pub badge: Option<usize>,
    pub bin: Option<i64>,
    pub pending: u8,
    watchers: Vec<Watch>,
    stack_watch: Option<Watch>,
    tx: Option<mpsc::Sender<Work>>,
    rx: mpsc::Receiver<Data>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Dock {
    pub fn new(bar: HWND, dock: HWND, c: &DockOptions) -> Self {
        let (tx, input) = mpsc::channel();
        let (output, rx) = mpsc::channel();
        let mut state = Self {
            now: unsafe { GetLocalTime() },
            downloads: None,
            badge: None,
            bin: None,
            pending: 0,
            watchers: vec![],
            stack_watch: None,
            tx: None,
            rx,
            thread: None,
        };
        if c.stacks {
            unsafe {
                DragAcceptFiles(dock, true);
            }
        }
        if c.downloads || c.bin || c.stacks || (c.menu && c.recent) {
            state.thread = std::thread::Builder::new()
                .name("Frostbar shell".into())
                .spawn(move || {
                    unsafe {
                        if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_err() {
                            return;
                        }
                    }
                    while let Ok(job) = input.recv() {
                        let reply = match job {
                            Work::Downloads(path) => {
                                Data::Downloads(entries(&path, 0).ok().map(|v| v.0))
                            }
                            Work::Bin => Data::Bin(recycle()),
                            Work::Stack(path, id) => Data::Stack(
                                id,
                                entries(&path, 12).ok().map(|(_, paths)| {
                                    paths
                                        .into_iter()
                                        .map(|path| FileTile {
                                            image: picture(&path),
                                            path,
                                        })
                                        .collect()
                                }),
                            ),
                            Work::Recent(path) => {
                                Data::Recent(path.clone(), app_menu::recent(&path))
                            }
                        };
                        if output.send(reply).is_err() {
                            break;
                        }
                        notify(DOCK_READY);
                    }
                    unsafe {
                        CoUninitialize();
                    }
                })
                .ok();
            state.tx = Some(tx);
        }
        if c.downloads {
            state.downloads = known(&FOLDERID_Downloads);
            if let Some(p) = &state.downloads {
                state.watchers.extend(Watch::path(bar, p, SHELL_DOWNLOAD));
            }
            state.pending |= 1;
        }
        if c.bin {
            if let Ok(pidl) = unsafe { SHGetKnownFolderIDList(&FOLDERID_RecycleBinFolder, 0, None) }
            {
                state.watchers.extend(Watch::register(bar, pidl, SHELL_BIN));
            }
            state.pending |= 2;
        }
        state.flush();
        state
    }
    pub fn request(&self, job: Work) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(job);
        }
    }
    pub fn flush(&mut self) {
        if self.pending & 1 != 0
            && let Some(path) = self.downloads.clone()
        {
            self.request(Work::Downloads(path));
        }
        if self.pending & 2 != 0 {
            self.request(Work::Bin);
        }
        self.pending = 0;
    }
    pub fn watch(&mut self, h: HWND, p: Option<&Path>) {
        self.stack_watch = p.and_then(|path| Watch::path(h, path, SHELL_STACK));
    }
    pub fn receive(&self) -> Option<Data> {
        self.rx.try_recv().ok()
    }
    pub fn append(&self, apps: &mut Vec<apps::App>, cfg: &Config, mut old: Vec<apps::App>) {
        let mut add = |kind: Tile, name: String| {
            let mut a = if let Some(i) = old.iter().position(|a| a.tile.as_ref() == Some(&kind)) {
                old.swap_remove(i)
            } else {
                apps::App::new(format!("::dock::{kind:?}"))
            };
            a.name = name;
            a.tile = Some(kind);
            apps.push(a);
        };
        if cfg.dock.clock {
            add(Tile::Clock, "Clock".into());
        }
        if cfg.dock.calendar {
            add(Tile::Calendar, "Calendar".into());
        }
        if let Some(path) = &self.downloads {
            add(Tile::Downloads(path.clone()), "Downloads".into());
        }
        if cfg.dock.stacks {
            for path in cfg.folders() {
                let p = PathBuf::from(&path);
                if p.is_absolute() && Some(&p) != self.downloads.as_ref() {
                    add(
                        Tile::Stack(p.clone()),
                        p.file_name().unwrap_or_default().to_string_lossy().into(),
                    );
                }
            }
        }
        if cfg.dock.bin {
            add(Tile::Recycle, "Recycle Bin".into());
        }
    }
    pub fn paint(&self, g: &Graphics, a: &apps::App, bottom: f32, kind: &Tile) {
        let s = a.size.x;
        let x = a.center - s * 0.5;
        let y = bottom - s;
        let box_at = |u: f32, v: f32, w: f32, h: f32| rect(x + u * s, y + v * s, w * s, h * s);
        match kind {
            Tile::Clock => {
                g.round(box_at(0., 0., 1., 1.), s * 0.5, [0.98, 0.98, 0.99, 1.]);
                for i in 0..12 {
                    let rad = i as f32 * std::f32::consts::PI / 6.;
                    g.round(
                        box_at(
                            0.48 + 0.416 * rad.sin(),
                            0.48 - 0.416 * rad.cos(),
                            0.04,
                            0.04,
                        ),
                        s * 0.02,
                        [0.12, 0.12, 0.17, 1.],
                    );
                }
                let m = self.now.wMinute as f32;
                for (t, len, w) in [
                    (self.now.wHour as f32 * 5. + m / 12., 0.24, 0.061),
                    (m, 0.365, 0.04),
                ] {
                    let angle = t * std::f32::consts::TAU / 60.;
                    g.stroke(
                        a.center,
                        y + s / 2.,
                        a.center + angle.sin() * len * s,
                        y + s / 2. - angle.cos() * len * s,
                        s * w,
                    );
                }
                g.round(
                    box_at(0.45, 0.45, 0.10, 0.10),
                    s * 0.05,
                    [1., 0.2, 0.11, 1.],
                );
            }
            Tile::Calendar => {
                let day = today::Date {
                    year: self.now.wYear as _,
                    month: self.now.wMonth as _,
                    day: self.now.wDay as _,
                };
                g.round(box_at(0., 0., 1., 1.), 0.22 * s, [1., 0.99, 0.97, 1.]);
                g.round(box_at(0., 0., 1., 0.34), 0.13 * s, [0.94, 0.085, 0.10, 1.]);
                g.label(
                    DAYS[day.weekday()],
                    box_at(0., 0., 1., 0.34),
                    s * 0.22,
                    [1.; 4],
                );
                g.label(
                    &day.day.to_string(),
                    box_at(0., 0.32, 1., 0.65),
                    s * 0.48,
                    [0.08, 0.09, 0.11, 1.],
                );
            }
            _ => {
                let bin = *kind == Tile::Recycle;
                let count = match kind {
                    Tile::Downloads(_) => self.badge,
                    Tile::Recycle => self.bin.map(|i| i.max(0) as usize),
                    _ => None,
                };
                let color = if bin && count.unwrap_or(0) > 0 {
                    [0.18, 0.53, 0.49, 1.]
                } else if bin {
                    [0.36, 0.43, 0.53, 0.95]
                } else {
                    [0.08, 0.47, 0.84, 1.]
                };
                g.round(box_at(0., 0.04, 1., 0.92), 0.21 * s, color);
                let glyph = match kind {
                    Tile::Recycle => "\u{e74d}",
                    Tile::Downloads(_) => "\u{e896}",
                    _ => "\u{e8b7}",
                };
                g.label_icon(glyph, box_at(0., 0., 1., 1.), s * 0.55);
                if bin && count.is_some_and(|n| n > 0) {
                    // Visible paper across the lid distinguishes a full bin even
                    // when the count is compressed to 99+.
                    g.round(box_at(0.33, 0.19, 0.14, 0.12), 0.025 * s, [1., 1., 1., 1.]);
                }
                if let Some(n) = count
                    && n > 0
                {
                    let text = if n > 99 {
                        "99+".to_string()
                    } else {
                        n.to_string()
                    };
                    g.round(
                        box_at(0.54, -0.04, 0.53, 0.4),
                        s * 0.2,
                        [0.94, 0.12, 0.14, 1.],
                    );
                    g.label(&text, box_at(0.54, -0.04, 0.53, 0.4), s * 0.2, [1.; 4]);
                }
            }
        }
    }
}
impl Drop for Dock {
    fn drop(&mut self) {
        self.watchers.clear();
        self.stack_watch = None;
        self.tx.take();
        // Do not block shutdown on a disconnected network share. Dropping
        // the sender ends the receiver as soon as its current OS call returns.
        self.thread.take();
    }
}
pub fn open(p: &Path) {
    unsafe {
        let target = HSTRING::from(p.as_os_str());
        if ShellExecuteW(None, w!("open"), &target, None, None, SW_SHOWNORMAL).0 as usize <= 32 {
            report("Windows could not open this item.");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn folder_contents_are_bounded_and_sorted() {
        let p = std::env::temp_dir().join(format!(
            "Frostbar-sample-{}-{}",
            std::process::id(),
            unsafe { GetLocalTime().wMilliseconds }
        ));
        std::fs::create_dir(&p).unwrap();
        let mut times = Vec::new();
        for i in 0..19u64 {
            let path = p.join(format!("{i}.txt"));
            let file = std::fs::File::create(&path).unwrap();
            let time =
                std::time::UNIX_EPOCH + std::time::Duration::from_secs(i * 3600 + 1600000000);
            file.set_modified(time).unwrap();
            times.push(path);
        }
        let (count, items) = entries(&p, 12).unwrap();
        let badge = entries(&p, 0).unwrap();
        for t in &times {
            std::fs::remove_file(t).unwrap();
        }
        std::fs::remove_dir(&p).unwrap();
        assert_eq!(count, 19);
        assert_eq!(badge, (19, Vec::new()));
        assert_eq!(items, times.into_iter().rev().take(12).collect::<Vec<_>>());
    }
}
