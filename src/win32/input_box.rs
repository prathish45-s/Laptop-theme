use super::*;
use std::sync::atomic::AtomicIsize;

const DIALOG: PCWSTR = w!("FrostbarTextEntry");
pub const ACCEPT: u32 = WM_APP + 36;
pub const DISMISS: u32 = WM_APP + 37;
static WINDOW: AtomicIsize = AtomicIsize::new(0);
unsafe extern "system" fn dialog(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_CLOSE => {
                notify(DISMISS);
                return LRESULT(0);
            }
            WM_COMMAND if w.0 >> 16 == 0 => {
                match w.0 & 0xffff {
                    1 => notify(ACCEPT),
                    2 => notify(DISMISS),
                    _ => (),
                }
                return LRESULT(0);
            }
            WM_ACTIVATE if w.0 & 0xffff == 0 && WINDOW.load(Ordering::Relaxed) == h.0 as isize => {
                notify(DISMISS)
            }
            _ => (),
        }
        DefWindowProcW(h, m, w, l)
    }
}
pub enum Field {
Setting(&'static str),
    Args(String),
    Event(today::Date, Option<usize>),
    FolderRename(usize),
}
pub struct Entry {
    window: HWND,
    edit: HWND,
    pub field: Field,
}
impl Entry {
    pub fn new(field: Field, name: &str, initial: &str, dpi: f32) -> Result<Self> {
        unsafe {
            let instance = GetModuleHandleW(None)?.into();
            let wc = WNDCLASSW {
                hInstance: instance,
                lpszClassName: DIALOG,
                lpfnWndProc: Some(dialog),
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                hbrBackground: HBRUSH((COLOR_BTNFACE.0 + 1) as _),
                ..Default::default()
            };
            if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err(Error::from_thread());
            }
            let px = |n: i32| (n as f32 * dpi).round() as i32;
            let w = px(520);
            let h = px(179);
            let parent = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                DIALOG,
                &HSTRING::from(name),
                WS_POPUP | WS_CAPTION | WS_SYSMENU,
                (GetSystemMetrics(SM_CXSCREEN) - w) / 2,
                (GetSystemMetrics(SM_CYSCREEN) - h) / 2,
                w,
                h,
                None,
                None,
                Some(instance),
                None,
            )?;
            let mut form = Self {
                window: parent,
                edit: HWND::default(),
                field,
            };
            let child = |class: PCWSTR, text: PCWSTR, style: u32, x, y, w, h, id| -> Result<HWND> {
                let control = CreateWindowExW(
                    Default::default(),
                    class,
                    text,
                    WS_CHILD | WS_VISIBLE | WINDOW_STYLE(style),
                    px(x),
                    px(y),
                    px(w),
                    px(h),
                    Some(parent),
                    Some(HMENU(id as _)),
                    Some(instance),
                    None,
                )?;
                let font = GetStockObject(DEFAULT_GUI_FONT);
                SendMessageW(
                    control,
                    WM_SETFONT,
                    Some(WPARAM(font.0 as _)),
                    Some(LPARAM(1)),
                );
                Ok(control)
            };
            let hint = match &form.field {
                Field::Setting("game_allowlist"|"game_denylist")=>w!("Separate executable names or paths with a semicolon."),
Field::Setting("search_hotkey"|"reveal_hotkey")=>w!("Use Alt, Ctrl, Shift or Win plus a letter, digit or Space."),
Field::Setting(_)=>w!("Changes take effect when you click Apply in Settings."),
Field::Args(_) => w!("Arguments only, e.g. --incognito. Clear to reset."),
                Field::FolderRename(_) => w!("Enter a new name for this Launchpad folder."),
                Field::Event(..) => {
                    w!("Title, optionally preceded by a 24-hour time, e.g. 14:30 Team meeting")
                }
            };
            child(w!("STATIC"), hint, 0, 16, 12, 480, 24, 0)?;
            let initial = HSTRING::from(initial);
            form.edit = child(
                w!("EDIT"),
                PCWSTR(initial.as_ptr()),
                WS_BORDER.0 | ES_AUTOHSCROLL as u32,
                16,
                42,
                480,
                30,
                3,
            )?;
            child(
                w!("BUTTON"),
                w!("Save"),
                BS_DEFPUSHBUTTON as u32,
                290,
                87,
                94,
                32,
                1,
            )?;
            child(w!("BUTTON"), w!("Cancel"), 0, 398, 87, 96, 32, 2)?;
            SendMessageW(
                form.edit,
                windows::Win32::UI::Controls::EM_SETLIMITTEXT,
                Some(WPARAM(if matches!(form.field,Field::Setting(_)){32767}else{2048})),
                None,
            );
            WINDOW.store(parent.0 as _, Ordering::Relaxed);
            let _ = ShowWindow(parent, SW_SHOW);
            let _ = SetForegroundWindow(parent);
            let _ = SetFocus(Some(form.edit));
            Ok(form)
        }
    }
    pub fn key(&self, m: &MSG) -> bool {
        if m.message != WM_KEYDOWN {
            return false;
        }
        match VIRTUAL_KEY(m.wParam.0 as _) {
            VK_ESCAPE => notify(DISMISS),
            VK_RETURN => notify(ACCEPT),
            _ => return false,
        }
        true
    }
    pub fn value(&self) -> String {
        let mut buf=vec![0;unsafe{GetWindowTextLengthW(self.edit)}.max(0)as usize+1];
        let n = unsafe { GetWindowTextW(self.edit, &mut buf) };
        String::from_utf16_lossy(&buf[..n as _])
    }
}
impl Drop for Entry {
    fn drop(&mut self) {
        WINDOW.store(0, Ordering::Relaxed);
        unsafe {
            let _ = DestroyWindow(self.window);
        }
    }
}
