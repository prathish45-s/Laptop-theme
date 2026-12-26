use super::*;
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use windows::{
    Data::Json::{JsonArray, JsonObject, JsonValue},
    Win32::{Graphics::Direct2D::Common::D2D_RECT_F, UI::Shell::ShellExecuteW},
};

pub const LAUNCHPAD_SHOW: u32 = WM_APP + 62;
pub const FOLDER_DWELL: usize = 10;
static WINDOW: AtomicIsize = AtomicIsize::new(0);
pub fn ours(h: HWND) -> bool {
    !h.is_invalid() && WINDOW.load(Ordering::Relaxed) == h.0 as isize
}
const DWELL_MS: Duration = Duration::from_millis(250);
const COLS: usize = 6;
const ROWS: usize = 4;
const PER_PAGE: usize = COLS * ROWS;
const CELL_W: f32 = 128.;
const CELL_H: f32 = 116.;
const ICON_SIZE: f32 = 58.;
const PAD_X: f32 = 42.;
const PAD_TOP: f32 = 68.;
const PAD_BOTTOM: f32 = 46.;
const DRAG_THRESHOLD: i32 = 6;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EntryData {
    App(String),
    Folder { name: String, items: Vec<String> },
}

pub fn layout_path(cfg: &Config) -> PathBuf {
    cfg.directory().join("launchpad_layout.json")
}

pub fn load_layout(path: &Path) -> Vec<EntryData> {
    let Ok(raw) = fs::read_to_string(path) else {
        return vec![];
    };
    parse_layout(&raw)
}

pub fn parse_layout(raw: &str) -> Vec<EntryData> {
    let Ok(root) = JsonObject::Parse(&HSTRING::from(raw)) else {
        return vec![];
    };
    let Ok(arr) = root.GetNamedArray(&HSTRING::from("entries")) else {
        return vec![];
    };
    let mut out = Vec::new();
    let count = arr.Size().unwrap_or(0);
    for i in 0..count {
        let Ok(obj) = arr.GetObjectAt(i) else {
            continue;
        };
        let kind = obj
            .GetNamedStringOrDefault(&HSTRING::from("type"), &HSTRING::new())
            .unwrap_or_default()
            .to_string_lossy();
        match kind.as_str() {
            "app" => {
                if let Ok(p) = obj.GetNamedString(&HSTRING::from("path")) {
                    let s = p.to_string_lossy();
                    if !s.is_empty() {
                        out.push(EntryData::App(s));
                    }
                }
            }
            "folder" => {
                let name = obj
                    .GetNamedStringOrDefault(&HSTRING::from("name"), &HSTRING::from("Folder"))
                    .unwrap_or_default()
                    .to_string_lossy();
                let mut items = Vec::new();
                if let Ok(list) = obj.GetNamedArray(&HSTRING::from("items")) {
                    for j in 0..list.Size().unwrap_or(0) {
                        if let Ok(val) = list.GetStringAt(j) {
                            let s = val.to_string_lossy();
                            if !s.is_empty() {
                                items.push(s);
                            }
                        }
                    }
                }
                if !items.is_empty() {
                    out.push(EntryData::Folder {
                        name: if name.trim().is_empty() {
                            "Folder".into()
                        } else {
                            name
                        },
                        items,
                    });
                }
            }
            _ => {}
        }
    }
    out
}

pub fn serialize_layout(entries: &[EntryData]) -> Result<String> {
    let root = JsonObject::new()?;
    root.Insert(
        &HSTRING::from("version"),
        &JsonValue::CreateNumberValue(1.)?,
    )?;
    let arr = JsonArray::new()?;
    for e in entries {
        let obj = JsonObject::new()?;
        match e {
            EntryData::App(path) => {
                obj.Insert(
                    &HSTRING::from("type"),
                    &JsonValue::CreateStringValue(&HSTRING::from("app"))?,
                )?;
                obj.Insert(
                    &HSTRING::from("path"),
                    &JsonValue::CreateStringValue(&HSTRING::from(path))?,
                )?;
            }
            EntryData::Folder { name, items } => {
                obj.Insert(
                    &HSTRING::from("type"),
                    &JsonValue::CreateStringValue(&HSTRING::from("folder"))?,
                )?;
                obj.Insert(
                    &HSTRING::from("name"),
                    &JsonValue::CreateStringValue(&HSTRING::from(name))?,
                )?;
                let list = JsonArray::new()?;
                for item in items {
                    list.Append(&JsonValue::CreateStringValue(&HSTRING::from(item))?)?;
                }
                obj.Insert(&HSTRING::from("items"), &list)?;
            }
        }
        arr.Append(&obj)?;
    }
    root.Insert(&HSTRING::from("entries"), &arr)?;
    Ok(root.Stringify()?.to_string_lossy())
}

pub fn save_layout(path: &Path, entries: &[EntryData]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let data = serialize_layout(entries).map_err(|e| std::io::Error::other(e.to_string()))?;
    let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
    fs::write(&tmp, data)?;
    fs::rename(&tmp, path)
}

/// Merge saved custom ordering and folders against the current installed app list.
/// - Drops removed apps (and removes folders that become empty).
/// - Appends newly installed apps at the end.
/// - Avoids duplicates case-insensitively.
pub fn merge_layout(saved: Vec<EntryData>, installed: &[String]) -> Vec<EntryData> {
    let available: std::collections::HashMap<String, &String> = installed
        .iter()
        .map(|p| (p.to_ascii_lowercase(), p))
        .collect();
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for entry in saved {
        match entry {
            EntryData::App(p) => {
                let key = p.to_ascii_lowercase();
                if let Some(&canonical) = available.get(&key)
                    && seen.insert(key)
                {
                    out.push(EntryData::App(canonical.clone()));
                }
            }
            EntryData::Folder { name, items } => {
                let mut kept = Vec::new();
                for p in items {
                    let key = p.to_ascii_lowercase();
                    if let Some(&canonical) = available.get(&key)
                        && seen.insert(key)
                    {
                        kept.push(canonical.clone());
                    }
                }
                if !kept.is_empty() {
                    out.push(EntryData::Folder { name, items: kept });
                }
            }
        }
    }
    for p in installed {
        let key = p.to_ascii_lowercase();
        if seen.insert(key) {
            out.push(EntryData::App(p.clone()));
        }
    }
    out
}

fn display_name(path: &str) -> String {
    Path::new(path)
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

struct ItemAnim {
    data: EntryData,
    x: Spring,
    y: Spring,
    scale: Spring,
}

impl ItemAnim {
    fn new(data: EntryData) -> Self {
        let mut scale = Spring::default();
        scale.x = 1.;
        Self {
            data,
            x: Spring::default(),
            y: Spring::default(),
            scale,
        }
    }
}

struct DragState {
    from: usize,
    start: POINT,
    cursor: (f32, f32),
    moved: bool,
    hover_idx: Option<usize>,
    hover_since: Option<Instant>,
    folder_ready: bool,
}

struct FolderDrag {
    folder_idx: usize,
    item_idx: usize,
    start: POINT,
    cursor: (f32, f32),
    moved: bool,
}

pub struct Launchpad {
    panel: Option<Panel>,
    open: bool,
    custom_layout: bool,
    layout_file: PathBuf,
    entries: Vec<ItemAnim>,
    page: usize,
    zoom: Spring,
    drag: Option<DragState>,
    folder_open: Option<usize>,
    folder_drag: Option<FolderDrag>,
    bounds_w: f32,
    bounds_h: f32,
    popover_rect: D2D_RECT_F,
    title_rect: D2D_RECT_F,
}

impl Launchpad {
    pub fn new(cfg: &Config) -> Self {
        Self {
            panel: None,
            open: false,
            custom_layout: cfg.launchpad_custom_layout,
            layout_file: layout_path(cfg),
            entries: vec![],
            page: 0,
            zoom: Spring::default(),
            drag: None,
            folder_open: None,
            folder_drag: None,
            bounds_w: COLS as f32 * CELL_W + PAD_X * 2.,
            bounds_h: ROWS as f32 * CELL_H + PAD_TOP + PAD_BOTTOM,
            popover_rect: D2D_RECT_F::default(),
            title_rect: D2D_RECT_F::default(),
        }
    }

    pub fn owns(&self, h: HWND) -> bool {
        !h.is_invalid() && self.panel.as_ref().is_some_and(|p| p.h == h)
    }

    pub fn set_custom_layout(&mut self, enabled: bool) {
        self.custom_layout = enabled;
    }

    pub fn open(&mut self, g: &Graphics, installed: &[String]) -> Result<()> {
        if self.open {
            self.close();
            return Ok(());
        }
        let saved = if self.custom_layout {
            load_layout(&self.layout_file)
        } else {
            vec![]
        };
        let merged = merge_layout(saved, installed);
        self.entries = merged.into_iter().map(ItemAnim::new).collect();
        self.page = 0;
        self.drag = None;
        self.folder_open = None;
        self.folder_drag = None;
        self.zoom = Spring::default();
        let panel = Panel::new(g, true)?;
        unsafe {
            let ex = GetWindowLongPtrW(panel.h, GWL_EXSTYLE);
            SetWindowLongPtrW(panel.h, GWL_EXSTYLE, ex & !(WS_EX_NOACTIVATE.0 as isize));
        }
        WINDOW.store(panel.h.0 as isize, Ordering::Relaxed);
        self.panel = Some(panel);
        self.open = true;
        Ok(())
    }

    pub fn close(&mut self) {
        self.open = false;
        self.drag = None;
        self.folder_open = None;
        self.folder_drag = None;
    }

    fn persist(&self) {
        if !self.custom_layout {
            return;
        }
        let data: Vec<EntryData> = self.entries.iter().map(|e| e.data.clone()).collect();
        if let Err(e) = save_layout(&self.layout_file, &data) {
            crate::log::warn(&format!("Failed to save launchpad layout: {e}"));
        }
    }

    pub fn rename_folder(&mut self, idx: usize, raw: &str) {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return;
        }
        if let Some(item) = self.entries.get_mut(idx)
            && let EntryData::Folder { name, .. } = &mut item.data
        {
            *name = trimmed.chars().take(40).collect();
            self.persist();
        }
    }

    pub fn on_dwell(&mut self) -> bool {
        if let Some(d) = &mut self.drag
            && d.moved
            && let Some(since) = d.hover_since
            && since.elapsed() >= DWELL_MS
            && d.hover_idx.is_some_and(|t| t != d.from)
        {
            if matches!(self.entries[d.from].data, EntryData::App(_)) {
                d.folder_ready = true;
                return true;
            }
        }
        false
    }

    fn slot_center(&self, slot: usize) -> (f32, f32) {
        let col = slot % COLS;
        let row = slot / COLS;
        (
            PAD_X + col as f32 * CELL_W + CELL_W * 0.5,
            PAD_TOP + row as f32 * CELL_H + CELL_H * 0.5,
        )
    }

    fn page_count(&self) -> usize {
        self.entries.len().div_ceil(PER_PAGE).max(1)
    }

    fn hit_slot(&self, x: f32, y: f32) -> Option<usize> {
        let start = self.page * PER_PAGE;
        let end = (start + PER_PAGE).min(self.entries.len());
        if x < PAD_X || y < PAD_TOP {
            return None;
        }
        let col = ((x - PAD_X) / CELL_W) as usize;
        let row = ((y - PAD_TOP) / CELL_H) as usize;
        if col >= COLS || row >= ROWS {
            return None;
        }
        let idx = start + row * COLS + col;
        (idx < end).then_some(idx)
    }

    fn popover_metrics(&self, count: usize) -> (f32, f32, usize, f32, f32) {
        let pcols = count.clamp(1, 4);
        let prows = count.div_ceil(pcols).max(1);
        let pw = pcols as f32 * 108. + 36.;
        let ph = 52. + prows as f32 * 100. + 24.;
        let px = (self.bounds_w - pw) * 0.5;
        let py = (self.bounds_h - ph) * 0.5;
        (px, py, pcols, pw, ph)
    }

    fn launch_app(path: &str) {
        unsafe {
            let target = HSTRING::from(path);
            let _ = ShellExecuteW(None, w!("open"), &target, None, None, SW_SHOWNORMAL);
        }
    }

    /// Returns `(handled, should_rename_folder_idx)`.
    pub fn message(
        &mut self,
        msg: &MSG,
        g: &Graphics,
        bar_hwnd: HWND,
    ) -> (bool, Option<(usize, String)>) {
        if !self.open {
            return (false, None);
        }
        let Some(panel) = &self.panel else {
            return (false, None);
        };
        if msg.hwnd != panel.h {
            return (false, None);
        }
        let local = (
            (msg.pt.x - panel.bounds.left) as f32 / g.dpi,
            (msg.pt.y - panel.bounds.top) as f32 / g.dpi,
        );
        match msg.message {
            WM_KEYDOWN => {
                match VIRTUAL_KEY(msg.wParam.0 as _) {
                    VK_ESCAPE => {
                        if self.folder_open.is_some() {
                            self.folder_open = None;
                            self.folder_drag = None;
                        } else {
                            self.close();
                        }
                        return (true, None);
                    }
                    VK_LEFT => {
                        self.page = self.page.saturating_sub(1);
                        self.folder_open = None;
                        return (true, None);
                    }
                    VK_RIGHT => {
                        if self.page + 1 < self.page_count() {
                            self.page += 1;
                            self.folder_open = None;
                        }
                        return (true, None);
                    }
                    _ => return (false, None),
                }
            }
            WM_MOUSEWHEEL => {
                let delta = (msg.wParam.0 >> 16) as i16;
                if delta > 0 {
                    self.page = self.page.saturating_sub(1);
                } else if self.page + 1 < self.page_count() {
                    self.page += 1;
                }
                self.folder_open = None;
                return (true, None);
            }
            WM_LBUTTONDOWN => {
                if let Some(fidx) = self.folder_open {
                    if let Some(EntryData::Folder { items, .. }) =
                        self.entries.get(fidx).map(|e| &e.data)
                    {
                        let (px, py, pcols, _, _) = self.popover_metrics(items.len());
                        let (lx, ly) = (local.0 - px - 18., local.1 - py - 52.);
                        if lx >= 0. && ly >= 0. {
                            let c = (lx / 108.) as usize;
                            let r = (ly / 100.) as usize;
                            let item_idx = r * pcols + c;
                            if c < pcols && item_idx < items.len() {
                                self.folder_drag = Some(FolderDrag {
                                    folder_idx: fidx,
                                    item_idx,
                                    start: msg.pt,
                                    cursor: local,
                                    moved: false,
                                });
                                unsafe {
                                    let _ = SetCapture(panel.h);
                                }
                            }
                        }
                    }
                    return (true, None);
                }
                if self.custom_layout
                    && let Some(idx) = self.hit_slot(local.0, local.1)
                {
                    self.drag = Some(DragState {
                        from: idx,
                        start: msg.pt,
                        cursor: local,
                        moved: false,
                        hover_idx: None,
                        hover_since: None,
                        folder_ready: false,
                    });
                    unsafe {
                        let _ = SetCapture(panel.h);
                    }
                }
                (true, None)
            }
            WM_MOUSEMOVE => {
                if let Some(fd) = &mut self.folder_drag {
                    fd.cursor = local;
                    fd.moved |= msg.pt.x.abs_diff(fd.start.x) > DRAG_THRESHOLD as u32
                        || msg.pt.y.abs_diff(fd.start.y) > DRAG_THRESHOLD as u32;
                    return (true, None);
                }
                let hit = self.hit_slot(local.0, local.1);
                if let Some(d) = &mut self.drag {
                    d.cursor = local;
                    d.moved |= msg.pt.x.abs_diff(d.start.x) > DRAG_THRESHOLD as u32
                        || msg.pt.y.abs_diff(d.start.y) > DRAG_THRESHOLD as u32;
                    if d.moved && hit != d.hover_idx {
                        unsafe {
                            let _ = KillTimer(Some(bar_hwnd), FOLDER_DWELL);
                        }
                        d.hover_idx = hit;
                        d.folder_ready = false;
                        if let Some(target) = hit
                            && target != d.from
                        {
                            d.hover_since = Some(Instant::now());
                            if matches!(self.entries[d.from].data, EntryData::App(_)) {
                                unsafe {
                                    SetTimer(
                                        Some(bar_hwnd),
                                        FOLDER_DWELL,
                                        DWELL_MS.as_millis() as u32,
                                        None,
                                    );
                                }
                            }
                        } else {
                            d.hover_since = None;
                        }
                    }
                    return (true, None);
                }
                (false, None)
            }
            WM_LBUTTONUP => {
                unsafe {
                    let _ = KillTimer(Some(bar_hwnd), FOLDER_DWELL);
                    let _ = ReleaseCapture();
                }
                if let Some(fd) = self.folder_drag.take() {
                    if fd.moved {
                        let outside = local.0 < self.popover_rect.left
                            || local.0 > self.popover_rect.right
                            || local.1 < self.popover_rect.top
                            || local.1 > self.popover_rect.bottom;
                        if outside {
                            let extracted = if let Some(EntryData::Folder { items, .. }) =
                                self.entries.get_mut(fd.folder_idx).map(|e| &mut e.data)
                                && fd.item_idx < items.len()
                            {
                                Some(items.remove(fd.item_idx))
                            } else {
                                None
                            };
                            if let Some(path) = extracted {
                                let empty = matches!(
                                    self.entries.get(fd.folder_idx).map(|e| &e.data),
                                    Some(EntryData::Folder { items, .. }) if items.is_empty()
                                );
                                if empty {
                                    self.entries.remove(fd.folder_idx);
                                    self.folder_open = None;
                                }
                                self.entries.push(ItemAnim::new(EntryData::App(path)));
                                self.persist();
                            }
                        }
                    } else if let Some(EntryData::Folder { items, .. }) =
                        self.entries.get(fd.folder_idx).map(|e| &e.data)
                        && let Some(path) = items.get(fd.item_idx).cloned()
                    {
                        self.close();
                        Self::launch_app(&path);
                    }
                    return (true, None);
                }
                if let Some(fidx) = self.folder_open {
                    if local.0 >= self.title_rect.left
                        && local.0 <= self.title_rect.right
                        && local.1 >= self.title_rect.top
                        && local.1 <= self.title_rect.bottom
                    {
                        if let Some(EntryData::Folder { name, .. }) =
                            self.entries.get(fidx).map(|e| &e.data)
                        {
                            return (true, Some((fidx, name.clone())));
                        }
                    }
                    let outside = local.0 < self.popover_rect.left
                        || local.0 > self.popover_rect.right
                        || local.1 < self.popover_rect.top
                        || local.1 > self.popover_rect.bottom;
                    if outside {
                        self.folder_open = None;
                    }
                    return (true, None);
                }
                if let Some(d) = self.drag.take() {
                    if d.moved {
                        if let Some(target) = d.hover_idx
                            && target != d.from
                            && d.from < self.entries.len()
                            && target < self.entries.len()
                        {
                            if d.folder_ready
                                && matches!(self.entries[d.from].data, EntryData::App(_))
                            {
                                let moved = self.entries.remove(d.from);
                                let EntryData::App(moved_path) = moved.data else {
                                    return (true, None);
                                };
                                let t_idx = if d.from < target { target - 1 } else { target };
                                match &mut self.entries[t_idx].data {
                                    EntryData::Folder { items, .. } => {
                                        items.push(moved_path);
                                    }
                                    EntryData::App(existing) => {
                                        let first = existing.clone();
                                        self.entries[t_idx].data = EntryData::Folder {
                                            name: "Folder".into(),
                                            items: vec![first, moved_path],
                                        };
                                    }
                                }
                                self.persist();
                            } else {
                                let moved = self.entries.remove(d.from);
                                self.entries.insert(target, moved);
                                self.persist();
                            }
                        }
                        return (true, None);
                    }
                }
                // Click without drag: close, launch app, open folder, or change page.
                if local.1 > self.bounds_h - PAD_BOTTOM {
                    let pages = self.page_count();
                    let mid = self.bounds_w * 0.5;
                    if pages > 1 {
                        if local.0 < mid - 24. {
                            self.page = self.page.saturating_sub(1);
                        } else if local.0 > mid + 24. && self.page + 1 < pages {
                            self.page += 1;
                        }
                    }
                    return (true, None);
                }
                if let Some(idx) = self.hit_slot(local.0, local.1) {
                    match &self.entries[idx].data {
                        EntryData::App(path) => {
                            let p = path.clone();
                            self.close();
                            Self::launch_app(&p);
                        }
                        EntryData::Folder { .. } => {
                            self.folder_open = Some(idx);
                        }
                    }
                } else {
                    self.close();
                }
                (true, None)
            }
            _ => (false, None),
        }
    }

    pub fn draw(&mut self, g: &Graphics, f: &mut Frame, screen_w: f32, work_h: f32) -> Result<bool> {
        if self.panel.is_none() {
            return Ok(false);
        }
        let a = f.step(&mut self.zoom, if self.open { 1. } else { 0. }, HOVER);
        if !self.open && a == 0. {
            WINDOW.store(0, Ordering::Relaxed);
            self.panel = None;
            self.entries.clear();
            return Ok(false);
        }
        let w = (COLS as f32 * CELL_W + PAD_X * 2.).min(screen_w - 32.);
        let h = (ROWS as f32 * CELL_H + PAD_TOP + PAD_BOTTOM).min(work_h - 48.);
        self.bounds_w = w;
        self.bounds_h = h;
        let ox = (screen_w - w) * 0.5;
        let oy = ((work_h - h) * 0.48).max(28.);
        let start = self.page * PER_PAGE;
        let end = (start + PER_PAGE).min(self.entries.len());
        let pages = self.page_count();
        let page = self.page;

        // Compute reflowed target positions with neighbor shift when reordering.
        let drag_preview = self
            .drag
            .as_ref()
            .filter(|d| d.moved && !d.folder_ready)
            .map(|d| (d.from, d.hover_idx));
        let folder_target = self
            .drag
            .as_ref()
            .filter(|d| d.moved && d.folder_ready)
            .and_then(|d| d.hover_idx);
        let dragged_idx = self.drag.as_ref().filter(|d| d.moved).map(|d| d.from);
        let dragged_pos = self.drag.as_ref().filter(|d| d.moved).map(|d| d.cursor);

        let mut slots = vec![0usize; end.saturating_sub(start)];
        for i in 0..slots.len() {
            slots[i] = i;
        }
        if let Some((from, Some(to))) = drag_preview
            && from >= start
            && from < end
            && to >= start
            && to < end
            && from != to
        {
            let rf = from - start;
            let rt = to - start;
            let moved = slots.remove(rf);
            slots.insert(rt, moved);
        }

        for (display_slot, &rel_idx) in slots.iter().enumerate() {
            let (tx, ty) = self.slot_center(display_slot);
            let entry = &mut self.entries[start + rel_idx];
            if entry.x.x == 0. && entry.y.x == 0. {
                entry.x.x = tx;
                entry.y.x = ty;
            }
            let _ = f.step(&mut entry.x, tx, HOVER);
            let _ = f.step(&mut entry.y, ty, HOVER);
            let target_scale = if folder_target == Some(start + rel_idx) {
                1.14
            } else {
                1.
            };
            let _ = f.step(&mut entry.scale, target_scale, HOVER);
        }

        let popover_metrics = self.folder_open.and_then(|idx| {
            if let Some(EntryData::Folder { name, items }) = self.entries.get(idx).map(|e| &e.data)
            {
                Some((idx, name.clone(), items.clone(), self.popover_metrics(items.len())))
            } else {
                None
            }
        });
        if let Some((_, _, _, (px, py, _, pw, ph))) = &popover_metrics {
            self.popover_rect = rect(*px, *py, *pw, *ph);
            self.title_rect = rect(*px + 24., *py + 10., *pw - 48., 34.);
        }
        let folder_drag_pos = self
            .folder_drag
            .as_ref()
            .filter(|fd| fd.moved)
            .map(|fd| (fd.folder_idx, fd.item_idx, fd.cursor));

        let panel = self.panel.as_mut().unwrap();
        let first = panel.bounds == RECT::default();
        let entries = &self.entries;
        panel.draw(g, ox, oy, w, h, 26., |g| {
            g.pill(rect(0.5, 0.5, w - 1., h - 1.), 26., 0.86 * a);
            g.text(
                "Launchpad",
                rect(24., 14., w - 48., 36.),
                a * 0.92,
                true,
                false,
            );
            for idx in start..end {
                if dragged_idx == Some(idx) {
                    continue;
                }
                let e = &entries[idx];
                let (cx, cy, s) = (e.x.x, e.y.x, e.scale.x);
                let sz = ICON_SIZE * s;
                if folder_target == Some(idx) {
                    g.round(
                        rect(cx - sz * 0.65, cy - sz * 0.65, sz * 1.3, sz * 1.3),
                        16.,
                        [0.35, 0.65, 1., 0.32 * a],
                    );
                }
                paint_entry(g, &e.data, cx, cy - 10., sz, a);
            }
            if let (Some(idx), Some((cx, cy))) = (dragged_idx, dragged_pos) {
                paint_entry(g, &entries[idx].data, cx, cy, ICON_SIZE * 1.08, a * 0.92);
            }
            if pages > 1 {
                g.text(
                    &format!("‹   {} / {}   ›", page + 1, pages),
                    rect(0., h - PAD_BOTTOM, w, PAD_BOTTOM - 8.),
                    a * 0.8,
                    true,
                    false,
                );
            } else {
                g.text(
                    "Drag to reorder · Pause over an icon to create a folder · Esc to close",
                    rect(16., h - PAD_BOTTOM, w - 32., PAD_BOTTOM - 8.),
                    a * 0.6,
                    true,
                    false,
                );
            }
            if let Some((_, name, items, (px, py, pcols, pw, ph))) = &popover_metrics {
                g.pill(rect(*px, *py, *pw, *ph), 22., 0.94 * a);
                g.text(
                    name,
                    rect(*px + 24., *py + 10., *pw - 48., 34.),
                    a,
                    true,
                    false,
                );
                for (i, path) in items.iter().enumerate() {
                    if folder_drag_pos.is_some_and(|(_, ii, _)| ii == i) {
                        continue;
                    }
                    let c = i % *pcols;
                    let r = i / *pcols;
                    let cx = *px + 18. + c as f32 * 108. + 54.;
                    let cy = *py + 52. + r as f32 * 100. + 42.;
                    paint_app(g, path, cx, cy, 48., a);
                }
                if let Some((_, ii, (cx, cy))) = folder_drag_pos
                    && let Some(path) = items.get(ii)
                {
                    paint_app(g, path, cx, cy, 52., a * 0.9);
                }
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

fn paint_app(g: &Graphics, path: &str, cx: f32, cy: f32, sz: f32, a: f32) {
    let icon_rect = rect(cx - sz * 0.5, cy - sz * 0.5, sz, sz);
    g.round(icon_rect, 12., [0.22, 0.25, 0.34, 0.72 * a]);
    let label = display_name(path);
    let badge = label
        .chars()
        .next()
        .unwrap_or('?')
        .to_uppercase()
        .to_string();
    g.cached_icon(path, &badge, icon_rect, a);
    let short: String = if label.chars().count() > 13 {
        format!("{}…", label.chars().take(12).collect::<String>())
    } else {
        label
    };
    g.text(&short, rect(cx - 56., cy + sz * 0.5 + 4., 112., 22.), a * 0.92, true, false);
}

fn paint_entry(g: &Graphics, entry: &EntryData, cx: f32, cy: f32, sz: f32, a: f32) {
    match entry {
        EntryData::App(path) => paint_app(g, path, cx, cy, sz, a),
        EntryData::Folder { name, items } => {
            let box_rect = rect(cx - sz * 0.5, cy - sz * 0.5, sz, sz);
            g.pill(box_rect, 14., 0.66 * a);
            let mini = (sz - 14.) * 0.5;
            for (i, path) in items.iter().take(4).enumerate() {
                let mc = (i % 2) as f32;
                let mr = (i / 2) as f32;
                let mr_rect = rect(
                    cx - sz * 0.5 + 5. + mc * (mini + 4.),
                    cy - sz * 0.5 + 5. + mr * (mini + 4.),
                    mini,
                    mini,
                );
                let init = display_name(path)
                    .chars()
                    .next()
                    .unwrap_or('?')
                    .to_uppercase()
                    .to_string();
                g.cached_icon(path, &init, mr_rect, a);
            }
            let short: String = if name.chars().count() > 13 {
                format!("{}…", name.chars().take(12).collect::<String>())
            } else {
                name.clone()
            };
            g.text(&short, rect(cx - 56., cy + sz * 0.5 + 4., 112., 22.), a * 0.94, true, false);
        }
    }
}

impl Drop for Launchpad {
    fn drop(&mut self) {
        WINDOW.store(0, Ordering::Relaxed);
        self.panel = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_drops_removed_and_appends_new() {
        let saved = vec![
            EntryData::Folder {
                name: "Tools".into(),
                items: vec!["C:\\A.exe".into(), "C:\\Gone.exe".into()],
            },
            EntryData::Folder {
                name: "EmptyAfterPrune".into(),
                items: vec!["C:\\Removed.exe".into()],
            },
        ];
        let installed = vec!["C:\\A.exe".into(), "C:\\New.exe".into()];
        let merged = merge_layout(saved, &installed);
        assert_eq!(
            merged,
            vec![
                EntryData::Folder {
                    name: "Tools".into(),
                    items: vec!["C:\\A.exe".into()],
                },
                EntryData::App("C:\\New.exe".into()),
            ]
        );
    }

    #[test]
    fn layout_round_trip() {
        let data = vec![
            EntryData::App("C:\\Windows\\notepad.exe".into()),
            EntryData::Folder {
                name: "Dev".into(),
                items: vec!["C:\\code.exe".into()],
            },
        ];
        let json = serialize_layout(&data).unwrap();
        let parsed = parse_layout(&json);
        assert_eq!(parsed, data);
    }
}
