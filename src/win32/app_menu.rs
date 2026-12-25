use super::*;
use std::path::{Path, PathBuf};
use windows::Win32::{
    Media::Audio::*,
    UI::{Controls::Dialogs::*, Shell::*},
};

pub struct Mixer {
    sessions: Vec<ISimpleAudioVolume>,
    pub level: f32,
}
impl Mixer {
    // Bind only sessions belonging to processes with a verified executable.
    // The default endpoint and slider are queried once when the menu opens.
    pub fn for_app(path: &str) -> Option<Self> {
        unsafe {
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER).ok()?;
            let endpoint = devices.GetDefaultAudioEndpoint(eRender, eMultimedia).ok()?;
            let manager: IAudioSessionManager2 =
                endpoint.Activate(CLSCTX_INPROC_SERVER, None).ok()?;
            let list = manager.GetSessionEnumerator().ok()?;
            let mut sessions = vec![];
            for i in 0..list.GetCount().ok()? {
                let Ok(session) = list.GetSession(i) else {
                    continue;
                };
                let Ok(control) = session.cast::<IAudioSessionControl2>() else {
                    continue;
                };
                let Ok(id) = control.GetProcessId() else {
                    continue;
                };
                if apps::image(id).is_some_and(|p| p.eq_ignore_ascii_case(path))
                    && let Ok(v) = session.cast::<ISimpleAudioVolume>()
                {
                    sessions.push(v);
                }
            }
            let level = sessions.first()?.GetMasterVolume().ok()?;
            Some(Self { sessions, level })
        }
    }
    pub fn slide(&mut self, x: f32) {
        let value = ((x - 96.) / 176.).clamp(0., 1.);
        for session in &self.sessions {
            if unsafe { session.SetMasterVolume(value, std::ptr::null()) }.is_ok() {
                self.level = value;
            }
        }
    }
}

fn target(path: &Path) -> Option<PathBuf> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let file: IPersistFile = link.cast().ok()?;
        file.Load(&HSTRING::from(path.as_os_str()), STGM_READ)
            .ok()?;
        let mut buf = [0; 4096];
        link.GetPath(&mut buf, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)
            .ok()?;
        let n = buf.iter().position(|v| *v == 0)?;
        let p = PathBuf::from(String::from_utf16_lossy(&buf[..n]));
        if p.is_absolute() { Some(p) } else { None }
    }
}
pub fn recent(path: &str) -> Vec<PathBuf> {
    let Some(root) = dock_items::known(&FOLDERID_Recent) else {
        return vec![];
    };
    let Ok(list) = std::fs::read_dir(root) else {
        return vec![];
    };
    let mut links = list
        .flatten()
        .filter(|e| {
            e.path()
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("lnk"))
        })
        .collect::<Vec<_>>();
    links.sort_by_cached_key(|e| std::cmp::Reverse(e.metadata().and_then(|m| m.modified()).ok()));
    let mut rows = vec![];
    let mut owners = std::collections::HashMap::new();
    for link in links {
        let Some(p) = target(&link.path()) else {
            continue;
        };
        let Some(ext) = p.extension() else {
            continue;
        };
        let owner = owners
            .entry(ext.to_ascii_lowercase())
            .or_insert_with(|| unsafe {
                let mut buf = [0; 1024];
                let mut len = buf.len() as u32;
                let assoc = HSTRING::from(format!(".{}", ext.to_string_lossy()));
                if AssocQueryStringW(
                    ASSOCF_NONE,
                    ASSOCSTR_EXECUTABLE,
                    &assoc,
                    w!("open"),
                    Some(PWSTR(buf.as_mut_ptr())),
                    &mut len,
                )
                .is_ok()
                {
                    String::from_utf16_lossy(&buf[..len.saturating_sub(1).min(1024) as usize])
                } else {
                    String::new()
                }
            });
        if owner.eq_ignore_ascii_case(path) && p.is_file() && !rows.contains(&p) {
            rows.push(p);
        }
        if rows.len() == 5 {
            break;
        }
    }
    rows
}

pub fn top(h: HWND, path: &str) -> bool {
    apps::same(h, path) && unsafe { GetWindowLongW(h, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST.0 != 0
}
pub fn toggle_top(h: HWND, path: &str) {
    if !apps::same(h, path) {
        return;
    }
    let position = if top(h, path) {
        HWND_NOTOPMOST
    } else {
        HWND_TOPMOST
    };
    unsafe {
        let _ = SetWindowPos(
            h,
            Some(position),
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOMOVE | SWP_ASYNCWINDOWPOS,
        );
    }
}
pub fn reveal(path: &Path) {
    unsafe {
        let mut item = std::ptr::null_mut();
        if SHParseDisplayName(&HSTRING::from(path.as_os_str()), None, &mut item, 0, None).is_ok() {
            let _ = SHOpenFolderAndSelectItems(item, None, 0);
            CoTaskMemFree(Some(item.cast()));
        }
    }
}
pub fn choose(owner: HWND) -> Option<String> {
    unsafe {
        let mut name = [0u16; 4096];
        let mut dlg = OPENFILENAMEW {
            lStructSize: size_of::<OPENFILENAMEW>() as _,
            hwndOwner: owner,
            lpstrTitle: w!("Choose a Dock or menu bar icon"),
            lpstrFilter: w!("PNG, SVG or ICO\0*.png;*.svg;*.ico\0\0"),
            lpstrFile: PWSTR(name.as_mut_ptr()),
            nMaxFile: name.len() as _,
            Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_EXPLORER,
            ..Default::default()
        };
        if !GetOpenFileNameW(&mut dlg).as_bool() {
            return None;
        }
        Some(String::from_utf16_lossy(
            &name[..name.iter().position(|c| *c == 0)?],
        ))
    }
}

#[derive(Clone)]
pub enum Item {
Preferences,
    Pin,
    Reveal,
    Top,
    Quit,
    QuitAll,
    Force,
    New,
    Args,
    Icon,
    ResetIcon,
    Volume,
    File(PathBuf),
    Status,
}
pub struct Menu {
    pub path: String,
    pub win: Option<HWND>,
    pub rows: Vec<(String, Item)>,
    pub mixer: Option<Mixer>,
}
impl Menu {
    pub fn new(path: String, win: Option<HWND>, cfg: &Config, front: bool) -> Self {
        use Item::*;
        let mut rows = vec![];
        let rich = cfg.dock.menu;
        let pinned = cfg.pins.iter().any(|s| s.eq_ignore_ascii_case(&path));
        if front {
            rows.push((
                Path::new(&path)
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into(),
                Status,
            ));
        }
        rows.push((
            if pinned {
                "✓  Keep in Dock"
            } else {
                "Keep in Dock"
            }
            .into(),
            Pin,
        ));
        if rich {
            if cfg.enabled("settings_enabled"){rows.push(("Settings…".into(),Preferences));}
rows.push(("Show in Explorer".into(), Reveal));
            rows.push(("Open New Window".into(), New));
            if cfg.dock.arguments {
                rows.push(("Launch Options…".into(), Args));
            }
            if cfg.dock.icons {
                rows.push(("Choose Icon…".into(), Icon));
                if cfg.option("app_icons", &path).is_some() {
                    rows.push(("Reset Icon".into(), ResetIcon));
                }
            }
            if let Some(h) = win {
                rows.push((
                    if top(h, &path) {
                        "✓  Keep on Top"
                    } else {
                        "Keep on Top"
                    }
                    .into(),
                    Top,
                ));
            }
        }
        if win.is_some() {
            rows.push(("Close Window".into(), Quit));
            if rich {
                rows.push(("Quit Application".into(), Item::QuitAll));
            }
            rows.push(("Force Quit…".into(), Force));
        }
        let mixer = if rich && cfg.dock.volume && win.is_some() {
            let m = Mixer::for_app(&path);
            rows.push((
                if m.is_none() {
                    "No active audio session"
                } else {
                    "Volume"
                }
                .into(),
                Volume,
            ));
            m
        } else {
            None
        };
        if rich && cfg.dock.recent {
            rows.push(("Recent files".into(), Status));
        }
        Self {
            path,
            win,
            rows,
            mixer,
        }
    }
    pub fn update(&mut self, files: Vec<PathBuf>) {
        self.rows.retain(|(_, i)| !matches!(i, Item::File(_)));
        let Some((label, Item::Status)) = self.rows.last_mut() else {
            return;
        };
        *label = if files.is_empty() {
            "No recent files"
        } else {
            "Recent files"
        }
        .into();
        for p in files {
            let name = p
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            self.rows.push((name, Item::File(p)));
        }
    }
    pub fn draw(&self, g: &Graphics, row: Option<usize>, scale: f32, a: f32) {
        for (i, (text, action)) in self.rows.iter().enumerate() {
            let y = (6. + 32. * i as f32) * scale;
            if row == Some(i) && !matches!(action, Item::Status) {
                g.selection(rect(5., y, 284. * scale, 31. * scale), a * 0.92);
            }
            let section = matches!(action, Item::Status);
            g.text(
                text,
                rect(16., y, 259. * scale, 32. * scale),
                if section { a * 0.64 } else { a },
                false,
                false,
            );
            if matches!(action, Item::Volume)
                && let Some(m) = &self.mixer
            {
                g.pill(rect(96., y + 13., 176., 6.), 3., a);
                g.selection(rect(96., y + 13., 176. * m.level, 6.), a);
                g.round(
                    rect(90. + 176. * m.level, y + 10., 12., 12.),
                    6.,
                    [1., 1., 1., a],
                );
            }
        }
    }
}
