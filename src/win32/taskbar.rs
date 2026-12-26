use super::*;
use crate::config::TaskbarMode;
use std::{
    ffi::OsString,
    fs,
    io::{self, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command},
    sync::Mutex,
};
use windows::Win32::{
    System::{Console::*, Threading::*},
    UI::Shell::*,
};

pub const TRAY_MSG: u32 = WM_APP + 57;
const TRAY_ID: u32 = 1;

// The console handler runs on a Windows-owned thread. Serialize startup and
// restoration, and keep a durable copy for forced process termination.
static SAVED: Mutex<Option<Snapshot>> = Mutex::new(None);
static WATCHDOG: Mutex<Option<Watchdog>> = Mutex::new(None);

struct Snapshot {
    path: PathBuf,
    state: Option<u32>,
}

struct Watchdog {
    child: Child,
    event: isize,
    sentinel: PathBuf,
}

impl Watchdog {
    fn signal_clean(&self) {
        let _ = write_sentinel(&self.sentinel);
        if self.event != 0 {
            unsafe {
                let _ = SetEvent(HANDLE(self.event as _));
            }
        }
    }

    fn stop(mut self) {
        self.signal_clean();
        let _ = self.child.wait();
        if self.event != 0 {
            unsafe {
                let _ = CloseHandle(HANDLE(self.event as _));
            }
        }
        let _ = fs::remove_file(&self.sentinel);
    }
}

fn appdata_dir() -> io::Result<PathBuf> {
    Ok(PathBuf::from(
        std::env::var_os("APPDATA").ok_or(io::ErrorKind::NotFound)?,
    )
    .join("Frostbar"))
}

fn path() -> io::Result<PathBuf> {
    Ok(appdata_dir()?.join("taskbar.restore"))
}

fn sentinel_path(parent_pid: u32) -> io::Result<PathBuf> {
    Ok(appdata_dir()?.join(format!("watchdog-{parent_pid}.clean")))
}

fn event_name(parent_pid: u32) -> HSTRING {
    HSTRING::from(format!("Local\\Frostbar.WatchdogExit.{parent_pid}"))
}

fn write_sentinel(p: &Path) -> io::Result<()> {
    if let Some(dir) = p.parent() {
        let _ = fs::create_dir_all(dir);
    }
    fs::write(p, b"clean")
}

fn spawn_watchdog(saved_value: &str) {
    let pid = std::process::id();
    let Ok(exe) = std::env::current_exe() else {
        crate::log::warn("Watchdog skipped: could not resolve current executable");
        return;
    };
    let Ok(sentinel) = sentinel_path(pid) else {
        crate::log::warn("Watchdog skipped: APPDATA unavailable");
        return;
    };
    let _ = fs::remove_file(&sentinel);

    let event = unsafe {
        match CreateEventW(None, true, false, &event_name(pid)) {
            Ok(h) => {
                let _ = ResetEvent(h);
                h.0 as isize
            }
            Err(_) => 0,
        }
    };

    match Command::new(exe)
        .args([
            "--watchdog",
            &pid.to_string(),
            "--saved-state",
            saved_value,
        ])
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn()
    {
        Ok(child) => {
            crate::log::info(&format!(
                "Watchdog spawned (watchdog_pid={}, parent_pid={pid}, saved_state={saved_value})",
                child.id()
            ));
            let old = WATCHDOG
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .replace(Watchdog {
                    child,
                    event,
                    sentinel,
                });
            if let Some(prev) = old {
                prev.stop();
            }
        }
        Err(e) => {
            if event != 0 {
                unsafe {
                    let _ = CloseHandle(HANDLE(event as _));
                }
            }
            crate::log::warn(&format!("Failed to spawn taskbar watchdog: {e}"));
        }
    }
}

pub fn signal_watchdog_clean() {
    let guard = WATCHDOG.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(w) = guard.as_ref() {
        w.signal_clean();
    } else if let Ok(sentinel) = sentinel_path(std::process::id()) {
        let _ = write_sentinel(&sentinel);
    }
}

fn stop_watchdog() {
    let prev = WATCHDOG.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(w) = prev {
        w.stop();
    }
}

pub fn parse_watchdog_args(args: &[OsString]) -> Option<(u32, String)> {
    let mut pid: Option<u32> = None;
    let mut saved: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--watchdog" {
            pid = args.get(i + 1).and_then(|v| v.to_str()?.parse::<u32>().ok());
            i += 2;
        } else if args[i] == "--saved-state" {
            saved = args
                .get(i + 1)
                .and_then(|v| v.to_str().map(str::to_owned));
            i += 2;
        } else {
            i += 1;
        }
    }
    Some((pid?, saved?))
}

pub fn run_watchdog(parent_pid: u32, saved_state: &str) -> io::Result<()> {
    let sentinel = sentinel_path(parent_pid)?;
    let parsed_state = if saved_state == "hide" {
        None
    } else {
        Some(saved_state.parse::<u32>().map_err(|_| {
            io::Error::new(io::ErrorKind::InvalidData, "Invalid --saved-state value")
        })?)
    };

    unsafe {
        if let Ok(parent) = OpenProcess(PROCESS_SYNCHRONIZE, false, parent_pid) {
            let exit_event =
                OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, false, &event_name(parent_pid)).ok();
            let reason = if let Some(ev) = exit_event {
                let handles = [parent, ev];
                let r = WaitForMultipleObjects(&handles, false, INFINITE);
                let _ = CloseHandle(ev);
                r
            } else {
                WaitForSingleObject(parent, INFINITE)
            };
            let _ = CloseHandle(parent);
            if reason.0 == WAIT_OBJECT_0.0 + 1 {
                let _ = fs::remove_file(&sentinel);
                crate::log::info(&format!(
                    "Watchdog exiting cleanly for parent_pid={parent_pid}"
                ));
                return Ok(());
            }
        }
    }

    if sentinel.exists() {
        let _ = fs::remove_file(&sentinel);
        crate::log::info(&format!(
            "Watchdog saw clean-exit sentinel for parent_pid={parent_pid}; skipping restore"
        ));
        return Ok(());
    }

    crate::log::warn(&format!(
        "Watchdog detected unexpected exit of parent_pid={parent_pid}; restoring taskbar (saved_state={saved_state})"
    ));
    let _ = trays(true);
    if let Some(old) = parsed_state {
        if state(None) != old {
            state(Some(old));
        }
    }
    if let Ok(p) = path() {
        match fs::remove_file(p) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            other => {
                let _ = other;
            }
        }
    }
    Ok(())
}

fn state(value: Option<u32>) -> u32 {
    let mut data = APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as _,
        lParam: LPARAM(value.unwrap_or_default() as _),
        ..Default::default()
    };
    unsafe {
        SHAppBarMessage(
            if value.is_some() {
                ABM_SETSTATE
            } else {
                ABM_GETSTATE
            },
            &mut data,
        ) as u32
    }
}

fn trays(show: bool) -> io::Result<()> {
    let mut failed = false;
    unsafe {
        for class in [w!("Shell_TrayWnd"), w!("Shell_SecondaryTrayWnd")] {
            let mut last = None;
            while let Ok(h) = FindWindowExW(None, last, class, None) {
                if last == Some(h) {
                    break;
                }
                last = Some(h);
                let _ = ShowWindow(h, if show { SW_SHOW } else { SW_HIDE });
                if IsWindowVisible(h).as_bool() != show {
                    failed = true;
                }
            }
        }
    }
    if failed {
        Err(io::Error::other("Could not change taskbar visibility"))
    } else {
        Ok(())
    }
}

impl Snapshot {
    fn restore(&self, recovery: bool) -> io::Result<()> {
        if recovery || self.state.is_none() {
            trays(true)?;
        }
        if let Some(old) = self.state {
            if state(None) != old {
                state(Some(old));
                if state(None) != old {
                    return Err(io::Error::other(
                        "Windows did not restore the saved taskbar state",
                    ));
                }
            }
        }
        match fs::remove_file(&self.path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            other => other,
        }
    }
}

pub fn recover() -> io::Result<()> {
    let path = path()?;
    let state = match fs::read_to_string(&path) {
        Ok(record) if record == "hide" => None,
        Ok(record) => Some(record.parse::<u32>().map_err(|_| {
            io::Error::new(io::ErrorKind::InvalidData, "Invalid taskbar recovery file")
        })?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return trays(true),
        Err(e) => return Err(e),
    };
    Snapshot { path, state }.restore(true)
}

pub fn restore() {
    let mut saved = SAVED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(snapshot) = saved.as_ref()
        && snapshot.restore(false).is_ok()
    {
        *saved = None;
        signal_watchdog_clean();
    }
}

pub fn reapply(mode: TaskbarMode) {
    match mode {
        TaskbarMode::None => {}
        TaskbarMode::Hide => {
            if let Err(e) = trays(false) {
                crate::log::warn(&format!("Taskbar reapply (hide) failed: {e}"));
            }
        }
        TaskbarMode::Autohide => {
            let current = state(None);
            if current & ABS_AUTOHIDE == 0 {
                state(Some(current | ABS_AUTOHIDE));
                if state(None) & ABS_AUTOHIDE == 0 {
                    crate::log::warn("Taskbar reapply (autohide) declined by Windows");
                }
            }
        }
    }
}

unsafe extern "system" fn control(event: u32) -> BOOL {
    match event {
        CTRL_C_EVENT | CTRL_BREAK_EVENT | CTRL_CLOSE_EVENT | CTRL_LOGOFF_EVENT
        | CTRL_SHUTDOWN_EVENT => {
            restore();
            notify(WM_CLOSE);
            TRUE
        }
        _ => FALSE,
    }
}

pub struct Guard;
impl Guard {
    pub fn install(mode: TaskbarMode) -> Result<Self> {
        unsafe {
            // GUI subsystem binaries normally start detached. Attaching resets
            // the handler table, so install our handler after AttachConsole.
            if AttachConsole(ATTACH_PARENT_PROCESS).is_ok()
                || GetConsoleProcessList(&mut [0u32; 1]) != 0
            {
                SetConsoleCtrlHandler(None, false)?;
                SetConsoleCtrlHandler(Some(control), true)?;
            }
        }
        let guard = Self;
        if mode != TaskbarMode::None {
            Self::apply(mode).map_err(|e| Error::new(E_FAIL, format!("Taskbar: {e}")))?;
        }
        Ok(guard)
    }

    pub fn change(mode: TaskbarMode) -> Result<()> {
        restore();
        stop_watchdog();
        if SAVED.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
            return Err(Error::new(E_FAIL, "Taskbar restore failed"));
        }
        if mode != TaskbarMode::None {
            Self::apply(mode).map_err(|e| Error::new(E_FAIL, e.to_string()))?;
        }
        Ok(())
    }
    fn apply(mode: TaskbarMode) -> io::Result<()> {
        let mut saved = SAVED.lock().unwrap_or_else(|e| e.into_inner());
        let path = path()?;
        if unsafe { FindWindowW(w!("Shell_TrayWnd"), None) }.is_err() {
            return Err(io::Error::other("Windows taskbar not found"));
        }
        let original = (mode == TaskbarMode::Autohide).then(|| state(None));
        let mut record=fs::File::create_new(&path).map_err(|e|{
            if e.kind()==io::ErrorKind::AlreadyExists{
                io::Error::other("A taskbar snapshot exists. Quit the running instance or run frostbar.exe --restore-taskbar first.")
            }else{e}
        })?;
        let value = original.map_or_else(|| "hide".to_string(), |v| v.to_string());
        if let Err(e) = record
            .write_all(value.as_bytes())
            .and_then(|_| record.sync_all())
        {
            drop(record);
            let _ = fs::remove_file(path);
            return Err(e);
        }
        drop(record);
        *saved = Some(Snapshot {
            path,
            state: original,
        });
        let applied = if let Some(old) = original {
            if old & ABS_AUTOHIDE == 0 {
                state(Some(old | ABS_AUTOHIDE));
                if state(None) & ABS_AUTOHIDE == 0 {
                    Err(io::Error::other("Windows declined taskbar auto-hide"))
                } else {
                    Ok(())
                }
            } else {
                Ok(())
            }
        } else {
            trays(false)
        };
        if let Err(e) = applied {
            if let Some(snapshot) = saved.take() {
                let _ = snapshot.restore(false);
            }
            return Err(e);
        }
        drop(saved);
        spawn_watchdog(&value);
        Ok(())
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        restore();
        stop_watchdog();
        unsafe {
            let _ = SetConsoleCtrlHandler(Some(control), false);
        }
    }
}

pub enum TrayAction {
    None,
    RestoreAndQuit,
    Show,
    Settings,
    Quit,
}

pub struct Tray {
    hwnd: HWND,
    added: bool,
}

impl Tray {
    pub fn new(hwnd: HWND) -> Self {
        let mut tray = Self { hwnd, added: false };
        tray.add();
        tray
    }

    fn data(&self) -> NOTIFYICONDATAW {
        let tip = "Frostbar — Right-click for recovery";
        let mut sz_tip = [0u16; 128];
        for (dst, src) in sz_tip.iter_mut().zip(tip.encode_utf16()) {
            *dst = src;
        }
        let h_icon = unsafe { LoadIconW(None, IDI_APPLICATION).unwrap_or_default() };
        NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: TRAY_ID,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: TRAY_MSG,
            hIcon: h_icon,
            szTip: sz_tip,
            ..Default::default()
        }
    }

    fn add(&mut self) {
        let data = self.data();
        let ok = unsafe { Shell_NotifyIconW(NIM_ADD, &data).as_bool() };
        self.added = ok;
        if !ok {
            crate::log::warn("Could not register recovery tray icon");
        }
    }

    pub fn restore(&mut self) {
        self.add();
    }

    pub fn menu(&self, settings_enabled: bool) -> TrayAction {
        unsafe {
            let Ok(menu) = CreatePopupMenu() else {
                return TrayAction::None;
            };
            let _ = AppendMenuW(menu, MF_STRING, 1, w!("Restore Windows Taskbar && Quit"));
            let _ = AppendMenuW(menu, MF_STRING, 2, w!("Show Bar && Dock"));
            if settings_enabled {
                let _ = AppendMenuW(menu, MF_STRING, 3, w!("Settings…"));
            }
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, 4, w!("Quit"));

            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = SetForegroundWindow(self.hwnd);
            let cmd = TrackPopupMenu(
                menu,
                TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
                pt.x,
                pt.y,
                None,
                self.hwnd,
                None,
            );
            let _ = PostMessageW(Some(self.hwnd), WM_NULL, WPARAM(0), LPARAM(0));
            let _ = DestroyMenu(menu);

            match cmd.0 {
                1 => TrayAction::RestoreAndQuit,
                2 => TrayAction::Show,
                3 => TrayAction::Settings,
                4 => TrayAction::Quit,
                _ => TrayAction::None,
            }
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        if self.added {
            let data = self.data();
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &data);
            }
            self.added = false;
        }
    }
}
