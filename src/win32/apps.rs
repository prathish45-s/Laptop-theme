use super::*;
use crate::anim::{Bounce, Spring};
use std::path::Path;
use windows::Win32::{
    System::Threading::*,
    UI::{Accessibility::*, Shell::*},
};

pub struct App {
    pub tile: Option<dock_items::Tile>,
    pub path: String,
    pub name: String,
    pub windows: Vec<HWND>,
    pub size: Spring,
    pub bounce: Bounce,
    pub center: f32,
}
impl App {
    pub fn new(path: String) -> Self {
        let name = Path::new(&path)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        Self {
            tile: None,
            path,
            name,
            windows: vec![],
            size: Spring::default(),
            bounce: Bounce::default(),
            center: 0.,
        }
    }
    pub fn launch(&mut self, opts: Option<&str>) {
        unsafe {
            let file = HSTRING::from(&self.path);
            let args = opts.map(HSTRING::from);
            if ShellExecuteW(
                None,
                w!("open"),
                &file,
                args.as_ref().map_or(PCWSTR::null(), |s| PCWSTR(s.as_ptr())),
                None,
                SW_SHOWNORMAL,
            )
            .0 as usize
                > 32
            {
                self.bounce.launch();
            }
        }
    }
}

pub fn image(pid: u32) -> Option<String> {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok =
            QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(p);
        ok.ok()?;
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}
pub fn pid(h: HWND) -> u32 {
    unsafe {
        let mut id = 0;
        GetWindowThreadProcessId(h, Some(&mut id));
        id
    }
}
pub fn same(h: HWND, path: &str) -> bool {
    image(pid(h)).is_some_and(|s| s.eq_ignore_ascii_case(path))
}
pub fn shell(h: HWND) -> bool {
    unsafe {
        let mut buf = [0; 64];
        let n = GetClassNameW(h, &mut buf);
        matches!(
            String::from_utf16_lossy(&buf[..n as usize]).as_str(),
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
        )
    }
}

// Foreground policy belongs to Windows. Request attention if the user
// cannot transfer foreground activation across processes.
pub fn activate(h: HWND) {
    unsafe {
        if IsIconic(h).as_bool() {
            let _ = ShowWindowAsync(h, SW_RESTORE);
        }
        if !SetForegroundWindow(h).as_bool() {
            let _ = FlashWindowEx(&FLASHWINFO {
                cbSize: size_of::<FLASHWINFO>() as u32,
                hwnd: h,
                dwFlags: FLASHW_TRAY,
                uCount: 3,
                dwTimeout: 0,
            });
        }
    }
}

pub fn close(h: HWND, path: &str, force: bool) {
    unsafe {
        if !same(h, path) {
            return;
        }
        if !force {
            let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
            return;
        }
        let id = pid(h);
        if id == 0
            || id == std::process::id()
            || path.to_ascii_lowercase().ends_with("\\explorer.exe")
        {
            return;
        }
        if let Ok(p) = OpenProcess(
            PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION,
            false,
            id,
        ) {
            // Keep the process handle open across the final identity check.
            if pid(h) == id && same(h, path) {
                let _ = TerminateProcess(p, 1);
            }
            let _ = CloseHandle(p);
        }
    }
}

pub fn refresh(list: &mut Vec<App>, cfg: &Config) -> String {
    unsafe extern "system" fn visit(h: HWND, data: LPARAM) -> BOOL {
        unsafe {
            if !IsWindowVisible(h).as_bool() || pid(h) == std::process::id() || shell(h) {
                return TRUE;
            }
            let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
            if ex & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE).0 != 0
                || (ex & WS_EX_APPWINDOW.0 == 0 && GetWindow(h, GW_OWNER).is_ok())
            {
                return TRUE;
            }
            let mut cloak = 0u32;
            let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&raw mut cloak).cast(), 4);
            if cloak == 0 && GetWindowTextLengthW(h) > 0 {
                (*(data.0 as *mut Vec<HWND>)).push(h);
            }
            TRUE
        }
    }
    unsafe {
        for app in list.iter_mut() {
            app.windows.clear();
        }
        for path in &cfg.pins {
            if !list.iter().any(|a| a.path.eq_ignore_ascii_case(path)) {
                list.push(App::new(path.clone()));
            }
        }
        let mut handles: Vec<HWND> = vec![];
        let _ = EnumWindows(Some(visit), LPARAM((&raw mut handles) as isize));
        let foreground = GetForegroundWindow();
        let mut name = "Desktop".to_string();
        let mut cache = std::collections::HashMap::new();
        for h in handles {
            let Some(path) = cache
                .entry(pid(h))
                .or_insert_with(|| image(pid(h)))
                .as_ref()
            else {
                continue;
            };
            let idx = list
                .iter()
                .position(|a| a.path.eq_ignore_ascii_case(path))
                .unwrap_or_else(|| {
                    list.push(App::new(path.clone()));
                    list.len() - 1
                });
            list[idx].windows.push(h);
            if h == foreground {
                name = list[idx].name.clone();
            }
        }
        let order = |a: &App| {
            cfg.pins
                .iter()
                .position(|p| p.eq_ignore_ascii_case(&a.path))
        };
        list.retain(|a| !a.windows.is_empty() || order(a).is_some());
        list.sort_by_key(|a| order(a).unwrap_or(usize::MAX));
        if name == "Desktop" && !shell(foreground) {
            if let Some(path) = image(pid(foreground)) {
                name = App::new(path).name;
            }
        }
        name
    }
}

pub fn full() -> bool {
    unsafe {
        let h = GetForegroundWindow();
        if h.is_invalid() || shell(h) || pid(h) == std::process::id() {
            return false;
        }
        let m = MonitorFromWindow(h, MONITOR_DEFAULTTONULL);
        let primary = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let mut r = RECT::default();
        if m != primary
            || !GetMonitorInfoW(m, &mut info).as_bool()
            || GetWindowRect(h, &mut r).is_err()
        {
            return false;
        }
        let screen = info.rcMonitor;
        let covers = r.left <= screen.left
            && r.top <= screen.top
            && r.right >= screen.right
            && r.bottom >= screen.bottom;
        let exclusive = matches!(
            SHQueryUserNotificationState(),
            Ok(QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE)
        );
        covers
            && (!IsZoomed(h).as_bool() || GetWindowLongW(h, GWL_STYLE) as u32 & WS_CAPTION.0 == 0)
            || exclusive
    }
}

static DEST: AtomicIsize = AtomicIsize::new(0);
unsafe extern "system" fn event(
    _: HWINEVENTHOOK,
    e: u32,
    h: HWND,
    obj: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    unsafe {
        if obj != 0
            || child != 0
            || (e == EVENT_OBJECT_LOCATIONCHANGE && h != GetForegroundWindow())
        {
            return;
        }
        let dst = DEST.load(Ordering::Relaxed);
        if dst != 0 {
            let _ = PostMessageW(Some(HWND(dst as _)), UPDATE, WPARAM(0), LPARAM(0));
        }
    }
}
#[derive(Default)]
pub struct Hooks(Vec<HWINEVENTHOOK>);
impl Hooks {
    pub fn listen(h: HWND) -> Result<Self> {
        DEST.store(h.0 as _, Ordering::Relaxed);
        let mut hooks = Self::default();
        for e in [
            EVENT_SYSTEM_FOREGROUND,
            EVENT_OBJECT_CREATE,
            EVENT_OBJECT_DESTROY,
            EVENT_OBJECT_NAMECHANGE,
            EVENT_OBJECT_SHOW,
            EVENT_OBJECT_HIDE,
            EVENT_OBJECT_LOCATIONCHANGE,
            EVENT_SYSTEM_MINIMIZESTART,
            EVENT_SYSTEM_MINIMIZEEND,
        ] {
            let hook = unsafe {
                SetWinEventHook(
                    e,
                    e,
                    None,
                    Some(event),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                )
            };
            if hook.is_invalid() {
                return Err(Error::from_thread());
            }
            hooks.0.push(hook);
        }
        Ok(hooks)
    }
}
impl Drop for Hooks {
    fn drop(&mut self) {
        DEST.store(0, Ordering::Relaxed);
        for h in self.0.drain(..) {
            unsafe {
                let _ = UnhookWinEvent(h);
            }
        }
    }
}
