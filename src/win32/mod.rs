mod app_menu;
#[path="../display.rs"] mod display;
#[path="../game_mode.rs"] mod game_mode;
#[path="../wallpaper_tint.rs"] mod wallpaper_tint;
#[path="../settings.rs"] mod settings;
#[path="../backup.rs"] mod backup;
mod apps;
const TINT_READY:u32=WM_APP+50;
const WALL_CHANGE:u32=WM_APP+51;
const SETTINGS:u32=WM_APP+52;
const REVEAL_END:usize=7;
const CAPTURE_LOST:u32=WM_APP+56;
const TASKBAR_RECOVER:u32=WM_APP+58;
const POWER_SUSPEND:u32=WM_APP+59;
const POWER_RESUME:u32=WM_APP+60;
const TRAY_CLICK:u32=WM_APP+61;
const REVEAL:i32=0x53d;
#[path = "../dock_items.rs"]
mod dock_items;
mod dock_ui;
mod input_box;
mod stacks;
#[path = "../today.rs"]
mod today;
#[path = "../launchpad.rs"]
mod launchpad;
#[path = "../explorer_quicklook.rs"]
mod explorer_quicklook;
use dock_items::*;
#[path = "../minimize_anim.rs"]
mod minimize_anim;
mod pacing;
#[path = "../preview.rs"]
mod preview;
#[path = "../quicklook.rs"]
mod quicklook;
mod render;
#[path = "../search.rs"]
mod search;
mod search_worker;
mod status;
mod taskbar;
use crate::{anim::*, config::Config};
use render::*;
use std::sync::atomic::{AtomicIsize, Ordering};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::{Com::*, LibraryLoader::*, SystemInformation::GetLocalTime},
        UI::{
            Controls::WM_MOUSELEAVE, HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*,
        },
    },
    core::*,
};
const CLASS: PCWSTR = w!("FrostbarPanel");
const UPDATE: u32 = WM_APP + 1;
const STATUS: u32 = WM_APP + 2;
use std::time::Instant;
use windows::Win32::{
    System::{Power::SetSuspendState, Shutdown::LockWorkStation},
    UI::Shell::{IShellDispatch4, Shell},
};
const FRAME: u32 = WM_APP + 3;
const RESET: u32 = WM_APP + 4;
const SEARCH_SHOW: u32 = WM_APP + 5;
const SEARCH_BLUR: u32 = WM_APP + 6;
const SEARCH_READY: u32 = WM_APP + 7;
const SEARCH_CLOSE: u32 = WM_APP + 8;
const MINUTE: usize = 1;
const SCAN: usize = 2;
const DWELL: usize = 3;
const LEAVE: usize = 4;
const PREVIEW_DWELL: usize = 5;
const PREVIEW_EXIT: usize = 6;

static BAR: AtomicIsize = AtomicIsize::new(0);
static TASKBAR_CREATED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
fn notify(id: u32) {
    let h = BAR.load(Ordering::Relaxed);
    if h != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(h as _)), id, WPARAM(0), LPARAM(0));
        }
    }
}
unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let tb_created = TASKBAR_CREATED.load(Ordering::Relaxed);
        if tb_created != 0 && m == tb_created && h.0 as isize == BAR.load(Ordering::Relaxed) {
            crate::log::info("TaskbarCreated received; scheduling recovery");
            notify(TASKBAR_RECOVER);
            return LRESULT(0);
        }
        match m {
            taskbar::TRAY_MSG if h.0 as isize == BAR.load(Ordering::Relaxed) => {
                let event = (l.0 & 0xffff) as u32;
                if matches!(event, WM_RBUTTONUP | WM_LBUTTONUP | WM_CONTEXTMENU) {
                    notify(TRAY_CLICK);
                }
                return LRESULT(0);
            }
            WM_DROPFILES => {
                dock_items::drop_paths(w);
                return LRESULT(0);
            }
            SHELL_DOWNLOAD | SHELL_BIN | SHELL_STACK => {
                dock_items::acknowledge(w, l);
                let mask = match m {
                    SHELL_DOWNLOAD => 1,
                    SHELL_BIN => 2,
                    _ => 4,
                };
                let _ = PostMessageW(Some(h), REFRESH_TILES, WPARAM(mask), LPARAM(0));
                return LRESULT(0);
            }
            WM_ACTIVATE if w.0 & 0xffff == 0 && search::ours(h) => {
                let _ = PostMessageW(Some(h), SEARCH_BLUR, WPARAM(h.0 as _), LPARAM(0));
            }
            WM_CLOSE if settings::owns(h)=>{notify(settings::CLOSE);return LRESULT(0);}
            WM_CLOSE if explorer_quicklook::ours(h) => {
                notify(explorer_quicklook::CLOSE);
                return LRESULT(0);
            }
            WM_CLOSE if launchpad::ours(h) => {
                notify(launchpad::LAUNCHPAD_SHOW);
                return LRESULT(0);
            }
WM_MOUSEACTIVATE if settings::owns(h)||search::ours(h)||launchpad::ours(h)||explorer_quicklook::ours(h) => return LRESULT(MA_ACTIVATE as isize),
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_CLOSE if search::ours(h) => {
                notify(SEARCH_CLOSE);
                return LRESULT(0);
            }
            WM_CLOSE => {
                PostQuitMessage(0);
                return LRESULT(0);
            }
            WM_ENDSESSION if w.0 != 0 => {
                taskbar::restore();
                PostQuitMessage(0);
                return LRESULT(0);
            }
            WM_DISPLAYCHANGE if h.0 as isize==BAR.load(Ordering::Relaxed)=>{notify(RESET);notify(WALL_CHANGE);}
            WM_SETTINGCHANGE if h.0 as isize==BAR.load(Ordering::Relaxed)=>{
                notify(RESET);
                if w.0==SPI_SETDESKWALLPAPER.0 as usize{notify(WALL_CHANGE);}
            }
            WM_CAPTURECHANGED=>notify(CAPTURE_LOST),
WM_PAINT if settings::owns(h)=>{
    if GetUpdateRect(h,None,false).as_bool(){notify(settings::REDRAW);}
}
WM_DPICHANGED=>notify(RESET),
WM_TIMECHANGE if h.0 as isize==BAR.load(Ordering::Relaxed)=>notify(RESET),
            WM_POWERBROADCAST if h.0 as isize == BAR.load(Ordering::Relaxed) => match w.0 as u32 {
                PBT_APMSUSPEND => notify(POWER_SUSPEND),
                PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => notify(POWER_RESUME),
                _ => notify(UPDATE),
            },
            _ => (),
        }
        DefWindowProcW(h, m, w, l)
    }
}

fn motion() -> bool {
    let mut enabled = TRUE;
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut enabled).cast()),
            Default::default(),
        );
    }
    enabled.as_bool()
}
fn timer(h: HWND, id: usize, ms: u32) {
    unsafe {
        SetTimer(Some(h), id, ms, None);
    }
}
fn clock(h:HWND,pattern:&str)->String {
    let t = unsafe { GetLocalTime() };
    timer(
        h,
        MINUTE,
        if pattern.contains('s'){1000 - t.wMilliseconds as u32}else{60000 - t.wSecond as u32 * 1000 - t.wMilliseconds as u32},
    );
    let mut buf=[0u16;80];
    let n=unsafe{windows::Win32::Globalization::GetTimeFormatEx(None,Default::default(),Some(&t),&HSTRING::from(pattern),Some(&mut buf))};
    if n>1{return String::from_utf16_lossy(&buf[..n as usize-1]);}
    format!("{:02}:{:02}", t.wHour, t.wMinute)
}

fn sleep_pc() -> Result<()> {
    use windows::Win32::{Security::*, System::Threading::*};
    unsafe {
        let mut id = LUID::default();
        LookupPrivilegeValueW(None, SE_SHUTDOWN_NAME, &mut id)?;
        let mut token = HANDLE::default();
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token,
        )?;
        let result = (|| {
            let enable = TOKEN_PRIVILEGES {
                PrivilegeCount: 1,
                Privileges: [LUID_AND_ATTRIBUTES {
                    Luid: id,
                    Attributes: SE_PRIVILEGE_ENABLED,
                }],
            };
            let mut previous = TOKEN_PRIVILEGES::default();
            AdjustTokenPrivileges(
                token,
                false,
                Some(&enable),
                size_of::<TOKEN_PRIVILEGES>() as _,
                Some(&mut previous),
                Some(&mut 0),
            )?;
            let outcome = if SetSuspendState(false, false, false) {
                Ok(())
            } else {
                Err(Error::from_thread())
            };
            AdjustTokenPrivileges(token, false, Some(&previous), 0, None, None)?;
            outcome
        })();
        let _ = CloseHandle(token);
        result
    }
}
fn system(index: usize) {
    unsafe {
        match index {
            0 => {
                if let Ok(shell) = CoCreateInstance::<_, IShellDispatch4>(&Shell, None, CLSCTX_ALL)
                {
                    let _ = shell.ToggleDesktop();
                }
            }
            1 => {
                windows::Win32::UI::Shell::ShellExecuteW(
                    None,
                    w!("open"),
                    w!("taskmgr.exe"),
                    None,
                    None,
                    SW_SHOWNORMAL,
                );
            }
            2 => {
                let _ = LockWorkStation();
            }
            3 => {
                if let Err(e) = sleep_pc() {
                    report(&e.to_string());
                }
            }
            5 => notify(SETTINGS),
            6 => notify(launchpad::LAUNCHPAD_SHOW),
            _ => (),
        }
    }
}
#[derive(Clone)]
enum Popup {
    System,
    Application,
    Logo,
    Today,
    Stack,
}
impl Popup {
    fn rows(&self) -> &[&str] {
        match self {
            Self::System => &[
                "Show Desktop",
                "Task Manager",
                "Lock",
                "Sleep",
                "Quit",
                "Settings…",
                "Launchpad",
            ],
            Self::Logo => &["Choose Menu Logo…", "Reset Menu Logo"],
            _ => &[],
        }
    }
}

struct Ui {
    displays:display::Manager,
    settings:Option<settings::Settings>,
reveal_bound:bool,
    owner_screen:HWND,search_screen:HWND,
    focus_surface:bool,
    render_pending:bool,
    search: Option<search::Search>,
    launchpad: launchpad::Launchpad,
    explorer_ql: explorer_quicklook::ExplorerQuickLook,
    tiles: dock_items::Dock,
    today: Option<today::Today>,
    stack: Option<stacks::Stack>,
    app_panel: Option<app_menu::Menu>,
    front_menu: bool,
    entry: Option<input_box::Entry>,
    generation: u64,
    foreground: Option<(String, HWND)>,
    menu_scale: f32,
    tray: taskbar::Tray,
    bar: Panel,
    dock: Panel,
    menu: Panel,
    cards: Option<preview::Preview>,
    proxy: Option<minimize_anim::Proxy>,
    pacer: pacing::Pacer,
    g: Graphics,
    cfg: Config,
    status: status::Status,
    apps: Vec<apps::App>,
    title: String,
    old: String,
    time: String,
    fade: Spring,
    top: Spring,
    bottom: Spring,
    zoom: Spring,
    popup: Option<Popup>,
    open: bool,
    row: Option<usize>,
    anchor: f32,
    hover: Option<usize>,
    mouse: Option<f32>,
    edge: Option<HWND>,
    revealed: Option<HWND>,
    animations: bool,
    ticking: bool,
    bar_active: bool,
    bar_dirty: bool,
    previous: Instant,
    width: f32,
    height: f32,
    work: f32,
}

impl Ui {
    fn new() -> Result<Self> {
        let g = Graphics::new()?;
        let bar = Panel::new(&g, false)?;
        BAR.store(bar.h.0 as _, Ordering::Relaxed);
        let cfg = Config::load().map_err(|e| Error::new(E_FAIL, format!("config.toml: {e}")))?;
        let dock = Panel::new(&g, true)?;
        let mut ui = Self {
            displays:display::Manager::new(&cfg,bar.h),
            reveal_bound:false,settings:None,owner_screen:bar.h,search_screen:bar.h,focus_surface:true,render_pending:false,
            tiles: dock_items::Dock::new(bar.h, dock.h, &cfg.dock),
            today: None,
            stack: None,
            app_panel: None,
            front_menu: false,
            entry: None,
            generation: 0,
            foreground: None,
            menu_scale: 1.,
            search: (cfg.search || (cfg.quicklook && (cfg.dock.stacks || cfg.dock.downloads)))
                .then(|| search::Search::new(bar.h, &cfg)),
            launchpad: launchpad::Launchpad::new(&cfg),
            explorer_ql: explorer_quicklook::ExplorerQuickLook::new(cfg.explorer_space_quicklook),
            cards: if cfg.previews_enabled {
                Some(preview::Preview::new(&g)?)
            } else {
                None
            },
            proxy: if cfg.minimize_arc_enabled {
                minimize_anim::Proxy::new().ok()
            } else {
                None
            },
            status: status::Status::new(bar.h),
            time: clock(bar.h,&cfg.clock_format),
            tray: taskbar::Tray::new(bar.h),
            bar,
            dock,
            menu: Panel::new(&g, false)?,
            pacer: pacing::Pacer::new()?,
            cfg,
            apps: vec![],
            title: String::new(),
            old: String::new(),
            fade: Spring::default(),
            top: Spring::default(),
            bottom: Spring::default(),
            zoom: Spring::default(),
            popup: None,
            open: false,
            row: None,
            anchor: 0.,
            hover: None,
            mouse: None,
            edge: None,
            revealed: None,
            animations: motion(),
            ticking: false,
            bar_active: false,
            bar_dirty: false,
            previous: Instant::now(),
            width: 0.,
            height: 0.,
            work: 0.,
            g,
        };
        ui.metrics()?;
        ui.refresh();
        ui.explorer_ql.fullscreen(ui.displays.hidden);
        wallpaper_tint::request(&mut ui.displays,&ui.cfg);
        ui.bind_reveal();
        Ok(ui)
    }
    fn metrics(&mut self)->Result<()>{
        let old=self.g.dpi;
        self.displays()?;
        self.owner_screen=self.bar.h;
self.search_screen=self.bar.h;
        self.focus_surface=true;
        if old!=self.g.dpi{self.g.invalidate_icons();}
        self.g.accessibility(&self.cfg);
        {
            self.update_clock();
            self.animations = motion();
            self.time = clock(self.bar.h,&self.cfg.clock_format);
        }
        Ok(())
    }

    fn game_transition(&mut self){
        self.displays.check(&self.cfg);
        let full = (self.displays.hidden && self.search_screen==self.bar.h)||self.displays.rest_game(self.search_screen);
        if let Some(search)=&mut self.search{search.fullscreen(full);}
        self.explorer_ql.fullscreen(full || self.displays.hidden);
        if full { self.launchpad.close(); }
        if (self.displays.hidden&&self.owner_screen==self.bar.h)||self.displays.rest_game(self.owner_screen){
            self.dismiss_cards();
            if let Some(proxy)=&mut self.proxy{proxy.cancel();}
            self.menu.hide(); self.open=false; self.popup=None;self.stack=None;self.app_panel=None;
            self.mouse=None;self.hover=None;self.revealed=None;self.edge=None;
        }
    }

fn refresh(&mut self) {
self.game_transition();
        let end = self
            .apps
            .iter()
            .position(|a| a.tile.is_some())
            .unwrap_or(self.apps.len());
        let previous = self.apps.split_off(end);
        let name = apps::refresh(&mut self.apps, &self.cfg);
        self.tiles.append(&mut self.apps, &self.cfg, previous);
        if self.cfg.dock.menu {
            let front = unsafe { GetForegroundWindow() };
            if let Some(a) = self.apps.iter().find(|a| a.windows.contains(&front)) {
                self.foreground = Some((a.path.clone(), front));
            } else if apps::pid(front) != std::process::id() {
                self.foreground = None;
            }
        }
        if self.title != name {
            self.old = std::mem::replace(&mut self.title, name);
            self.fade = Spring::default();
        }
        self.g.sync(
            &self.apps,
            (self.cfg.size * self.cfg.max * self.displays.all.iter().map(|m|m.dpi).fold(self.g.dpi,f32::max)).ceil() as i32,
            &self.cfg,
        );
        if let Some(cards) = &mut self.cards {
            let held = cards.holds_lens();
            cards.sync(&self.apps);
            if held && !cards.visible() {
                self.mouse = None;
            }
        }
        self.hover = self.mouse.and_then(|x| self.hit(x));
    }
    fn hit(&self, x: f32) -> Option<usize> {
        self.apps
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| (a.center - x).abs().total_cmp(&(b.center - x).abs()))
            .filter(|(_, a)| (a.center - x).abs() <= a.size.x / 2. + 5.)
            .map(|(i, _)| i)
    }
    fn render(&mut self,bar:bool,dock:bool)->Result<()>{
        if self.bar.h!=self.displays.main{
            self.render_pending=true;self.bar_dirty|=bar;
            return Ok(());
        }
        self.render_main(bar,dock)
    }
    fn render_main(&mut self,bar:bool,dock:bool)->Result<()>{
        let now = Instant::now();
        let mut f = Frame {
            dt: if self.ticking {
                (now - self.previous).as_secs_f32().min(1. / 30.)
            } else {
                // Discard time spent blocked in GetMessage before integrating.
                self.previous = now;
                0.
            },
            motion: self.animations,
            active: false,
        };
        self.previous = now;
        if bar{f.step(&mut self.fade,1.,HOVER);self.bar_dirty=false;}
        self.each_display(&mut f,bar||self.bar_active,dock)?;
self.g.tint(self.displays.glass.current[0]);
        if let Some(h) = self.proxy.as_ref().and_then(|proxy| proxy.source()) {
            let target = self
                .apps
                .iter()
                .find(|a| a.windows.contains(&h))
                .map(|a| self.icon_rect(a));
            if let Some(proxy) = &mut self.proxy {
                if let Some(icon) = target {
                    proxy.tick(&mut f, icon);
                } else {
                    proxy.cancel();
                }
            }
        }
        let searched=self.draw_search(&mut f)?;
        let lp_drawn = self.launchpad.draw(&self.g, &mut f, self.width, self.work)?;
        let ql_drawn = self.explorer_ql.draw(&self.g, &mut f, self.width, self.work)?;
        if bar || dock || searched || lp_drawn || ql_drawn {
            self.g.commit()?;
        }
        if f.active {
            self.pacer.request()?;
        }
        self.ticking = f.active;
        Ok(())
    }
    fn paint_pair(&mut self,f:&mut Frame,bar:bool,dock:bool,pair:bool)->Result<()>{
        let changing=self.displays.glass.changing();
self.displays.glass.tick(f);
        let blocked=self.displays.hidden;
        let manual=self.displays.reveal.as_ref()==Some(&self.displays.screen.id);
        let bar=bar||blocked||changing;
self.bar_active=false;
        if bar && !(blocked&&self.top.x==0.) {
            self.g.tint(self.displays.glass.current[0]);

            let show = !blocked && (manual || !self.cfg.hide || self.revealed == Some(self.bar.h));
            let slide = f.step(&mut self.top, if show { 1. } else { 0. }, SLIDE);
            self.bar_active=self.top.x!=(if show{1.}else{0.})||self.fade.x!=1.;
let alpha = self.fade.x;
            let icon = match self.status.level {
                Some(v) if v > 0.66 => "\u{e995}",
                Some(v) if v > 0.33 => "\u{e994}",
                Some(v) if v > 0. => "\u{e993}",
                _ => "\u{e74f}",
            };
            let w = self.width;
let clock_width=self.clock_width();
let offset=clock_width-70.;
let start_y=(self.displays.screen.work.top-self.displays.screen.bounds.top)as f32/self.g.dpi;
            self.bar.draw(
                &self.g,
                0.,
                slide*start_y+(slide - 1.) * (self.g.bar_height() - 2. / self.g.dpi),
                w,
                self.g.bar_height(),
                0.,
                |g| {
                    g.pill(rect(0., 0., w, self.g.bar_height()), 0., self.g.opacity(self.cfg.opacity));
                    if !g.logo() {
                        g.text("\u{e8a9}", rect(6., 0., 34., self.g.bar_height()), 1., true, true);
                    }
                    g.text(
                        &self.old,
                        rect(46., 0., (w - 222.-offset).max(1.), self.g.bar_height()),
                        1. - alpha,
                        false,
                        false,
                    );
                    g.text(
                        &self.title,
                        rect(46., 0., (w - 222.-offset).max(1.), self.g.bar_height()),
                        alpha,
                        false,
                        false,
                    );
                    if self.cfg.search {
                        g.text("\u{e721}", rect(w - 165.-offset, 0., 32., self.g.bar_height()), 1., true, true);
                    }
                    if self.cfg.enabled("show_wifi"){g.text(
                        if self.status.wifi {
                            "\u{e701}"
                        } else {
                            "\u{eb5e}"
                        },
                        rect(w - 132.-offset, 0., 30., self.g.bar_height()),
                        1.,
                        true,
                        true,
                    );
                    }
                    if self.cfg.enabled("show_volume"){g.text(icon, rect(w - 100.-offset, 0., 30., self.g.bar_height()), 1., true, true);
                    }
                    if self.cfg.enabled("show_clock"){g.text(&self.time, rect(w - clock_width, 0., clock_width-8., self.g.bar_height()), 1., true, false);}
                },
            )?;
        }
        if bar && blocked && self.top.x==0.{self.bar.hide();}
        if dock && pair && !(blocked&&self.bottom.x==0.) {
            self.g.tint(self.displays.glass.current[1]);
            self.draw_dock(f)?;
            }
if blocked && pair && self.bottom.x==0.{self.dock.hide();}
        Ok(())
    }
    fn draw_dock(&mut self, f: &mut Frame) -> Result<()> {
        let n = self.apps.len() as f32;
        if n == 0. {
            self.dismiss_cards();
            self.dock.hide();
            return if self.focus_surface{self.draw_menu(f,self.work)}else{Ok(())};
        }
        let dpi = self.g.dpi;
        // During capture the target Dock cannot receive mouse dwell events.
let drag_over=self.displays.drag.as_ref().is_some_and(|drag|drag.target==self.dock.h);
let show=!self.displays.hidden && (drag_over||!self.cfg.hide||self.revealed==Some(self.dock.h)||self.displays.reveal.as_ref()==Some(&self.displays.screen.id));
        let slide = f.step(&mut self.bottom, if show { 1. } else { 0. }, SLIDE);
        let space = (self.width - 16.-2.*self.cfg.margin).max(24.);
        let base = self.cfg.size.min(space / n - 8.).max(8.);
        let pitch = base + 8.;
        let left = (self.width - pitch * n) * 0.5;
        let extra = (base * (self.cfg.max - 1.)).min(((space - n * pitch) / 3.).max(0.));
        let mut width = 16.;
        let mut height = base;
        for (i, a) in self.apps.iter_mut().enumerate() {
            // Lens samples fixed rest slots. Hit testing uses the animated centers.
            let distance = self.mouse.unwrap_or(f32::INFINITY) - left - (i as f32 + 0.5) * pitch;
            let target = base + extra * bell(distance, pitch * 2.6);
            if a.size.x == 0. {
                a.size.x = base;
            }
            let size = f.step(&mut a.size, target, HOVER);
            width += size + 8.;
            height = height.max(size + a.bounce.advance(f, !a.windows.is_empty()));
        }
        let x = (self.width - width) * 0.5;
        let mut pos = x + 12.;
        for a in &mut self.apps {
            a.center = pos + a.size.x * 0.5;
            pos += a.size.x + 8.;
        }
        // All coordinates below are DIPs in a single, bottom-aligned canvas.
        // Only a display, DPI or work-area change moves/resizes this HWND.
        let reserve = self.cfg.size * self.cfg.max + BOUNCE_HEADROOM + 20. + 36.*self.g.scale + self.cfg.margin;
        let origin = ((self.work - reserve) * dpi).floor() / dpi;
        let canvas = self.height - origin;
        let h = height + 20.;
        let y = canvas - 2. / dpi - slide * (self.height - self.work + self.cfg.margin + h - 2. / dpi);
        let radius = (base * 0.38).min(28.);
        self.hover = self.mouse.and_then(|cursor| self.hit(cursor));
        if self.focus_surface && let Some(cards) = &mut self.cards {
            if self.open
                || !show
                || (self.mouse.is_some()
                    && self.hover.is_none_or(|i| self.apps[i].windows.is_empty()))
            {
                cards.cancel();
            } else {
                cards.hover(self.hover.map(|i| &self.apps[i]), self.bar.h);
            }
        }
        let tip = if self.focus_surface && show && !self.open && !self.cards.as_ref().is_some_and(|c| c.visible()) {
            self.hover.map(|i| {
                let a = &self.apps[i];
                let tw = (a.name.chars().count() as f32 * 8. + 28.).clamp(52., 260.)*self.g.scale;
                let tw=tw.min(self.width);
let tx = (a.center - tw * 0.5).clamp(0., (self.width - tw).max(0.));
                rect(tx, y-36.*self.g.scale,tw,28.*self.g.scale)
            })
        } else {
            None
        };
        // Leave a straight two-physical-pixel sensor at the bottom when hidden.
        let edge = slide == 0.;
        let pill = rect(x, y, width, h);
        self.dock
            .clip_dock(dpi, pill, if edge { 0. } else { radius }, tip)?;
        self.dock
            .draw(&self.g, 0., origin, self.width, canvas, 0., |g| {
                if edge {
                    return;
                }
                g.pill(
                    rect(x + 0.5, y + 0.5, width - 1., h - 1.),
                    radius,
                    self.cfg.opacity,
                );
                for a in &self.apps {
                    let baseline = y + h - 12. - a.bounce.y;
                    if let Some(k) = &a.tile {
                        self.tiles.paint(g, a, baseline, k);
                    } else {
                        g.app(a, baseline);
                    }
                }
                if let (Some(t), Some(i)) = (tip, self.hover) {
                    let tw = t.right - t.left;
                    g.pill(rect(t.left + 0.5, t.top + 0.5, tw-1.,28.*self.g.scale-1.), 13., 0.82);
                    g.text(
                        &self.apps[i].name,
                        rect(t.left + 8., t.top, tw-16.,28.*self.g.scale),
                        1.,
                        true,
                        false,
                    );
                }
            })?;
        if !self.focus_surface{return Ok(());}
        if let Some(cards) = &mut self.cards {
            cards.draw(&self.g, f, &self.apps, self.width, origin + y)?;
        }
        self.draw_menu(f, origin + y)
    }
    fn draw_menu(&mut self, f: &mut Frame, bottom: f32) -> Result<()> {
        let Some(p) = &self.popup else {
            return Ok(());
        };
        let alpha = f.step(&mut self.zoom, if self.open { 1. } else { 0. }, 38.);
        if alpha == 0. && !self.open {
            self.menu.hide();
            self.tiles.watch(self.bar.h, None);
            self.stack = None;
            self.app_panel = None;
            self.popup = None;
            return Ok(());
        }
        let scale=(0.94+0.06*alpha)*self.g.scale.min((self.work-self.g.bar_height()-18.)/440.).max(0.6);
        self.menu_scale = scale;
        if matches!(p, Popup::Stack)
            && let Some(s) = &mut self.stack
        {
            return s.draw(
                &self.g,
                &mut self.menu,
                alpha,
                scale,
                self.anchor,
                bottom,
                self.width,
            );
        }
        if matches!(p, Popup::Today)
            && let Some(c) = &self.today
        {
            let w = 356.;
            let h = 468.;
            let x = (self.anchor - w / 2.).clamp(0., (self.width - w).max(0.));
            return self.menu.draw(&self.g, x, 32., w, h, 18., |g| {
                g.pill(
                    rect(0.5, 0.5, w - 1., h - 1.),
                    18.,
                    self.cfg.opacity.max(0.84) * alpha,
                );
                c.draw(g, 0., 0., alpha);
            });
        }
        if matches!(p, Popup::Application)
            && let Some(m) = &self.app_panel
        {
            let width = 294. * scale;
            let height = (m.rows.len() as f32 * 32. + 12.) * scale;
            let x = if self.front_menu {
                42.
            } else {
                (self.anchor - width / 2.).clamp(0., (self.width - width).max(0.))
            };
            let y = if self.front_menu {
                self.g.bar_height()+4.+(self.displays.screen.work.top-self.displays.screen.bounds.top)as f32/self.g.dpi
            } else {
                (bottom - height - 6.).max(30.)
            };
            return self.menu.draw(&self.g, x, y, width, height, 15., |g| {
                g.pill(rect(0.5, 0.5, width - 1., height - 1.), 15., 0.89 * alpha);
                m.draw(g, self.row, scale, alpha);
            });
        }
        let w = 190. * scale;
        let rows: Vec<&str> = if matches!(p, Popup::System) {
            p.rows()
                .iter()
                .copied()
                .enumerate()
                .filter(|(i, _)| {
                    (*i != 5 || self.cfg.enabled("settings_enabled"))
                        && (*i != 6 || self.cfg.launchpad_enabled)
                })
                .map(|(_, s)| s)
                .collect()
        } else {
            p.rows().to_vec()
        };
        let h = (rows.len() as f32 * 32. + 12.) * scale;
        let top = matches!(p, Popup::System | Popup::Logo);
        let x = if top {
            8.
        } else {
            (self.anchor - w / 2.).clamp(0., (self.width - w).max(0.))
        };
        let y = if top { self.g.bar_height()+4.+(self.displays.screen.work.top-self.displays.screen.bounds.top) as f32/self.g.dpi } else { bottom - h - 5. };
        self.menu.draw(&self.g, x, y, w, h, 13., |g| {
            g.pill(rect(0.5, 0.5, w - 1., h - 1.), 13., 0.83 * alpha);
            for (i, text) in rows.iter().enumerate() {
                let line = (6. + 32. * i as f32) * scale;
                if self.row == Some(i) {
                    g.pill(rect(6., line, w - 12., 31. * scale), 7., 0.96 * alpha);
                }
                g.text(
                    text,
                    rect(26., line, w - 34., 32. * scale),
                    alpha,
                    false,
                    false,
                );
            }
        })
    }
fn clock_width(&self)->f32{if self.cfg.enabled("show_clock"){((self.time.chars().count()as f32*9.+16.)*self.g.scale).clamp(70.,(self.width*0.42).max(70.))}else{70.}}
    fn local(&self, p: POINT, panel: &Panel) -> (f32, f32) {
        (
            (p.x - panel.bounds.left) as f32 / self.g.dpi,
            (p.y - panel.bounds.top) as f32 / self.g.dpi,
        )
    }
    fn icon_rect(&self, app: &apps::App) -> RECT {
        let dpi = self.g.dpi;
        let side = (app.size.x * dpi).round().max(1.) as i32;
        let left = self.dock.bounds.left + (app.center * dpi).round() as i32 - side / 2;
        let bottom = self.g.origin.y+((self.work - self.cfg.margin-12.) * dpi).round() as i32;
        RECT {
            left,
            top: bottom - side,
            right: left + side,
            bottom,
        }
    }
    fn window_action(&mut self, h: HWND, toggle: bool) {
        let Some(app) = self.apps.iter().find(|a| a.windows.contains(&h)) else {
            return;
        };
        let icon = self.icon_rect(app);
        let proxy = if self.animations && motion() {
            self.proxy.as_mut()
        } else {
            None
        };
        minimize_anim::invoke(proxy, h, &app.path, icon, toggle);
    }
    fn dismiss_cards(&mut self) {
        if let Some(cards) = &mut self.cards {
            cards.clear();
        }
        unsafe {
            let _ = KillTimer(Some(self.bar.h), PREVIEW_DWELL);
            let _ = KillTimer(Some(self.bar.h), PREVIEW_EXIT);
        }
    }
    fn preview_input(&mut self, m: u32, p: POINT) {
        let Some(cards) = &mut self.cards else {
            return;
        };
        if m == WM_MOUSELEAVE {
            timer(self.bar.h, PREVIEW_EXIT, 170);
            timer(self.bar.h, LEAVE, 420);
            return;
        }
        unsafe {
            let _ = KillTimer(Some(self.bar.h), LEAVE);
            let _ = KillTimer(Some(self.bar.h), PREVIEW_EXIT);
            let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as _,
                dwFlags: TME_LEAVE,
                hwndTrack: cards.hwnd(),
                ..Default::default()
            });
        }
        cards.enter();
        if m == WM_LBUTTONUP
            && let Some(action) = cards.click(p, self.g.dpi, &self.apps)
        {
            use preview::Action::*;
            match action {
                Activate(h) => self.window_action(h, false),
                Minimize(h) => self.window_action(h, true),
                Close(h) => {
                    if let Some(a) = self.apps.iter().find(|a| a.windows.contains(&h)) {
                        apps::close(h, &a.path, false);
                    }
                }
            }
            self.open = false;
            self.mouse = None;
            self.hover = None;
            timer(self.bar.h, LEAVE, 420);
        }
    }
    fn pointer(&mut self, h: HWND, m: u32, p: POINT) {
        unsafe {
            if self.cards.as_ref().is_some_and(|cards| cards.owns(h)) {
                self.preview_input(m, p);
                return;
            }
            if m == WM_MOUSELEAVE {
                // A queued leave can arrive after re-entry during a rapid sweep.
                let mut current = POINT::default();
                if GetCursorPos(&mut current).is_ok() && WindowFromPoint(current) == h {
                    self.pointer(h, WM_MOUSEMOVE, current);
                    return;
                }
                if self.edge == Some(h) {
                    let _ = KillTimer(Some(self.bar.h), DWELL);
                    self.edge = None;
                }
                if h == self.dock.h {
                    if let Some(cards) = &mut self.cards {
                        cards.hover(None, self.bar.h);
                        if cards.visible() {
                            timer(self.bar.h, PREVIEW_EXIT, 170);
                        }
                    }
                    // Keep the card's bottom fixed while crossing the short gap.
                    if !self.cards.as_ref().is_some_and(|c| c.holds_lens()) {
                        self.hover = None;
                        self.mouse = None;
                    }
                }
                if h == self.menu.h {
                    self.row = None;
                    if let Some(s) = &mut self.stack {
                        s.release();
                    }
                }
                timer(self.bar.h, LEAVE, 420);
                return;
            }
            let _ = KillTimer(Some(self.bar.h), LEAVE);
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as _,
                dwFlags: TME_LEAVE,
                hwndTrack: h,
                ..Default::default()
            };
            if TrackMouseEvent(&mut track).is_err() {
                self.hover = None;
                self.mouse = None;
                self.edge = None;
                timer(self.bar.h, LEAVE, 420);
                return;
            }
            if h == self.dock.h {
                let _ = KillTimer(Some(self.bar.h), PREVIEW_EXIT);
            } else {
                self.dismiss_cards();
                self.mouse = None;
                self.hover = None;
            }
            if self.cfg.hide && self.displays.reveal.as_ref()!=Some(&self.displays.screen.id) && h != self.menu.h && self.revealed != Some(h) {
                if self.edge != Some(h) {
                    self.edge = Some(h);
                    timer(self.bar.h, DWELL, self.cfg.dwell);
                }
                return;
            }
            let left = m == WM_LBUTTONUP;
            let right = m == WM_RBUTTONUP;
            if h == self.menu.h {
                if matches!(self.popup, Some(Popup::System)) {
                    let y = self.local(p, &self.menu).1 / self.menu_scale;
                    self.row = (y >= 6.).then_some(((y - 6.) / 32.) as usize);
                    if left
                        && self.open
                        && let Some(i) = self.row
                    {
                        self.open = false;
                        let target = if !self.cfg.enabled("settings_enabled") && i == 5 {
                            if self.cfg.launchpad_enabled { 6 } else { return; }
                        } else if i == 6 && !self.cfg.launchpad_enabled {
                            return;
                        } else {
                            i
                        };
                        system(target);
                    }
                } else {
                    self.popup_input(m, p);
                }
                return;
            }
            if left || right {
                self.open = false;
            }
            if h == self.bar.h {
                let cursor = self.local(p, &self.bar).0;
                if right && cursor < 42. && self.cfg.dock.icons {
                    self.present(Popup::Logo, 10.);
                    return;
                }
                if left && self.cfg.enabled("show_clock") && cursor >= self.width-self.clock_width() && self.cfg.dock.today {
                    self.show_today();
                    return;
                }
                if (left || right)
                    && self.cfg.dock.menu
                    && (42. ..self.width-98.-self.clock_width()).contains(&cursor)
                    && let Some((path, win)) = self.foreground.clone()
                {
                    self.show_app(path, Some(win), true, 40.);
                    return;
                }
                if left
                    && self.cfg.search
                    && (self.width-95.-self.clock_width() ..self.width-63.-self.clock_width()).contains(&self.local(p, &self.bar).0)
                {
                    notify(SEARCH_SHOW);
                    return;
                }
                if self.local(p, &self.bar).0 < 42. && (left || right) {
                    self.present(Popup::System, 8.);
                    self.open = true;
                    self.row = None;
                }
            } else if h == self.dock.h {
                let x = self.local(p, &self.dock).0;
                self.mouse = Some(x);
                self.hover = self.hit(x);
                if let Some(i) = self.hover {
                    if left || right {
                        self.dismiss_cards();
                    }
                    if (left || right)
                        && let Some(tile) = self.apps[i].tile.clone()
                    {
                        self.mouse = None;
                        self.hover = None;
                        self.tile_click(tile, i, right);
                        return;
                    }
                    if left {
                        self.mouse = None;
                        self.hover = None;
                        if let Some(&win) = self.apps[i].windows.first() {
                            self.window_action(win, GetForegroundWindow() == win);
                        } else {
                            let args = self
                                .cfg
                                .dock
                                .arguments
                                .then(|| self.cfg.option("launch_args", &self.apps[i].path))
                                .flatten();
                            self.apps[i].launch(args);
                        }
                    }
                    if right {
                        let a = &self.apps[i];
                        self.anchor = (self.dock.bounds.left-self.g.origin.x) as f32 / self.g.dpi + a.center;
                        self.show_app(
                            a.path.clone(),
                            a.windows.first().copied(),
                            false,
                            self.anchor,
                        );
                        self.open = true;
                        self.row = None;
                    }
                }else if right && self.cfg.enabled("settings_enabled"){notify(SETTINGS);}
            }
        }
    }
    fn message(&mut self, msg: &MSG) -> Result<()> {
        if msg.message==SEARCH_SHOW||msg.message==WM_HOTKEY&&msg.wParam.0==search::HOTKEY as usize{self.search_screen=self.bar.h;}
if msg.message==WM_MOUSEMOVE && self.entry.is_some(){return Ok(());}
if msg.message==CAPTURE_LOST{if unsafe{GetCapture()}.is_invalid(){self.cancel_drag();}return Ok(());}
let h = msg.hwnd;
        let mut bar = false;
        let mut dock = false;
        if let Some(search) = &mut self.search
            && search.message(msg, &self.g, &self.apps, self.displays.hidden)?
        {
            if self.ticking {
                return Ok(());
            }
            return self.render(false, false);
        }
        if self.explorer_ql.owns(msg.hwnd) && self.explorer_ql.message(msg, &self.g) {
            if self.ticking {
                return Ok(());
            }
            return self.render(false, false);
        }
        if self.launchpad.owns(msg.hwnd) {
            let (handled, rename) = self.launchpad.message(msg, &self.g, self.bar.h);
            if let Some((fidx, current)) = rename {
                self.entry = input_box::Entry::new(
                    input_box::Field::FolderRename(fidx),
                    "Rename Folder",
                    &current,
                    self.g.dpi,
                )
                .ok();
            }
            if handled {
                if self.ticking {
                    return Ok(());
                }
                return self.render(false, false);
            }
        }
        match msg.message {
            launchpad::LAUNCHPAD_SHOW if self.cfg.launchpad_enabled && !self.displays.hidden => {
                let installed: Vec<String> = self
                    .apps
                    .iter()
                    .filter(|a| a.tile.is_none())
                    .map(|a| a.path.clone())
                    .collect();
                self.launchpad.open(&self.g, &installed)?;
                bar = true;
                dock = true;
            }
            explorer_quicklook::TRIGGER if !self.displays.hidden => {
                self.explorer_ql.trigger(&self.g)?;
                bar = true;
                dock = true;
            }
            explorer_quicklook::CLOSE => {
                self.explorer_ql.close();
                bar = true;
                dock = true;
            }
            explorer_quicklook::READY => {
                self.explorer_ql.ready(&self.g);
                bar = true;
                dock = true;
            }
            REFRESH_TILES => {
                self.tiles.pending |= msg.wParam.0 as u8;
                timer(self.bar.h, DEBOUNCE, 130);
                return Ok(());
            }
            DOCK_READY => {
                self.receive();
                dock = true;
            }
            PIN_FOLDER => {
                self.handle_drop();
                dock = true;
            }
            input_box::ACCEPT => {
                self.accept();
notify(settings::REDRAW);
                bar = true;
                dock = true;
            }
            input_box::DISMISS => {
                self.entry = None;
                dock = true;
            }
            WM_HOTKEY if msg.wParam.0 == stacks::PREVIEW as usize => {
                self.stack_preview();
                dock = true;
            }
            WALL_CHANGE=>{wallpaper_tint::request(&mut self.displays,&self.cfg);return Ok(());}
            TINT_READY=>{
                while let Ok((id,colors))=self.displays.responses.try_recv(){
                    if id==self.displays.serial{self.displays.colors(&colors,[wallpaper_tint::rgb(self.cfg.fallback);2]);}
                }
                bar=true;dock=true;
            }
            WM_HOTKEY if msg.wParam.0==REVEAL as usize=>{
                self.displays.reveal=Some(self.displays.screen.id.clone());
                self.displays.check(&self.cfg);
                timer(self.displays.main,REVEAL_END,2200);
                bar=true;dock=true;
            }
            FRAME => {
                self.pacer.received();
                if !self.ticking {
                    return Ok(());
                }
                bar = self.bar_active || self.bar_dirty;
                dock = true;
            }
            UPDATE => {
                
                timer(self.bar.h, SCAN, 65);
                return Ok(());
            }
            TASKBAR_RECOVER => {
                crate::log::info("Applying TaskbarCreated recovery");
                taskbar::reapply(self.cfg.taskbar);
                self.tray.restore();
                if !self.displays.hidden {
                    self.bar.raise_topmost();
                    self.dock.raise_topmost();
                }
                self.displays.raise_z_order();
                self.refresh();
                bar = true;
                dock = true;
            }
            POWER_SUSPEND => {
                crate::log::info("System suspending; clearing transient timers and overlays");
                unsafe {
                    for id in [DWELL, LEAVE, PREVIEW_DWELL, PREVIEW_EXIT, REVEAL_END] {
                        let _ = KillTimer(Some(self.bar.h), id);
                    }
                }
                self.cancel_drag();
                self.dismiss_cards();
                if let Some(p) = &mut self.proxy {
                    p.cancel();
                }
                self.open = false;
                self.edge = None;
                self.revealed = None;
                return Ok(());
            }
            POWER_RESUME => {
                crate::log::info("System resumed; refreshing clock, displays, status, and wallpaper tint");
                self.metrics()?;
                self.status.update(true);
                wallpaper_tint::request(&mut self.displays, &self.cfg);
                notify(settings::REDRAW);
                self.refresh();
                bar = true;
                dock = true;
            }
            TRAY_CLICK => {
                match self.tray.menu(self.cfg.enabled("settings_enabled")) {
                    taskbar::TrayAction::RestoreAndQuit => {
                        crate::log::info("Tray requested restore taskbar & quit");
                        taskbar::restore();
                        unsafe { PostQuitMessage(0); }
                        return Ok(());
                    }
                    taskbar::TrayAction::Show => {
                        self.displays.reveal = Some(self.displays.screen.id.clone());
                        self.displays.check(&self.cfg);
                        self.bar.raise_topmost();
                        self.dock.raise_topmost();
                        self.displays.raise_z_order();
                        timer(self.displays.main, REVEAL_END, 2200);
                        bar = true;
                        dock = true;
                    }
                    taskbar::TrayAction::Settings => {
                        notify(SETTINGS);
                        return Ok(());
                    }
                    taskbar::TrayAction::Quit => {
                        unsafe { PostQuitMessage(0); }
                        return Ok(());
                    }
                    taskbar::TrayAction::None => return Ok(()),
                }
            }
            RESET => {
                self.metrics()?;
notify(settings::REDRAW);
                self.refresh();
                bar = true;
                dock = true;
            }
            STATUS => {
                self.status.update(msg.wParam.0 != 0);
                bar = true;
            }
            WM_TIMER => {
                let id = msg.wParam.0;
                unsafe {
                    let _ = KillTimer(Some(h), id);
                }
                match id {
                    DEBOUNCE => {
                        if self.tiles.pending & 4 != 0
                            && self.open
                            && let Some(s) = &mut self.stack
                        {
                            self.generation += 1;
                            s.id = self.generation;
                            self.tiles.request(Work::Stack(s.folder.clone(), s.id));
                        }
                        self.tiles.flush();
                        return Ok(());
                    }
                    launchpad::FOLDER_DWELL => {
                        if self.launchpad.on_dwell() {
                            dock = true;
                        }
                    }
                    MINUTE => {
                        self.update_clock();
                        dock = self.cfg.dock.clock
                            || self.cfg.dock.calendar
                            || matches!(self.popup, Some(Popup::Today));
                        self.time = clock(h,&self.cfg.clock_format);
                        bar = true;
                    }
                    SCAN => {
                        self.refresh();
                        bar = true;
                        dock = true;
                    }
                    PREVIEW_DWELL if !self.displays.hidden && !self.open => {
                        let mut point = POINT::default();
                        if unsafe { GetCursorPos(&mut point) }.is_ok()
                            && unsafe { WindowFromPoint(point) } == self.dock.h
                        {
                            let x = self.local(point, &self.dock).0;
                            let app = self.hit(x).map(|i| &self.apps[i]);
                            if let Some(cards) = &mut self.cards {
                                cards.dwell(app, self.bar.h);
                            }
                            dock = true;
                        } else if let Some(cards) = &mut self.cards {
                            cards.hover(None, self.bar.h);
                        }
                    }
                    PREVIEW_EXIT => {
                        let mut point = POINT::default();
                        if let Some(cards) = &mut self.cards {
                            let current = unsafe {
                                let _ = GetCursorPos(&mut point);
                                WindowFromPoint(point)
                            };
                            if current != self.dock.h && !cards.owns(current) {
                                cards.cancel();
                                self.mouse = None;
                                self.hover = None;
                                dock = true;
                            }
                        }
                    }
                    DWELL if self.edge.is_some() => {
                        let mut point = POINT::default();
                        unsafe {
                            let _ = GetCursorPos(&mut point);
                        }
                        if Some(unsafe { WindowFromPoint(point) }) == self.edge {
                            self.revealed = self.edge;
                            bar = true;
                            dock = true;
                        }
                    }
REVEAL_END=>{
self.displays.reveal=None;
self.game_transition();
bar=true;dock=true;
}
LEAVE => {
                        let mut p = POINT::default();
                        if unsafe { GetCursorPos(&mut p) }.is_ok() {
                            let current = unsafe { WindowFromPoint(p) };
                            if [self.dock.h, self.menu.h, self.bar.h].contains(&current)
                                || self.cards.as_ref().is_some_and(|c| c.owns(current))
                            {
                                self.pointer(current, WM_MOUSEMOVE, p);
                                if !self.ticking {
                                    return self.render(true, true);
                                }
                                return Ok(());
                            }
                        }
                        if let Some(cards) = &mut self.cards {
                            cards.cancel();
                        }
                        self.mouse = None;
                        self.hover = None;
                        self.open = false;
                        self.revealed = None;
                        
                        bar = true;
                        dock = true;
                    }
                    _ => (),
                }
            }
            WM_MOUSEMOVE | WM_MOUSELEAVE | WM_LBUTTONUP | WM_RBUTTONUP | WM_LBUTTONDOWN
                if !self.displays.hidden =>
            {
                // Use current physical screen coordinates for coalesced moves.
                // Button actions retain their original event coordinates.
                let mut point = msg.pt;
                if msg.message == WM_MOUSEMOVE {
                    unsafe {
                        let _ = GetCursorPos(&mut point);
                        if WindowFromPoint(point) != h {
                            self.pointer(h, WM_MOUSELEAVE, point);
                            return if self.ticking {
                                Ok(())
                            } else {
                                self.render(false, true)
                            };
                        }
                    }
                }
                self.pointer(h, msg.message, point);
                dock = true;
            }
            _ => return Ok(()),
        }
        if self.ticking && msg.message != FRAME {
            self.bar_dirty |= bar;
            return Ok(());
        }
        self.render(bar, dock)?;
        Ok(())
    }
}
fn report(s: &str) {
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(s),
            w!("Frostbar"),
            MB_OK | MB_ICONERROR,
        );
    }
}
fn start() -> Result<()> {
    unsafe {
        let tb_msg = RegisterWindowMessageW(w!("TaskbarCreated"));
        TASKBAR_CREATED.store(tb_msg, Ordering::Relaxed);
        let wc = WNDCLASSW {
            hInstance: GetModuleHandleW(None)?.into(),
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpfnWndProc: Some(proc),
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 {
            return Err(Error::from_thread());
        }
        let mut ui = Ui::new()?;
        let _taskbar = taskbar::Guard::install(ui.cfg.taskbar)?;
        crate::log::info(&format!(
            "Frostbar started (taskbar_mode={})",
            ui.cfg.value("taskbar_mode", "none")
        ));
        ui.metrics()?;
        ui.refresh();
        let _hooks = apps::Hooks::listen(ui.bar.h)?;
        ui.render(true, true)?;
        let mut msg = MSG::default();
        loop {
            let result = GetMessageW(&mut msg, None, 0, 0).0;
            if result < 0 {
                return Err(Error::from_thread());
            }
            if result == 0 {
                return Ok(());
            }
            if ui.entry.as_ref().is_some_and(|e| e.key(&msg)) {
                continue;
            }
            if ui
                .search
                .as_mut()
                .is_some_and(|s| s.intercept(&msg, ui.g.dpi))
            {
                if !ui.ticking {
                    ui.render(false, false)?;
                }
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
            ui.route(&msg)?;
        }
    }
}

impl Drop for Ui {
    fn drop(&mut self) {
        let _=unsafe{UnregisterHotKey(Some(self.bar.h),REVEAL)};
BAR.store(0, Ordering::Relaxed);
        self.dismiss_cards();
        if let Some(p) = &mut self.proxy {
            p.cancel();
        }
        self.menu.hide();
        self.dock.hide();
        self.bar.hide();
    }
}
struct SingleInstance(HANDLE);
impl SingleInstance {
    fn acquire() -> Result<Option<Self>> {
        use windows::Win32::System::Threading::CreateMutexW;
        unsafe {
            let handle = CreateMutexW(None, true, w!("Local\\Frostbar.SingleInstance"))?;
            if GetLastError() == ERROR_ALREADY_EXISTS {
                let _ = CloseHandle(handle);
                return Ok(None);
            }
            Ok(Some(Self(handle)))
        }
    }
}
impl Drop for SingleInstance {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

pub fn run() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.iter().any(|arg| arg == "--restore-taskbar") {
        crate::log::info("Running --restore-taskbar");
        if let Err(e) = taskbar::recover() {
            crate::log::error(&format!("--restore-taskbar failed: {e}"));
            report(&e.to_string());
        }
        return;
    }
    if let Some((parent_pid, saved_state)) = taskbar::parse_watchdog_args(&args) {
        if let Err(e) = taskbar::run_watchdog(parent_pid, &saved_state) {
            crate::log::error(&format!("Watchdog failed: {e}"));
        }
        return;
    }
    let _instance = match SingleInstance::acquire() {
        Ok(Some(guard)) => guard,
        Ok(None) => {
            crate::log::info("Duplicate instance detected; exiting");
            return;
        }
        Err(e) => {
            crate::log::error(&format!("Single-instance mutex error: {e}"));
            report(&e.to_string());
            return;
        }
    };
    std::panic::set_hook(Box::new(|info| {
        crate::log::error(&format!("PANIC: {info}"));
        taskbar::restore();
        notify(WM_CLOSE);
        let _ = std::fs::write(
            std::env::temp_dir().join("Frostbar-panic.txt"),
            info.to_string(),
        );
    }));
    unsafe {
        if let Err(e) = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
            && !AreDpiAwarenessContextsEqual(
                GetThreadDpiAwarenessContext(),
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
            )
            .as_bool()
        {
            crate::log::error(&format!("DPI awareness failed: {e}"));
            report(&e.to_string());
            return;
        }
        if let Err(e) = CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok() {
            crate::log::error(&format!("CoInitializeEx failed: {e}"));
            report(&e.to_string());
            return;
        }
        let result = std::panic::catch_unwind(start);
        CoUninitialize();
        match result {
            Ok(Ok(())) => crate::log::info("Frostbar exited cleanly"),
            Ok(Err(e)) => {
                crate::log::error(&format!("Startup/runtime error: {e}"));
                report(&e.to_string());
            }
            Err(_) => {
                crate::log::error("Frostbar closed after an unexpected panic");
                report("Frostbar closed after an unexpected error.");
            }
        }
    }
}
