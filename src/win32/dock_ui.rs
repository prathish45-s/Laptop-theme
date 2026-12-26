use super::*;
use dock_items::{Data, Tile, Work};
use input_box::{Entry, Field};
use std::path::{Path, PathBuf};

impl Ui {
    pub(super) fn present(&mut self, popup: Popup, at: f32) {
        self.dismiss_cards();
        self.mouse = None;
        self.hover = None;
        self.row = None;
        self.anchor = at;
        self.open = true;
        if let Some(s) = &mut self.stack {
            s.release();
        }
        self.tiles.watch(self.bar.h, None);
        if !matches!(popup, Popup::Stack) {
            self.stack = None;
        }
        if !matches!(popup, Popup::Application) {
            self.app_panel = None;
        }
        self.popup = Some(popup);
    }
    pub(super) fn show_today(&mut self) {
        if !self.cfg.dock.today {
            dock_items::open(Path::new("ms-settings:dateandtime"));
            return;
        }
        let path = self.cfg.directory().join("events.json");
        match today::Today::load(path) {
            Ok(calendar) => {
                self.today = Some(calendar);
                self.present(Popup::Today, self.width - 194.);
                self.revealed = Some(self.bar.h);
            }
            Err(e) => report(&format!("Cannot open events.json: {e}")),
        }
    }
    pub(super) fn show_app(&mut self, path: String, win: Option<HWND>, top: bool, at: f32) {
        if self.cfg.dock.menu && self.cfg.dock.recent {
            self.tiles.request(Work::Recent(path.clone()));
        }
        self.app_panel = Some(app_menu::Menu::new(path, win, &self.cfg, top));
        self.front_menu = top;
        self.present(Popup::Application, at);
    }

    pub(super) fn show_folder(&mut self, path: PathBuf, pin: bool, x: f32) {
        self.generation += 1;
        self.tiles
            .request(Work::Stack(path.clone(), self.generation));
        self.stack = Some(stacks::Stack::new(
            path,
            pin,
            self.generation,
            self.cfg.quicklook,
        ));
        self.present(Popup::Stack, x);
        if let Some(s) = &self.stack {
            self.tiles.watch(self.bar.h, Some(&s.folder));
        }
    }
    pub(super) fn tile_click(&mut self, t: Tile, i: usize, right: bool) {
        let x = self.apps[i].center;
        let _ = unsafe { KillTimer(Some(self.bar.h), LEAVE) };
        match t {
            Tile::Clock => dock_items::open(std::path::Path::new("ms-clock:")),
            Tile::Calendar => self.show_today(),
            Tile::Recycle => dock_items::open(Path::new("shell:RecycleBinFolder")),
            Tile::Downloads(p) | Tile::Stack(p) => {
                let pin = self.tiles.downloads.as_ref() != Some(&p);
                if right {
                    dock_items::open(&p);
                } else {
                    self.show_folder(p, pin, x);
                }
            }
        }
    }
    pub(super) fn update_clock(&mut self) {
        let t = unsafe { GetLocalTime() };
        if let Some(today) = &mut self.today {
            today.midnight(today::Date::now());
        }
        self.tiles.now = t;
    }
    pub(super) fn receive(&mut self) {
        while let Some(event) = self.tiles.receive() {
            match event {
                Data::Downloads(n) => self.tiles.badge = n,
                Data::Bin(n) => self.tiles.bin = n,
                Data::Stack(id, content) => {
                    if let Some(stack) = &mut self.stack
                        && stack.id == id
                        && self.open
                    {
                        stack.ready(content, &self.g);
                    }
                }
                Data::Recent(path, files) => {
                    if let Some(m) = &mut self.app_panel
                        && m.path == path
                        && self.open
                    {
                        m.update(files);
                    }
                }
            }
        }
    }
    fn edit(&mut self, field: Field, title: &str, initial: &str) {
        self.open = false;
        match Entry::new(field, title, initial, self.g.dpi) {
            Ok(form) => self.entry = Some(form),
            Err(e) => report(&e.to_string()),
        }
    }
    pub(super) fn accept(&mut self) {
        let Some(form) = self.entry.take() else {
            return;
        };
        let text = form.value();
        match &form.field {
            Field::Setting(key)=>{if let Some(s)=&mut self.settings{s.edit(key,&text);}}
Field::Args(path) => {
                if let Err(e) = self.cfg.customize("launch_args", path, text.trim()) {
                    report(&e.to_string());
                }
            }
            Field::FolderRename(idx) => {
                self.launchpad.rename_folder(*idx, &text);
            }
            Field::Event(date, index) => {
                let Some(evt) = today::Event::from_text(*date, &text) else {
                    let date = *date;
                    let id = *index;
                    drop(form);
                    report("Enter a title with an optional valid HH:MM time.");
                    self.edit(Field::Event(date, id), "Event", &text);
                    return;
                };
                if let Some(c) = &mut self.today {
                    if let Err(e) = c.write(*index, Some(evt)) {
                        report(&e.to_string());
                    }
                    self.present(Popup::Today, self.width - 194.);
                }
            }
        }
    }
    fn calendar_input(&mut self, x: f32, y: f32) {
        let Some(c) = &mut self.today else {
            return;
        };
        match c.click(x, y) {
            today::Action::Stay => (),
            today::Action::Close => self.open = false,
            today::Action::Add(d) => self.edit(
                Field::Event(d, None),
                &format!("New Event   ·   {}", d.stamp()),
                "",
            ),
            today::Action::Edit(i) => {
                let d = c.events[i].date;
                let label = c.events[i].label();
                self.edit(
                    Field::Event(d, Some(i)),
                    &format!("Edit Event   ·   {}", d.stamp()),
                    &label,
                )
            }
            today::Action::Delete(i) => unsafe {
                let t = HSTRING::from(format!("Delete “{}”?", c.events[i].title));
                if MessageBoxW(None, &t, w!("Remove Event"), MB_YESNO | MB_DEFBUTTON2) == IDYES
                    && let Err(e) = c.write(Some(i), None)
                {
                    report(&e.to_string());
                }
            },
        }
    }
    pub(super) fn custom_icon(&mut self, key: &str, path: &str, reset: bool) {
        let value = if reset {
            String::new()
        } else {
            let Some(p) = app_menu::choose(self.bar.h) else {
                return;
            };
            if self.g.custom(&p, 128).is_err() {
                report("This icon could not be decoded. Choose a PNG, ICO or SVG with a viewBox.");
                return;
            }
            p
        };
        if let Err(e) = self.cfg.customize(key, path, &value) {
            report(&e.to_string());
            return;
        }
        self.g.invalidate_icons();
        self.refresh();
        self.bar_dirty = true;
    }
    fn app_action(&mut self, action: app_menu::Item) {
        use app_menu::Item::*;
        let Some(menu) = &self.app_panel else {
            return;
        };
        let path = menu.path.clone();
        let win = menu.win.filter(|h| apps::same(*h, &path));
        self.open = false;
        match action {
Preferences=>notify(SETTINGS),
Pin => {
                if let Err(e) = self.cfg.toggle(&path) {
                    report(&e.to_string());
                }
                self.refresh();
            }
            Reveal => app_menu::reveal(Path::new(&path)),
            New => {
                let opts = if self.cfg.dock.arguments {
                    self.cfg.option("launch_args", &path)
                } else {
                    None
                };
                if let Some(a) = self.apps.iter_mut().find(|a| a.path == path) {
                    a.launch(opts);
                } else {
                    apps::App::new(path).launch(opts);
                }
            }
            Args => {
                let args = self
                    .cfg
                    .option("launch_args", &path)
                    .unwrap_or_default()
                    .to_owned();
                let title = format!(
                    "Launch Options   ·   {}",
                    Path::new(&path)
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                );
                self.edit(Field::Args(path), &title, &args);
            }
            Icon | ResetIcon => self.custom_icon("app_icons", &path, matches!(action, ResetIcon)),
            Top => {
                if let Some(h) = win {
                    app_menu::toggle_top(h, &path);
                }
            }
            Quit => {
                if let Some(h) = win {
                    apps::close(h, &path, false);
                }
            }
            QuitAll => {
                if let Some(app) = self.apps.iter().find(|a| a.path == path) {
                    for &h in &app.windows {
                        apps::close(h, &path, false);
                    }
                }
            }
            Force => {
                if let Some(h) = win
                    && unsafe {
                        MessageBoxW(
                            None,
                            &HSTRING::from(format!("Force quit {path}? Unsaved work may be lost.")),
                            w!("Force Quit"),
                            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
                        )
                    } == IDYES
                {
                    apps::close(h, &path, true);
                }
            }
            File(p) => dock_items::open(&p),
            Volume | Status => self.open = true,
        }
    }
    fn stack_action(&mut self, choice: stacks::Choice) {
        match choice {
            stacks::Choice::Stay => return,
            stacks::Choice::Look(p) => {
                if let Some(s) = self.search.as_mut()
                    && let Err(e) = s.stack_look(&self.g, p)
                {
                    report(&e.to_string());
                }
            }
            stacks::Choice::Open(p) => dock_items::open(&p),
            stacks::Choice::Remove => {
                if let Some(s) = &self.stack
                    && s.removable
                {
                    if let Err(e) = self.cfg.folder(&s.folder.to_string_lossy(), false) {
                        report(&e.to_string());
                    }
                    self.refresh();
                }
            }
        }
        self.open = false;
        if let Some(stack) = &mut self.stack {
            stack.release();
        }
    }
    pub(super) fn stack_preview(&mut self) {
        if self.open
            && matches!(self.popup, Some(Popup::Stack))
            && let Some(p) = self.stack.as_ref().and_then(stacks::Stack::selected)
        {
            self.stack_action(stacks::Choice::Look(p));
        }
    }
    pub(super) fn popup_input(&mut self, m: u32, point: POINT) {
        if !self.open {
            return;
        }
        let (x, y) = self.local(point, &self.menu);
        let left = m == WM_LBUTTONUP;
        match self.popup {
            Some(Popup::Today) => {
                if left {
                    self.calendar_input(x, y);
                }
            }
            Some(Popup::Stack) => {
                if let Some(s) = &mut self.stack {
                    let choice = s.pointer(self.menu.h, x, y, m == WM_RBUTTONUP);
                    if left || m == WM_RBUTTONUP {
                        self.stack_action(choice);
                    }
                }
            }
            Some(Popup::Application) => {
                let Some(menu) = &mut self.app_panel else {
                    return;
                };
                let row = (y >= 6.).then_some(((y - 6.) / 32.) as usize);
                self.row = row;
                let Some((_, cmd)) = row.and_then(|i| menu.rows.get(i)).cloned() else {
                    return;
                };
                if matches!(cmd, app_menu::Item::Volume) {
                    if (left
                        || m == WM_LBUTTONDOWN
                        || (m == WM_MOUSEMOVE && unsafe { GetKeyState(VK_LBUTTON.0 as _) } < 0))
                        && let Some(mixer) = &mut menu.mixer
                    {
                        mixer.slide(x);
                    }
                } else if left {
                    self.app_action(cmd);
                }
            }
            Some(Popup::Logo) if left => {
                self.open = false;
                if (6. ..70.).contains(&y) {
                    self.custom_icon("menu_logo_path", "", y >= 38.);
                }
            }
            _ => (),
        }
    }
    pub(super) fn handle_drop(&mut self) {
        if !self.cfg.dock.stacks {
            return;
        }
        for folder in dock_items::dropped() {
            if let Err(e) = self.cfg.folder(&folder.to_string_lossy(), true) {
                report(&e.to_string());
            }
        }
        self.refresh();
    }
}
