use super::*;
use super::{
    quicklook::Card,
    search_worker::{Reply, Task, Worker},
};
use std::{path::PathBuf, sync::atomic::AtomicU32};
use windows::Win32::UI::{
    Controls::{EM_SETLIMITTEXT, EM_SETSEL},
    Shell::ShellExecuteW,
};

pub const HOTKEY: i32 = 0x531;
static WINDOW: AtomicIsize = AtomicIsize::new(0);
static WIN: AtomicU32 = AtomicU32::new(0);

pub fn ours(h: HWND) -> bool {
    !h.is_invalid() && h.0 as isize == WINDOW.load(Ordering::Relaxed)
}

// Only retain the pending modifier. Every other key cancels the candidate.
// Mask the Start menu only on a confirmed bare tap, never on Win shortcuts.
unsafe extern "system" fn tap(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if code == HC_ACTION as i32 {
            let k = &*(l.0 as *const KBDLLHOOKSTRUCT);
            if !k.flags.contains(LLKHF_INJECTED) {
                let win = k.vkCode == VK_LWIN.0 as u32 || k.vkCode == VK_RWIN.0 as u32;
                if !win {
                    WIN.store(0, Ordering::Relaxed);
                } else if k.flags.contains(LLKHF_UP) {
                    if WIN.swap(0, Ordering::Relaxed) == k.vkCode {
                        // 0xE8 is unassigned. The synthetic pair marks Win as used.
                        keybd_event(0xe8, 0, Default::default(), 0);
                        keybd_event(0xe8, 0, KEYEVENTF_KEYUP, 0);
                        notify(SEARCH_SHOW);
                    }
                } else if WIN.load(Ordering::Relaxed) != k.vkCode {
                    let other = [
                        VK_MENU, VK_SHIFT, VK_CONTROL, VK_RWIN, VK_LWIN, VK_LBUTTON, VK_RBUTTON,
                    ]
                    .iter()
                    .any(|vk| vk.0 as u32 != k.vkCode && GetAsyncKeyState(vk.0 as i32) < 0);
                    WIN.store(if other { 0 } else { k.vkCode }, Ordering::Relaxed);
                }
            }
        }
        CallNextHookEx(None, code, w, l)
    }
}

#[derive(Clone)]
enum Target {
    App(PathBuf),
    File(PathBuf),
    Uri(String),
    Answer,
    Info,
}
struct Row {
    title: String,
    detail: String,
    target: Target,
}
impl Row {
    fn new(s: impl Into<String>, d: impl Into<String>, t: Target) -> Self {
        Self {
            title: s.into(),
            detail: d.into(),
            target: t,
        }
    }
}
const SETTINGS: &[(&str, &str)] = &[
    ("Display", "display"),
    ("Sound", "sound"),
    ("Bluetooth", "bluetooth"),
    ("Wi-Fi", "network-wifi"),
    ("Battery", "powersleep"),
    ("Power & sleep", "powersleep"),
    ("Taskbar", "taskbar"),
    ("Network", "network"),
    ("Notifications", "notifications"),
    ("Windows Update", "windowsupdate"),
    ("Personalization", "personalization"),
    ("Default apps", "defaultapps"),
    ("Mouse", "mousetouchpad"),
    ("Storage", "storagesense"),
    ("Accessibility", "easeofaccess"),
    ("Date and time", "dateandtime"),
    ("Installed apps", "appsfeatures"),
    ("Keyboard", "typing"),
    ("VPN", "network-vpn"),
    ("Privacy", "privacy"),
    ("Settings", ""),
];
fn rank(name: &str, q: &str) -> Option<usize> {
    let name = name.to_lowercase();
    if name == q {
        return Some(0);
    }
    if name.starts_with(q) {
        return Some(1);
    }
    if let Some(i) = name.find(q) {
        return Some(10 + i);
    }
    let mut chars = name.chars();
    let mut cost = 100;
    for c in q.chars() {
        cost += chars.position(|v| v == c)?;
    }
    Some(cost)
}
fn number(n: f64) -> String {
    if n == 0. {
        return "0".into();
    }
    if n.abs() < 1e-9 || n.abs() > 1e14 {
        return format!("{n:e}");
    }
    format!("{n:.10}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_owned()
}
fn conversion(s: &str) -> Option<(f64, String, String)> {
    let pieces = s.split_whitespace().collect::<Vec<_>>();
    let [value, a, op, b] = pieces.as_slice() else {
        return None;
    };
    if !matches!(*op, "to" | "in" | "->") {
        return None;
    }
    let n = value.parse::<f64>().ok()?;
    n.is_finite()
        .then(|| (n, a.to_ascii_lowercase(), b.to_ascii_lowercase()))
}
fn unit(n: f64, a: &str, b: &str) -> Option<String> {
    let value = match (a, b) {
        ("c", "f") => n * 1.8 + 32.,
        ("f", "c") => (n - 32.) / 1.8,
        _ => {
            let units = [
                ("km", 0, 1000.),
                ("mi", 0, 1609.344),
                ("m", 0, 1.),
                ("ft", 0, 0.3048),
                ("cm", 0, 0.01),
                ("in", 0, 0.0254),
                ("mm", 0, 0.001),
                ("yd", 0, 0.9144),
                ("kg", 1, 1.),
                ("lb", 1, 0.45359237),
                ("lbs", 1, 0.45359237),
                ("g", 1, 0.001),
                ("oz", 1, 0.028349523125),
                ("tb", 2, 1e12),
                ("gb", 2, 1e9),
                ("mb", 2, 1e6),
                ("kb", 2, 1e3),
                ("b", 2, 1.),
                ("gib", 2, 1073741824.),
                ("mib", 2, 1048576.),
                ("h", 3, 3600.),
                ("min", 3, 60.),
                ("s", 3, 1.),
                ("ms", 3, 0.001),
                ("l", 4, 1.),
                ("ml", 4, 0.001),
                ("gal", 4, 3.785411784),
            ];
            let lookup = |key: &str| units.iter().find(|u| u.0 == key).copied();
            let (_, group, x) = lookup(a)?;
            let (_, other, y) = lookup(b)?;
            if group != other {
                return None;
            }
            n * x / y
        }
    };
    value.is_finite().then(|| format!("{} {b}", number(value)))
}
fn web(q: &str) -> String {
    let mut url = String::from("https://www.google.com/search?q=");
    for b in q.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            url.push(b as char);
        } else {
            url += &format!("%{b:02X}");
        }
    }
    url
}

// Recursive descent with bounded input and nesting. A trailing % is a
// percentage, while % between two operands computes a remainder.
struct Parser<'a>(&'a [u8]);
impl Parser<'_> {
    fn peek(&mut self) -> u8 {
        while self.0.first().is_some_and(u8::is_ascii_whitespace) {
            self.0 = &self.0[1..];
        }
        self.0.first().copied().unwrap_or(0)
    }
    fn eat(&mut self, b: u8) -> bool {
        if self.peek() != b {
            return false;
        }
        self.0 = &self.0[1..];
        true
    }
    fn expr(&mut self, min: u8, depth: u8) -> Option<f64> {
        if depth > 48 {
            return None;
        }
        let mut x = if self.eat(b'-') {
            -self.expr(3, depth + 1)?
        } else if self.eat(b'+') {
            self.expr(3, depth + 1)?
        } else if self.eat(b'(') {
            let n = self.expr(0, depth + 1)?;
            self.eat(b')').then_some(n)?
        } else if self.0.starts_with(b"sqrt") {
            self.0 = &self.0[4..];
            if !self.eat(b'(') {
                return None;
            }
            let n = self.expr(0, depth + 1)?;
            self.eat(b')').then_some(n.sqrt())?
        } else {
            let n = self
                .0
                .iter()
                .take_while(|b| b.is_ascii_digit() || **b == b'.')
                .count();
            let value = std::str::from_utf8(&self.0[..n])
                .ok()?
                .parse::<f64>()
                .ok()?;
            self.0 = &self.0[n..];
            value
        };
        loop {
            let op = self.peek();
            if op == b'%'
                && !self.0[1..]
                    .iter()
                    .find(|c| !c.is_ascii_whitespace())
                    .is_some_and(|b| b.is_ascii_digit() || matches!(*b, b'(' | b'.'))
            {
                self.0 = &self.0[1..];
                x /= 100.;
                continue;
            }
            let prec = match op {
                b'+' | b'-' => 1,
                b'*' | b'/' | b'%' => 2,
                b'^' => 3,
                _ => break,
            };
            if prec < min {
                break;
            }
            self.0 = &self.0[1..];
            let y = self.expr(prec + u8::from(op != b'^'), depth + 1)?;
            x = match op {
                b'+' => x + y,
                b'-' => x - y,
                b'*' => x * y,
                b'/' => x / y,
                b'%' => x % y,
                _ => x.powf(y),
            };
        }
        x.is_finite().then_some(x)
    }
}
fn math(s: &str) -> Option<String> {
    let mut p = Parser(s.trim_start_matches('=').as_bytes());
    let n = p.expr(0, 0)?;
    p.peek();
    p.0.is_empty().then(|| number(n))
}
fn execute(s: &std::ffi::OsStr) {
    unsafe {
        let name = HSTRING::from(s);
        if ShellExecuteW(None, w!("open"), &name, None, None, SW_SHOWNORMAL).0 as usize <= 32 {
            report("Could not open this result.");
        }
    }
}
const HEAD: f32 = 68.;
const ROW: f32 = 49.;
const PAGE: usize = 7;
const FOOT: f32 = 34.;

pub struct Search {
    stack_preview: bool,
    enabled: bool,
    owner: HWND,
    pub(super) hotkey: bool,
    hook: Option<HHOOK>,
    override_win: bool,
    quick: bool,
    rates: bool,
    files: bool,
    cli: Option<PathBuf>,
    worker: Option<Worker>,
    panel: Option<Panel>,
    edit: HWND,
    prior: HWND,
    open: bool,
    spring: Spring,
    query: String,
    rows: Vec<Row>,
    index: usize,
    scroll: usize,
    card: Option<Card>,
    all_apps: Vec<(String, PathBuf)>,
    loaded: bool,
}
impl Search {
    pub fn new(owner: HWND, c: &Config) -> Self {
        let key=c.value("search_hotkey","Alt+Space");
let bind=|s:&str|super::settings::register(owner,HOTKEY,s);
let hotkey = if !c.search {
            false
        } else {
            let hotkey = match bind(&key) {
                Err(e) if key=="Alt+Space" && e.code() == HRESULT::from_win32(ERROR_HOTKEY_ALREADY_REGISTERED.0) => {
                    bind("Alt+Shift+Space")
                }
                r => r,
            };
            if let Err(e) = &hotkey {
                eprintln!("Search hotkey: {e}. Use the menu bar magnifier.");
            }
            hotkey.is_ok()
        };
        Self {
            enabled: c.search,
            stack_preview: false,
            owner,
            hotkey,
            hook: None,
            override_win: c.search && c.win_tap,
            quick: c.quicklook,
            rates: c.currency,
            files: c.files,
            cli: c.es.clone(),
            worker: None,
            panel: None,
            edit: HWND::default(),
            prior: HWND::default(),
            open: false,
            spring: Spring::default(),
            query: String::new(),
            rows: Vec::new(),
            index: 0,
            scroll: 0,
            card: None,
            all_apps: vec![],
            loaded: false,
        }
    }
    pub fn fullscreen(&mut self, full: bool) {
        unsafe {
            if full {
                if let Some(h) = self.hook.take() {
                    let _ = UnhookWindowsHookEx(h);
                }
                WIN.store(0, Ordering::Relaxed);
                self.close(false);
                self.panel = None;
                WINDOW.store(0, Ordering::Relaxed);
                self.spring = Spring::default();
            } else if self.override_win && self.hook.is_none() {
                self.hook = SetWindowsHookExW(
                    WH_KEYBOARD_LL,
                    Some(tap),
                    GetModuleHandleW(None).ok().map(Into::into),
                    0,
                )
                .ok();
            }
        }
    }
    fn send(&mut self, t: Task) {
        if let Some(w) = &mut self.worker {
            w.submit(t);
        }
    }
    fn close(&mut self, focus: bool) {
        if !self.open {
            return;
        }
        self.open = false;
        self.stack_preview = false;
        self.card = None;
        self.rows = Vec::new();
        self.query = String::new();
        unsafe {
            let _ = SetWindowTextW(self.edit, w!(""));
        }
        self.send(Task::Cancel);
        if focus && !self.prior.is_invalid() {
            unsafe {
                let _ = SetForegroundWindow(self.prior);
            }
        }
    }
    fn refresh(&mut self) {
        let job = self.populate();
        self.send(job);
    }
    fn populate(&mut self) -> Task {
        let query = self.query.trim().to_owned();
        let lower = query.to_lowercase();
        self.index = 0;
        self.scroll = 0;
        self.rows.clear();
        let mut job = Task::Cancel;
        if !query.is_empty() {
            if let Some(value) = math(&lower) {
                self.rows
                    .push(Row::new(value, "Calculator", Target::Answer));
            } else if let Some((n, a, b)) = conversion(&lower) {
                if let Some(answer) = unit(n, &a, &b) {
                    self.rows
                        .push(Row::new(answer, "Conversion", Target::Answer));
                } else if self.rates
                    && lower.split_whitespace().nth(2) == Some("to")
                    && [&a, &b]
                        .iter()
                        .all(|s| s.len() == 3 && s.bytes().all(|c| c.is_ascii_alphabetic()))
                {
                    job = Task::Rate(n, a.to_ascii_uppercase(), b.to_ascii_uppercase());
                    self.rows.push(Row::new(
                        "Looking up exchange rate…",
                        "Currency",
                        Target::Info,
                    ));
                }
            }
        }
        let mut ranked = self
            .all_apps
            .iter()
            .filter_map(|(title, path)| rank(title, &lower).map(|r| (r, title, path)))
            .collect::<Vec<_>>();
        ranked.sort_by_key(|item| item.0);
        self.rows.extend(
            ranked.into_iter().take(6).map(|(_, title, p)| {
                Row::new(title.clone(), "Application", Target::App(p.clone()))
            }),
        );
        if !query.is_empty() {
            for &(label, key) in SETTINGS {
                if rank(label, &lower).is_some() || lower == "settings" {
                    self.rows.push(Row::new(
                        label,
                        "Windows Settings",
                        Target::Uri(format!("ms-settings:{key}")),
                    ));
                }
            }
            if self.files
                && query.len() >= 2
                && self
                    .rows
                    .iter()
                    .all(|r| !matches!(r.target, Target::Answer | Target::Info))
            {
                job = Task::Files(query.clone());
            }
            self.rows.push(Row::new(
                format!("Search web for “{query}”"),
                "Web",
                Target::Uri(web(&query)),
            ));
        }
        job
    }
    fn change(&mut self) {
        let mut buf = [0u16; 513];
        let len = unsafe { GetWindowTextW(self.edit, &mut buf) } as usize;
        let next = String::from_utf16_lossy(&buf[..len]);
        if next != self.query {
            self.query = next;
            self.refresh();
        }
    }
    fn set(&mut self, s: &str) {
        unsafe {
            let _ = SetWindowTextW(self.edit, &HSTRING::from(s));
            SendMessageW(
                self.edit,
                EM_SETSEL,
                Some(WPARAM(s.encode_utf16().count())),
                Some(LPARAM(-1)),
            );
        }
        self.change();
    }
    fn selected(&self) -> Option<&PathBuf> {
        match &self.rows.get(self.index)?.target {
            Target::File(path) => Some(path),
            _ => None,
        }
    }
    fn activate(&mut self) {
        let target = if let Some(c) = &self.card {
            c.data.as_ref().map(|x| Target::File(x.path.clone()))
        } else {
            self.rows.get(self.index).map(|r| r.target.clone())
        };
        match target {
            Some(Target::App(path) | Target::File(path)) => {
                self.close(true);
                execute(path.as_os_str());
            }
            Some(Target::Uri(url)) => {
                self.close(true);
                execute(url.as_ref());
            }
            Some(Target::Answer) => {
                let label = self.rows[self.index].title.clone();
                self.set(label.split_whitespace().next().unwrap_or_default());
            }
            _ => (),
        }
    }
    fn show(&mut self, g: &Graphics, apps: &[apps::App]) -> Result<()> {
        if self.open {
            self.close(true);
            return Ok(());
        }
        let front = unsafe { GetForegroundWindow() };
        if !ours(front) {
            self.prior = front;
        }
        if self.worker.is_none() {
            self.worker = Some(Worker::new(self.cli.clone())?);
        }
        let panel = Panel::new(g, true)?;
        let h = panel.h;
        unsafe {
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
            SetWindowLongPtrW(h, GWL_EXSTYLE, ex & !(WS_EX_NOACTIVATE.0 as isize));
            // Native edit supplies IME, paste, cut and Unicode handling. The
            // visible copy is composited with the rest of the frosted pill.
            self.edit = CreateWindowExW(
                Default::default(),
                w!("EDIT"),
                None,
                WS_CHILD | WS_VISIBLE | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
                -4,
                -4,
                1,
                1,
                Some(h),
                None,
                Some(GetModuleHandleW(None)?.into()),
                None,
            )?;
            SendMessageW(self.edit, EM_SETLIMITTEXT, Some(WPARAM(512)), None);
        }
        WINDOW.store(h.0 as _, Ordering::Relaxed);
        self.panel = Some(panel);
        self.open = true;
        self.spring = Spring::default();
        self.all_apps = apps
            .iter()
            .filter(|a| a.tile.is_none())
            .map(|a| (a.name.clone(), PathBuf::from(&a.path)))
            .collect();
        self.loaded = false;
        self.refresh();
        if self.enabled {
            self.send(Task::Catalog);
        }
        Ok(())
    }
    pub fn stack_look(&mut self, g: &Graphics, path: PathBuf) -> Result<()> {
        if !self.quick {
            return Ok(());
        }
        self.close(false);
        self.show(g, &[])?;
        self.stack_preview = true;
        self.rows = vec![Row::new("", "", Target::File(path))];
        self.index = 0;
        self.look(g.dpi);
        Ok(())
    }
    fn reply(&mut self, g: &Graphics) {
        let Some(worker) = &self.worker else {
            return;
        };
        let reply = worker.receive();
        if !self.open {
            return;
        }
        if !self.stack_preview && !self.loaded && !worker.catalog().is_empty() {
            self.loaded = true;
            for (name, path) in worker.catalog() {
                if !self
                    .all_apps
                    .iter()
                    .any(|(n, _)| n.eq_ignore_ascii_case(name))
                {
                    self.all_apps.push((name.clone(), path.clone()));
                }
            }
            // Re-rank without cancelling the pending file/rate query.
            let chosen = self.index;
            self.populate();
            self.index = chosen.min(self.rows.len().saturating_sub(1));
        }
        match reply {
            Some(Reply::Look(data)) => {
                if let Some(card) = &mut self.card {
                    card.accept(data, g);
                }
            }
            Some(Reply::Files(paths)) => {
                let end = self.rows.pop();
                for p in paths {
                    let name = p
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                    self.rows
                        .push(Row::new(name, p.display().to_string(), Target::File(p)));
                }
                self.rows.extend(end);
            }
            Some(Reply::Rate(s)) => {
                if let Some(row) = self.rows.first_mut() {
                    row.title = s;
                    if let Some(n) = row.title.split_whitespace().next()
                        && n.parse::<f64>().is_ok()
                    {
                        row.target = Target::Answer;
                    }
                }
            }
            None => (),
        }
    }
    fn look(&mut self, dpi: f32) {
        if !self.quick {
            return;
        }
        if self.stack_preview && self.card.is_some() {
            self.close(true);
            return;
        }
        if self.card.is_some() {
            self.card = None;
            self.send(Task::Cancel);
        } else if let Some(p) = self.selected().cloned() {
            self.card = Some(Card::default());
            self.send(Task::Look(
                p,
                ((730. * dpi).ceil() as u32, (400. * dpi).ceil() as u32),
            ));
        }
    }
    fn step_row(&mut self, n: isize) {
        if let Some(card) = &mut self.card {
            card.scroll(n);
            return;
        }
        if self.rows.is_empty() {
            return;
        }
        self.index = self.index.saturating_add_signed(n).min(self.rows.len() - 1);
        self.scroll = self
            .scroll
            .min(self.index)
            .max((self.index + 1).saturating_sub(PAGE));
    }
    pub fn intercept(&mut self, m: &MSG, dpi: f32) -> bool {
        if !self.open || m.hwnd != self.edit || m.message != WM_KEYDOWN {
            return false;
        }
        let key = VIRTUAL_KEY(m.wParam.0 as _);
        match key {
            VK_ESCAPE => {
                if self.card.is_some() {
                    self.look(dpi);
                } else {
                    self.close(true);
                }
            }
            VK_RETURN => self.activate(),
            VK_DOWN => self.step_row(1),
            VK_UP => self.step_row(-1),
            VK_NEXT => self.step_row(7),
            VK_PRIOR => self.step_row(-7),
            VK_SPACE if unsafe { GetKeyState(VK_CONTROL.0 as _) } < 0 => self.look(dpi),
            VK_TAB => {
                if self.quick && self.selected().is_some() {
                    self.look(dpi);
                } else if let Some(row) = self.rows.get(self.index) {
                    self.set(&row.title.clone());
                }
            }
            _ if self.card.is_some() => (),
            _ => return false,
        }
        true
    }
    pub fn message(
        &mut self,
        m: &MSG,
        g: &Graphics,
        apps: &[apps::App],
        full: bool,
    ) -> Result<bool> {
        match m.message {
            WM_HOTKEY if m.wParam.0 == HOTKEY as usize => {
                if !full {
                    self.show(g, apps)?;
                }
            }
            SEARCH_SHOW if self.enabled => {
                if !full {
                    self.show(g, apps)?;
                }
            }
            SEARCH_CLOSE => self.close(true),
            WM_LBUTTONDOWN | WM_RBUTTONDOWN
                if self.open && m.hwnd != self.edit && !ours(m.hwnd) =>
            {
                self.close(false);
                return Ok(false);
            }
            SEARCH_BLUR => {
                if self.panel.as_ref().is_some_and(|p| {
                    p.h.0 as usize == m.wParam.0 && unsafe { GetForegroundWindow() } != p.h
                }) {
                    self.close(false);
                }
            }
            SEARCH_READY => self.reply(g),
            WM_KEYDOWN if m.hwnd == self.edit => {
                if self.open && self.card.is_none() {
                    self.change();
                }
            }
            WM_CHAR | WM_PASTE | WM_CUT | WM_CLEAR | WM_IME_ENDCOMPOSITION
                if self.open && m.hwnd == self.edit && self.card.is_none() =>
            {
                self.change()
            }
            WM_MOUSEWHEEL if self.open && (m.hwnd == self.edit || ours(m.hwnd)) => {
                self.step_row(if (m.wParam.0 >> 16) as i16 > 0 { -3 } else { 3 })
            }
            WM_LBUTTONUP if self.open && ours(m.hwnd) => {
                let panel = self.panel.as_ref().unwrap();
                let x = (m.pt.x - panel.bounds.left) as f32 / g.dpi;
                let y = (m.pt.y - panel.bounds.top) as f32 / g.dpi;
                let width = (panel.bounds.right - panel.bounds.left) as f32 / g.dpi;
                if self.card.is_some() {
                    if x >= width - 112. && x <= width - 24. && (15. ..=47.).contains(&y) {
                        self.activate();
                    }
                } else if y >= HEAD {
                    let row = self.scroll + ((y - HEAD) / ROW) as usize;
                    if row < self.rows.len() && row < self.scroll + PAGE {
                        self.index = row;
                        self.activate();
                    }
                } else {
                    unsafe {
                        let _ = SetFocus(Some(self.edit));
                    }
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
    pub fn draw(&mut self, g: &Graphics, f: &mut Frame, screen: f32, work: f32) -> Result<bool> {
        let help = if self.quick && self.selected().is_some() {
            "Ctrl+Space  Quick Look       Enter  Open       Esc  Close"
        } else {
            "↑ ↓  Select       Enter  Open       Tab  Complete       Esc  Close"
        };
        let Some(panel) = &mut self.panel else {
            return Ok(false);
        };
        let a = f.step(&mut self.spring, if self.open { 1. } else { 0. }, HOVER);
        if !self.open && a == 0. {
            WINDOW.store(0, Ordering::Relaxed);
            self.panel = None;
            self.edit = HWND::default();
            self.all_apps.clear();
            return Ok(false);
        }
        let first = panel.bounds == RECT::default();
        let q = self
            .card
            .as_mut()
            .map_or(0., |card| f.step(&mut card.opening, 1., HOVER));
        let scale = (0.96 + 0.04 * a)
            * (if self.card.is_some() {
                0.94 + 0.06 * q
            } else {
                1.
            });
        let count = self.rows.len().min(PAGE);
        let width =
            (if self.card.is_some() { 770. } else { 656. } as f32).min(screen - 24.) * scale;
        let height = if self.card.is_some() {
            536f32.min(work - 40.)
        } else {
            HEAD + ROW * count as f32 + FOOT
        } * scale;
        let x = (screen - width) * 0.5;
        let y = if self.card.is_some() {
            (work - height) * 0.46
        } else {
            ((work - (HEAD + ROW * PAGE as f32 + FOOT)) * 0.46).max(12.)
        };
        let field = if self.query.is_empty() {
            "Search apps, files, settings or calculate".to_string()
        } else {
            let start = self
                .query
                .char_indices()
                .rev()
                .nth((width / 9.) as usize)
                .map_or(0, |(i, _)| i);
            format!("{}│", &self.query[start..])
        };
        panel.draw(g, x, y, width, height, 26. * scale, |g| {
            g.pill(
                rect(0.5, 0.5, width - 1., height - 1.),
                26. * scale,
                0.88 * a,
            );
            if let Some(card) = &self.card {
                if card.data.is_none() {
                    g.text("Loading…", rect(0., 0., width, height), a, true, false);
                } else {
                    card.paint(g, width, height, q * a);
                }
                return;
            }
            g.text("\u{e721}", rect(15., 0., 42., HEAD), a, true, true);
            g.text(
                &field,
                rect(60., 0., width - 82., HEAD),
                if self.query.is_empty() { 0.65 * a } else { a },
                false,
                false,
            );
            for (i, r) in self.rows.iter().enumerate().skip(self.scroll).take(PAGE) {
                let y = HEAD + (i - self.scroll) as f32 * ROW;
                if i == self.index {
                    g.selection(rect(10., y, width - 20., ROW - 2.), a * 0.90);
                }
                g.text(
                    match r.target {
                        Target::App(_) => "\u{e71d}",
                        Target::Uri(ref x) if x.starts_with("ms-") => "\u{e713}",
                        Target::Uri(_) => "\u{e774}",
                        Target::File(_) => "\u{e8a5}",
                        _ => "\u{e8ef}",
                    },
                    rect(14., y, 42., ROW),
                    a,
                    true,
                    true,
                );
                g.text(
                    &r.title,
                    rect(62., y + 2., width - 88., 23.),
                    a,
                    false,
                    false,
                );
                g.text(
                    &r.detail,
                    rect(62., y + 23., width - 88., 21.),
                    a * 0.64,
                    false,
                    false,
                );
            }
            g.text(
                help,
                rect(8., height - FOOT, width - 16., FOOT),
                0.68 * a,
                true,
                false,
            );
        })?;
        if first {
            unsafe {
                let _ = SetForegroundWindow(panel.h);
                let _ = SetFocus(Some(self.edit));
            }
        }
        Ok(true)
    }
}
impl Drop for Search {
    fn drop(&mut self) {
        unsafe {
            if self.hotkey {
                let _ = UnregisterHotKey(Some(self.owner), HOTKEY);
            }
            if let Some(h) = self.hook.take() {
                let _ = UnhookWindowsHookEx(h);
            }
            WINDOW.store(0, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn calc() {
        assert_eq!(math("sqrt(16) + 2^3^2"), Some("516".into()));
        assert_eq!(math("5%2"), Some("1".into()));
        assert_eq!(math("(20 + 5) * 10%"), Some("2.5".into()));
        for bad in ["1/0", "1..3", "sqrt(-1)", "(3+2", "1 +", "nan", "22oops"] {
            assert!(math(bad).is_none());
        }
    }
    #[test]
    fn units_and_rank() {
        assert_eq!(unit(1., "gb", "mb").unwrap(), "1000 mb");
        assert_eq!(unit(32., "f", "c").unwrap(), "0 c");
        assert!(unit(1., "kg", "mi").is_none());
        assert!(rank("Terminal", "term") < rank("Terminal", "tml"));
        assert!(web("a & #").ends_with("a%20%26%20%23"));
    }
}
