use super::*;
use crate::config::TaskbarMode;
use std::{
    fs,
    io::{self, Write},
    path::PathBuf,
    sync::Mutex,
};
use windows::Win32::{System::Console::*, UI::Shell::*};

// The console handler runs on a Windows-owned thread. Serialize startup and
// restoration, and keep a durable copy for forced process termination.
static SAVED: Mutex<Option<Snapshot>> = Mutex::new(None);
struct Snapshot {
    path: PathBuf,
    state: Option<u32>,
}

fn path() -> io::Result<PathBuf> {
    Ok(
        PathBuf::from(std::env::var_os("APPDATA").ok_or(io::ErrorKind::NotFound)?)
            .join("Frostbar")
            .join("taskbar.restore"),
    )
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

pub fn change(mode:TaskbarMode)->Result<()>{
restore();
if SAVED.lock().unwrap_or_else(|e|e.into_inner()).is_some(){return Err(Error::new(E_FAIL,"Taskbar restore failed"));}
if mode!=TaskbarMode::None{Self::apply(mode).map_err(|e|Error::new(E_FAIL,e.to_string()))?;}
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
        if let Some(old) = original {
            if old & ABS_AUTOHIDE == 0 {
                state(Some(old | ABS_AUTOHIDE));
                if state(None) & ABS_AUTOHIDE == 0 {
                    return Err(io::Error::other("Windows declined taskbar auto-hide"));
                }
            }
        } else {
            trays(false)?;
        }
        Ok(())
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        restore();
        unsafe {
            let _ = SetConsoleCtrlHandler(Some(control), false);
        }
    }
}
