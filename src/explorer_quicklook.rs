use super::*;
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicIsize, Ordering},
        mpsc,
    },
    thread,
};
use windows::{
    Win32::{
        System::Variant::VARIANT,
        UI::Shell::*,
    },
    core::Interface,
};

pub const TRIGGER: u32 = WM_APP + 63;
pub const CLOSE: u32 = WM_APP + 64;
pub const READY: u32 = WM_APP + 65;

static OPEN: AtomicBool = AtomicBool::new(false);
static WINDOW: AtomicIsize = AtomicIsize::new(0);
static FG_TARGET: AtomicIsize = AtomicIsize::new(0);
static HOOK_HANDLE: AtomicIsize = AtomicIsize::new(0);

pub fn ours(h: HWND) -> bool {
    !h.is_invalid() && WINDOW.load(Ordering::Relaxed) == h.0 as isize
}

fn class_name(h: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(h, &mut buf) };
    if n <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..n as usize])
}

fn is_explorer_frame(h: HWND) -> bool {
    matches!(class_name(h).as_str(), "CabinetWClass" | "ExploreWClass")
}

fn is_text_input_class(cls: &str) -> bool {
    let lower = cls.to_ascii_lowercase();
    lower == "edit"
        || lower.starts_with("richedit")
        || lower.starts_with("combobox")
        || lower.contains("searcheditbox")
        || lower.contains("searchbox")
        || lower.contains("textbox")
        || lower.contains("autosuggestbox")
}

/// Conservative focus check so renaming a file, typing in Search, or editing
/// the address bar is never hijacked by the Space Quick Look shortcut.
fn text_input_has_focus(fg: HWND) -> bool {
    unsafe {
        let tid = GetWindowThreadProcessId(fg, None);
        if tid == 0 {
            return true;
        }
        let mut info = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if GetGUIThreadInfo(tid, &mut info).is_err() {
            return true;
        }
        if info.flags.0 & GUI_CARETBLINKING.0 != 0 || !info.hwndCaret.is_invalid() {
            return true;
        }
        let mut cur = info.hwndFocus;
        for _ in 0..8 {
            if cur.is_invalid() {
                break;
            }
            let cls = class_name(cur);
            if is_text_input_class(&cls) {
                return true;
            }
            if matches!(
                cls.as_str(),
                "Address Band Root"
                    | "Breadcrumb Parent"
                    | "TravelBand"
                    | "SearchEditBoxWrapperClass"
                    | "UniversalSearchBand"
                    | "ModernSearchBox"
            ) {
                return true;
            }
            if cur == fg {
                break;
            }
            cur = GetParent(cur).unwrap_or_default();
        }
        false
    }
}

fn modifier_down() -> bool {
    unsafe {
        for vk in [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN] {
            if GetAsyncKeyState(vk.0 as i32) < 0 {
                return true;
            }
        }
        false
    }
}

unsafe extern "system" fn keyboard_proc(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if code == HC_ACTION as i32 && matches!(w.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN) {
            let kb = &*(l.0 as *const KBDLLHOOKSTRUCT);
            let is_open = OPEN.load(Ordering::Relaxed);
            if is_open && kb.vkCode == VK_ESCAPE.0 as u32 {
                notify(CLOSE);
                return LRESULT(1);
            }
            if kb.vkCode == VK_SPACE.0 as u32 && !modifier_down() {
                if is_open {
                    notify(CLOSE);
                    return LRESULT(1);
                }
                let fg = GetForegroundWindow();
                if !fg.is_invalid() && is_explorer_frame(fg) && !text_input_has_focus(fg) {
                    FG_TARGET.store(fg.0 as isize, Ordering::Relaxed);
                    notify(TRIGGER);
                    return LRESULT(1);
                }
            }
        }
        let next = HOOK_HANDLE.load(Ordering::Relaxed);
        CallNextHookEx(
            (next != 0).then_some(HHOOK(next as _)),
            code,
            w,
            l,
        )
    }
}

/// Find the visible active `ShellTabWindowClass` HWND on Windows 11 multi-tab Explorer.
fn active_tab_hwnd(explorer_hwnd: HWND) -> Option<HWND> {
    unsafe extern "system" fn visit(h: HWND, l: LPARAM) -> BOOL {
        unsafe {
            if IsWindowVisible(h).as_bool() && class_name(h) == "ShellTabWindowClass" {
                *(l.0 as *mut isize) = h.0 as isize;
                return FALSE;
            }
            TRUE
        }
    }
    let mut found: isize = 0;
    unsafe {
        let _ = EnumChildWindows(Some(explorer_hwnd), Some(visit), LPARAM((&raw mut found) as _));
    }
    (found != 0).then_some(HWND(found as _))
}

/// Resolve the single selected file in the active tab of the given Explorer window.
fn selected_file(explorer_hwnd: HWND) -> Option<PathBuf> {
    unsafe {
        let active_tab = active_tab_hwnd(explorer_hwnd);
        let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL).ok()?;
        let count = windows.Count().ok()?;
        let mut fallback: Option<PathBuf> = None;
        let mut matches_for_hwnd = 0u32;

        for i in 0..count {
            let disp = windows.Item(&VARIANT::from(i)).ok()?;
            let Ok(web) = disp.cast::<IWebBrowserApp>() else {
                continue;
            };
            let Ok(raw_hwnd) = web.HWND() else {
                continue;
            };
            if raw_hwnd.0 != explorer_hwnd.0 as isize {
                continue;
            }
            matches_for_hwnd += 1;
            let Ok(provider) = web.cast::<IServiceProvider>() else {
                continue;
            };
            let Ok(browser) = provider.QueryService::<IShellBrowser>(&SID_STopLevelBrowser) else {
                continue;
            };
            let tab_matches = match (active_tab, browser.GetWindow()) {
                (Some(expected), Ok(actual)) => actual == expected,
                (None, _) => true,
                _ => false,
            };
            let Ok(view) = browser.QueryActiveShellView() else {
                continue;
            };
            let Ok(folder_view) = view.cast::<IFolderView2>() else {
                continue;
            };
            let selected_count = folder_view.ItemCount(SVGIO_SELECTION).unwrap_or(0);
            if selected_count != 1 {
                if tab_matches {
                    return None;
                }
                continue;
            }
            let Ok(items) = folder_view.GetSelection(false) else {
                continue;
            };
            if items.GetCount().unwrap_or(0) != 1 {
                continue;
            }
            let Ok(item) = items.GetItemAt(0) else {
                continue;
            };
            let Ok(raw_path) = item.GetDisplayName(SIGDN_FILESYSPATH) else {
                continue;
            };
            let path = PathBuf::from(raw_path.to_hstring().to_os_string());
            CoTaskMemFree(Some(raw_path.0.cast()));
            if tab_matches {
                return Some(path);
            }
            fallback = Some(path);
        }
        (matches_for_hwnd == 1).then_some(fallback).flatten()
    }
}

pub struct ExplorerQuickLook {
    enabled: bool,
    hook: Option<HHOOK>,
    panel: Option<Panel>,
    card: Option<quicklook::Card>,
    open: bool,
    zoom: Spring,
    req_id: u64,
    tx: mpsc::Receiver<(u64, quicklook::Content)>,
    sender: mpsc::Sender<(u64, quicklook::Content)>,
    prior: HWND,
}

impl ExplorerQuickLook {
    pub fn new(enabled: bool) -> Self {
        let (sender, tx) = mpsc::channel();
        Self {
            enabled,
            hook: None,
            panel: None,
            card: None,
            open: false,
            zoom: Spring::default(),
            req_id: 0,
            tx,
            sender,
            prior: HWND::default(),
        }
    }

    pub fn owns(&self, h: HWND) -> bool {
        !h.is_invalid() && self.panel.as_ref().is_some_and(|p| p.h == h)
    }

    pub fn set_enabled(&mut self, enabled: bool, fullscreen: bool) {
        self.enabled = enabled;
        self.fullscreen(fullscreen);
    }

    pub fn fullscreen(&mut self, full: bool) {
        unsafe {
            if full || !self.enabled {
                if let Some(h) = self.hook.take() {
                    let _ = UnhookWindowsHookEx(h);
                    HOOK_HANDLE.store(0, Ordering::Relaxed);
                }
                self.close();
            } else if self.hook.is_none() {
                if let Ok(h) = SetWindowsHookExW(
                    WH_KEYBOARD_LL,
                    Some(keyboard_proc),
                    GetModuleHandleW(None).ok().map(Into::into),
                    0,
                ) {
                    HOOK_HANDLE.store(h.0 as isize, Ordering::Relaxed);
                    self.hook = Some(h);
                } else {
                    crate::log::warn("Explorer Space Quick Look hook installation failed");
                }
            }
        }
    }

    pub fn trigger(&mut self, g: &Graphics) -> Result<bool> {
        if !self.enabled {
            return Ok(false);
        }
        let fg = HWND(FG_TARGET.load(Ordering::Relaxed) as _);
        if fg.is_invalid() || !is_explorer_frame(fg) {
            return Ok(false);
        }
        let Some(path) = selected_file(fg) else {
            return Ok(false);
        };
        self.prior = fg;
        self.req_id += 1;
        let id = self.req_id;
        let tx = self.sender.clone();
        let limit = ((730. * g.dpi).ceil() as u32, (400. * g.dpi).ceil() as u32);
        let panel = Panel::new(g, true)?;
        unsafe {
            let ex = GetWindowLongPtrW(panel.h, GWL_EXSTYLE);
            SetWindowLongPtrW(panel.h, GWL_EXSTYLE, ex & !(WS_EX_NOACTIVATE.0 as isize));
        }
        WINDOW.store(panel.h.0 as isize, Ordering::Relaxed);
        self.panel = Some(panel);
        self.card = Some(quicklook::Card::default());
        self.open = true;
        self.zoom = Spring::default();
        OPEN.store(true, Ordering::Relaxed);
        let _ = thread::Builder::new()
            .name("Explorer Quick Look".into())
            .spawn(move || {
                unsafe {
                    if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
                        return;
                    }
                }
                let content = quicklook::Content::read(path, limit);
                unsafe {
                    CoUninitialize();
                }
                if tx.send((id, content)).is_ok() {
                    notify(READY);
                }
            });
        Ok(true)
    }

    pub fn ready(&mut self, g: &Graphics) {
        while let Ok((id, data)) = self.tx.try_recv() {
            if id == self.req_id
                && self.open
                && let Some(card) = &mut self.card
            {
                card.accept(data, g);
            }
        }
    }

    pub fn close(&mut self) {
        if !self.open && self.card.is_none() && self.panel.is_none() {
            return;
        }
        self.open = false;
        OPEN.store(false, Ordering::Relaxed);
        // Free decoded image/text buffers immediately on close.
        self.card = None;
        if !self.prior.is_invalid() {
            unsafe {
                let _ = SetForegroundWindow(self.prior);
            }
        }
    }

    pub fn message(&mut self, msg: &MSG, g: &Graphics) -> bool {
        if !self.open {
            return false;
        }
        let Some(panel) = &self.panel else {
            return false;
        };
        if msg.hwnd != panel.h {
            return false;
        }
        match msg.message {
            WM_KEYDOWN => match VIRTUAL_KEY(msg.wParam.0 as _) {
                VK_ESCAPE | VK_SPACE => {
                    self.close();
                    true
                }
                VK_RETURN => {
                    self.activate();
                    true
                }
                VK_DOWN => {
                    if let Some(c) = &mut self.card {
                        c.scroll(1);
                    }
                    true
                }
                VK_UP => {
                    if let Some(c) = &mut self.card {
                        c.scroll(-1);
                    }
                    true
                }
                VK_NEXT => {
                    if let Some(c) = &mut self.card {
                        c.scroll(7);
                    }
                    true
                }
                VK_PRIOR => {
                    if let Some(c) = &mut self.card {
                        c.scroll(-7);
                    }
                    true
                }
                _ => false,
            },
            WM_MOUSEWHEEL => {
                let n = if (msg.wParam.0 >> 16) as i16 > 0 {
                    -3
                } else {
                    3
                };
                if let Some(c) = &mut self.card {
                    c.scroll(n);
                }
                true
            }
            WM_LBUTTONUP => {
                let x = (msg.pt.x - panel.bounds.left) as f32 / g.dpi;
                let y = (msg.pt.y - panel.bounds.top) as f32 / g.dpi;
                let w = (panel.bounds.right - panel.bounds.left) as f32 / g.dpi;
                if x >= w - 112. && x <= w - 24. && (15. ..=47.).contains(&y) {
                    self.activate();
                } else {
                    self.close();
                }
                true
            }
            _ => false,
        }
    }

    fn activate(&mut self) {
        if let Some(path) = self
            .card
            .as_ref()
            .and_then(|c| c.data.as_ref())
            .map(|d| d.path.clone())
        {
            self.close();
            unsafe {
                let target = HSTRING::from(path.as_os_str());
                let _ = ShellExecuteW(None, w!("open"), &target, None, None, SW_SHOWNORMAL);
            }
        }
    }

    pub fn draw(&mut self, g: &Graphics, f: &mut Frame, screen_w: f32, work_h: f32) -> Result<bool> {
        let Some(panel) = &mut self.panel else {
            return Ok(false);
        };
        let a = f.step(&mut self.zoom, if self.open { 1. } else { 0. }, HOVER);
        if !self.open && a == 0. {
            WINDOW.store(0, Ordering::Relaxed);
            self.panel = None;
            self.card = None;
            return Ok(false);
        }
        let scale = 0.96 + 0.04 * a;
        let width = 770f32.min(screen_w - 24.) * scale;
        let height = 536f32.min(work_h - 40.) * scale;
        let x = (screen_w - width) * 0.5;
        let y = ((work_h - height) * 0.46).max(16.);
        let first = panel.bounds == RECT::default();
        let card = self.card.as_ref();
        panel.draw(g, x, y, width, height, 24. * scale, |g| {
            g.pill(
                rect(0.5, 0.5, width - 1., height - 1.),
                24. * scale,
                0.88 * a,
            );
            if let Some(c) = card
                && c.data.is_some()
            {
                c.paint(g, width, height, a);
            } else {
                g.text("Loading…", rect(0., 0., width, height), a, true, false);
            }
        })?;
        if first {
            unsafe {
                let _ = SetForegroundWindow(panel.h);
            }
        }
        Ok(true)
    }
}

impl Drop for ExplorerQuickLook {
    fn drop(&mut self) {
        OPEN.store(false, Ordering::Relaxed);
        WINDOW.store(0, Ordering::Relaxed);
        self.card = None;
        self.panel = None;
        unsafe {
            if let Some(h) = self.hook.take() {
                let _ = UnhookWindowsHookEx(h);
                HOOK_HANDLE.store(0, Ordering::Relaxed);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_input_classes_detected() {
        assert!(is_text_input_class("Edit"));
        assert!(is_text_input_class("RichEdit50W"));
        assert!(is_text_input_class("ComboBoxEx32"));
        assert!(is_text_input_class("SearchEditBoxFakeWindow"));
        assert!(!is_text_input_class("DirectUIHWND"));
        assert!(!is_text_input_class("SHELLDLL_DefView"));
    }
}
