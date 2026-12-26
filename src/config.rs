use std::{fs, io, path::PathBuf};
use toml::{Table, Value};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TaskbarMode {
    None,
    Autohide,
    Hide,
}

#[derive(Default, Clone)]
pub struct DockOptions {
    pub clock: bool,
    pub calendar: bool,
    pub downloads: bool,
    pub bin: bool,
    pub stacks: bool,
    pub today: bool,
    pub menu: bool,
    pub recent: bool,
    pub volume: bool,
    pub icons: bool,
    pub arguments: bool,
}
pub struct Config {
    pub multi:bool,
    pub primary_dock:bool,
    pub margin:f32,
    pub dwell:u32,
    pub clock_format:String,
    pub adaptive:bool,
    pub fallback:[u8;3],
    pub game:bool,
    pub allow:Vec<String>,
    pub deny:Vec<String>,
    pub reduce:String,
    pub dock: DockOptions,
    pub search: bool,
    pub win_tap: bool,
    pub quicklook: bool,
    pub launchpad_enabled: bool,
    pub launchpad_custom_layout: bool,
    pub explorer_space_quicklook: bool,
    pub currency: bool,
    pub files: bool,
    pub es: Option<PathBuf>,
    pub previews_enabled: bool,
    pub minimize_arc_enabled: bool,
    pub taskbar: TaskbarMode,
    pub size: f32,
    pub max: f32,
    pub opacity: f32,
    pub hide: bool,
    pub pins: Vec<String>,
    path: PathBuf,
    values: Table,
}

impl Config {
    pub fn load() -> io::Result<Self> {
        let path = PathBuf::from(std::env::var_os("APPDATA").ok_or(io::ErrorKind::NotFound)?)
            .join("Frostbar")
            .join("config.toml");
        fs::create_dir_all(path.parent().unwrap())?;
        if !path.exists() {
            let system = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
            fs::write(
                &path,
                format!(
                    r##"dock_size = 48
max_magnification = 1.65
glass_opacity = 0.54
auto_hide = false
multi_display = false
primary_only_dock = false
dock_margin = 8
auto_hide_dwell_ms = 100
clock_format = "HH:mm"
show_wifi = true
show_volume = true
show_clock = true
adaptive_wallpaper_tint = true
tint_fallback_hex = "#1E1E24"
reduce_transparency = "auto"
game_mode_enabled = true
game_allowlist = []
game_denylist = []
search_hotkey = "Alt+Space"
reveal_hotkey = "Alt+Shift+D"
settings_enabled = true
backup_enabled = true
taskbar_mode = "autohide"
previews_enabled = true
minimize_arc_enabled = true
control_center_enabled = false
launchpad_enabled = false
launchpad_custom_layout = true
explorer_space_quicklook = false
screenshots_enabled = false
dock_clock_enabled = true
dock_calendar_enabled = true
dock_downloads_enabled = true
dock_recycle_bin_enabled = true
folder_stacks_enabled = true
folder_stacks = []
app_menu_enabled = true
recent_files_enabled = true
app_volume_enabled = true
custom_icons_enabled = true
launch_options_enabled = true
today_enabled = true
# menu_logo_path = 'C:\Icons\Logo.svg'
# app_icons = {{ 'C:\Tools\Editor.exe' = 'C:\Icons\Editor.png' }}
# launch_args = {{ 'C:\Tools\Editor.exe' = '--new-window' }}
search_enabled = true
search_override_win_key = false
quicklook_enabled = true
currency_enabled = true
everything_enabled = true
# everything_cli_path = 'C:\Tools\es.exe'
pins = ['{system}\explorer.exe', '{system}\System32\notepad.exe']
"##
                ),
            )?;
        }
        let raw=fs::read_to_string(&path)?;
        Self::parse(path.clone(),&raw).or_else(|e|{
            // Keep the malformed file on disk until an explicit repair.
            crate::log::warn(&format!("Invalid config.toml: {e}. Starting in recovery mode."));
            Self::parse(path,"taskbar_mode='none'\nsearch_enabled=false")
        })
    }
    pub fn parse(path:PathBuf,source:&str)->io::Result<Self>{
        let values=source.parse::<Table>().map_err(|e|io::Error::new(io::ErrorKind::InvalidData,e))?;
for (name,value) in &values{
let valid=match name.as_str(){
    "multi_display"|"primary_only_dock"|"auto_hide"|"adaptive_wallpaper_tint"|"game_mode_enabled"|"show_wifi"|"show_volume"|"show_clock"|"search_override_win_key"=>value.is_bool(),
    k if k.ends_with("_enabled")=>value.is_bool(),
    "tint_fallback_hex"|"reduce_transparency"|"clock_format"|"menu_logo_path"|"search_hotkey"|"reveal_hotkey"=>value.is_str(),
    "game_allowlist"|"game_denylist"|"pins"|"folder_stacks"=>value.as_array().is_some_and(|list|list.iter().all(Value::is_str)),
    "app_icons"=>value.as_table().is_some_and(|t|t.values().all(Value::is_str)),
    "dock_size"|"max_magnification"|"glass_opacity"|"dock_margin"|"auto_hide_dwell_ms"=>value.as_integer().is_some()||value.as_float().is_some_and(f64::is_finite),
    _=>true
};
if !valid{return Err(io::Error::new(io::ErrorKind::InvalidData,format!("Invalid value for {name}")));}
}
        let number = |key: &str, default: f32| {
            values
                .get(key)
                .and_then(|x| x.as_float().or_else(|| x.as_integer().map(|i| i as f64)))
                .filter(|v| v.is_finite())
                .map_or(default, |x| x as f32)
        };
        // Preserve the behavior of existing Phase 1 installations until opted in.
        let taskbar = match values.get("taskbar_mode") {
            None => TaskbarMode::None,
            Some(Value::String(s)) if s == "none" => TaskbarMode::None,
            Some(Value::String(s)) if s == "autohide" => TaskbarMode::Autohide,
            Some(Value::String(s)) if s == "hide" => TaskbarMode::Hide,
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "taskbar_mode must be none, autohide or hide",
                ));
            }
        };
        let enabled = |key: &str| values.get(key).and_then(Value::as_bool).unwrap_or(true);
        let string=|k:&str,default:&str|values.get(k).and_then(Value::as_str).unwrap_or(default).to_owned();
        let list=|k:&str|values.get(k).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(|s|s.trim().to_lowercase()).filter(|p|!p.is_empty()).collect();
        let color=string("tint_fallback_hex","#1E1E24");
        let reduce=string("reduce_transparency","auto");
        if !matches!(reduce.as_str(),"auto"|"on"|"off") || color.len()!=7 || !color.starts_with('#') || !color.bytes().skip(1).all(|b|b.is_ascii_hexdigit()){
            return Err(io::Error::new(io::ErrorKind::InvalidData,"Use #RRGGBB and auto, on or off for transparency"));
        }
        let rgb=u32::from_str_radix(&color[1..],16).unwrap_or(0x1e1e24);
        Ok(Self {
            multi:values.get("multi_display").and_then(Value::as_bool).unwrap_or(false),
            primary_dock:values.get("primary_only_dock").and_then(Value::as_bool).unwrap_or(false),
            margin:number("dock_margin",8.).clamp(0.,64.),
            dwell:number("auto_hide_dwell_ms",100.).clamp(60.,1000.) as _,
            clock_format:string("clock_format","HH:mm"),
            adaptive:enabled("adaptive_wallpaper_tint"),
            fallback:[(rgb>>16)as u8,(rgb>>8)as u8,rgb as u8],
            game:enabled("game_mode_enabled"),allow:list("game_allowlist"),deny:list("game_denylist"),reduce,
            dock: DockOptions {
                clock: enabled("dock_clock_enabled"),
                calendar: enabled("dock_calendar_enabled"),
                downloads: enabled("dock_downloads_enabled"),
                bin: enabled("dock_recycle_bin_enabled"),
                stacks: enabled("folder_stacks_enabled"),
                today: enabled("today_enabled"),
                menu: enabled("app_menu_enabled"),
                recent: enabled("recent_files_enabled"),
                volume: enabled("app_volume_enabled"),
                icons: enabled("custom_icons_enabled"),
                arguments: enabled("launch_options_enabled"),
            },
            search: enabled("search_enabled"),
            win_tap: values
                .get("search_override_win_key")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            quicklook: enabled("quicklook_enabled"),
            launchpad_enabled: values
                .get("launchpad_enabled")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            launchpad_custom_layout: enabled("launchpad_custom_layout"),
            explorer_space_quicklook: values
                .get("explorer_space_quicklook")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            currency: enabled("currency_enabled"),
            files: enabled("everything_enabled"),
            es: values
                .get("everything_cli_path")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from),
            previews_enabled: enabled("previews_enabled"),
            minimize_arc_enabled: enabled("minimize_arc_enabled"),
            taskbar,
            size: number("dock_size", 48.).clamp(24., 96.),
            max: number("max_magnification", 1.65).clamp(1., 2.2),
            opacity: number("glass_opacity", 0.54).clamp(0., 1.),
            hide: values
                .get("auto_hide")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            pins: values
                .get("pins")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect(),
            path,
            values,
        })
    }
    pub fn enabled(&self,k:&str)->bool{self.values.get(k).and_then(Value::as_bool).unwrap_or(true)}
    pub fn value(&self,k:&str,default:&str)->String{self.values.get(k).and_then(Value::as_str).unwrap_or(default).into()}
    pub fn table(&self)->Table{self.values.clone()}
    pub fn file(&self)->PathBuf{self.path.clone()}
    pub fn serialized(&self)->io::Result<String>{toml::to_string_pretty(&self.values).map_err(io::Error::other)}
    pub fn store(&self)->io::Result<()>{
        let tmp=self.path.with_extension(format!("{}.tmp",std::process::id()));
        fs::write(&tmp,self.serialized()?)?;
        fs::rename(tmp,&self.path)
    }
    pub fn toggle(&mut self, path: &str) -> io::Result<()> {
        let mut pins = self.pins.clone();
        if let Some(i) = pins.iter().position(|p| p.eq_ignore_ascii_case(path)) {
            pins.remove(i);
        } else {
            pins.push(path.into());
        }
        let mut values = self.values.clone();
        values.insert(
            "pins".into(),
            Value::Array(pins.iter().cloned().map(Value::String).collect()),
        );
        self.save(values)?;
        self.pins = pins;
        Ok(())
    }
    pub fn directory(&self) -> &std::path::Path {
        self.path.parent().unwrap()
    }
    pub fn folders(&self) -> Vec<String> {
        self.values
            .get("folder_stacks")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|p| !p.is_empty())
            .map(str::to_owned)
            .collect()
    }
    pub fn folder(&mut self, path: &str, add: bool) -> io::Result<()> {
        let mut paths = self.folders();
        let existing = paths.iter().position(|p| p.eq_ignore_ascii_case(path));
        match (add, existing) {
            (true, None) => paths.push(path.into()),
            (false, Some(i)) => {
                paths.remove(i);
            }
            _ => return Ok(()),
        }
        let mut next = self.values.clone();
        next.insert(
            "folder_stacks".into(),
            Value::Array(paths.into_iter().map(Value::String).collect()),
        );
        self.save(next)
    }
    pub fn option(&self, key: &str, path: &str) -> Option<&str> {
        let table = self.values.get(key)?.as_table()?;
        table
            .iter()
            .find(|(p, _)| p.eq_ignore_ascii_case(path))?
            .1
            .as_str()
            .filter(|p| !p.is_empty())
    }
    pub fn logo(&self) -> Option<&str> {
        self.dock
            .icons
            .then(|| self.values.get("menu_logo_path")?.as_str())
            .flatten()
            .filter(|s| !s.is_empty())
    }
    pub fn customize(&mut self, key: &str, path: &str, value: &str) -> io::Result<()> {
        let mut next = self.values.clone();
        if key == "menu_logo_path" {
            next.insert(key.into(), Value::String(value.into()));
        } else {
            let options = next
                .entry(key)
                .or_insert_with(|| Value::Table(Table::new()))
                .as_table_mut()
                .ok_or(io::ErrorKind::InvalidData)?;
            options.retain(|p, _| !p.eq_ignore_ascii_case(path));
            if !value.is_empty() {
                options.insert(path.into(), Value::String(value.into()));
            }
        }
        self.save(next)
    }
    fn save(&mut self, values: Table) -> io::Result<()> {
        let tmp = self.path.with_extension("tmp");
        fs::write(
            &tmp,
            toml::to_string_pretty(&values).map_err(io::Error::other)?,
        )?;
        fs::rename(tmp, &self.path)?;
        self.values = values;
        Ok(())
    }
}
