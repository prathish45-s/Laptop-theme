use super::*;
use std::time::Duration;

const SLOT: f32 = 218.;
const HEIGHT: f32 = 174.;
const MARGIN: f32 = 9.;
const NAV: f32 = 28.;
const DELAY: Duration = Duration::from_millis(275);

fn title_of(source: HWND, fallback: &str) -> String {
    let mut title = [0u16; 512];
    let len = unsafe { GetWindowTextW(source, &mut title) } as usize;
    if len == 0 {
        fallback.into()
    } else {
        String::from_utf16_lossy(&title[..len])
    }
}
struct Card {
    source: HWND,
    title: String,
    live: Option<Thumbnail>,
    iconic: bool,
}
impl Card {
    fn new(dest: HWND, source: HWND, fallback: &str) -> Self {
        let iconic = unsafe { IsIconic(source) }.as_bool();
        Self {
            source,
            iconic,
            title: title_of(source, fallback),
            live: if iconic {
                None
            } else {
                Thumbnail::new(dest, source).ok()
            },
        }
    }
}

pub enum Action {
    Activate(HWND),
    Minimize(HWND),
    Close(HWND),
}

pub struct Preview {
    // Drop registrations before destroying the shared destination.
    cards: Vec<Card>,
    panel: Panel,
    pending: Option<(String, Instant)>,
    path: String,
    name: String,
    anchor: f32,
    open: bool,
    progress: Spring,
    page: usize,
    slots: usize,
    scale: f32,
    width: f32,
}
impl Preview {
    pub fn new(g: &Graphics) -> Result<Self> {
        Ok(Self {
            cards: vec![],
            panel: Panel::new(g, true)?,
            pending: None,
            path: String::new(),
            name: String::new(),
            anchor: 0.,
            open: false,
            progress: Spring::default(),
            page: 0,
            slots: 1,
            scale: 1.,
            width: 0.,
        })
    }
    pub fn hwnd(&self) -> HWND {
        self.panel.h
    }
    pub fn visible(&self) -> bool {
        !self.cards.is_empty()
    }
    pub fn cancel(&mut self) {
        self.pending = None;

        self.open = false;
    }
    pub fn clear(&mut self) {
        self.cancel();
        self.cards.clear();
        self.panel.hide();
        self.path.clear();
        self.progress = Spring::default();
    }
    pub fn owns(&self, h: HWND) -> bool {
        self.hwnd() == h
    }
    pub fn holds_lens(&self) -> bool {
        self.open && self.visible()
    }
    pub fn enter(&mut self) {
        self.open = self.visible();
    }

    // Called on UI input / spring frames. Dwell is armed once per app, never
    // extended by mouse jitter or by magnification changing the icon centers.
    pub fn hover(&mut self, app: Option<&apps::App>, bar: HWND) {
        let Some(app) = app.filter(|a| !a.windows.is_empty()) else {
            self.pending = None;
            return;
        };
        if self.visible() {
            self.pending = None;
            self.open = true;
            self.anchor = app.center;
            if self.path != app.path {
                self.page = 0;
                self.bind(app);
            }
        } else if !self.pending.as_ref().is_some_and(|(p, _)| p == &app.path) {
            self.pending = Some((app.path.clone(), Instant::now() + DELAY));
            timer(bar, PREVIEW_DWELL, DELAY.as_millis() as _);
        }
    }
    pub fn dwell(&mut self, app: Option<&apps::App>, bar: HWND) {
        let Some((path, due)) = self.pending.take() else {
            return;
        };
        let Some(app) = app.filter(|a| a.path == path && !a.windows.is_empty()) else {
            return;
        };
        // KillTimer cannot retract an already posted WM_TIMER.
        if let Some(left) = due.checked_duration_since(Instant::now()) {
            timer(bar, PREVIEW_DWELL, left.as_millis() as u32 + 1);
            self.pending = Some((path, due));
            return;
        }
        self.anchor = app.center;
        self.open = true;
        self.page = 0;
        self.bind(app);
    }
    fn bind(&mut self, app: &apps::App) {
        self.path.clone_from(&app.path);
        self.name.clone_from(&app.name);
        self.page = self
            .page
            .min(app.windows.len().saturating_sub(1) / self.slots);
        let dest = self.hwnd();
        // Preserve live registrations across unrelated shell events.
        let mut old = std::mem::take(&mut self.cards);
        self.cards = app
            .windows
            .iter()
            .skip(self.page * self.slots)
            .take(self.slots)
            .map(|&h| {
                if let Some(idx) = old
                    .iter()
                    .position(|c| c.source == h && c.iconic == unsafe { IsIconic(h) }.as_bool())
                {
                    let mut card = old.swap_remove(idx);
                    card.title = title_of(h, &app.name);
                    card
                } else {
                    Card::new(dest, h, &app.name)
                }
            })
            .collect();
    }
    // Called only after a WinEvent scan, never from the frame clock.
    pub fn sync(&mut self, apps: &[apps::App]) {
        if !self.visible() {
            return;
        }
        let Some(a) = apps
            .iter()
            .find(|a| a.path == self.path && !a.windows.is_empty())
        else {
            self.clear();
            return;
        };
        self.bind(a);
    }
    pub fn click(&mut self, p: POINT, dpi: f32, apps: &[apps::App]) -> Option<Action> {
        let app = apps.iter().find(|a| a.path == self.path)?;
        let k = dpi * self.scale;
        let x = (p.x - self.panel.bounds.left) as f32 / k;
        let y = (p.y - self.panel.bounds.top) as f32 / k;
        let paged = app.windows.len() > self.slots;
        if paged && (x < NAV || x >= self.width - NAV) {
            if x < NAV {
                self.page = self.page.saturating_sub(1);
            } else if (self.page + 1) * self.slots < app.windows.len() {
                self.page += 1;
            }
            self.bind(app);
            return None;
        }
        let local = x - MARGIN - if paged { NAV } else { 0. };
        if local < 0. {
            return None;
        }
        let card = self.cards.get((local / SLOT) as usize)?;
        let h = card.source;
        if !app.windows.contains(&h) || !apps::same(h, &self.path) {
            self.clear();
            return None;
        }
        let u = local % SLOT;
        let action = if y < 36. && u >= SLOT - 30. {
            Action::Close(h)
        } else if y < 36. && u >= SLOT - 58. && !card.iconic {
            Action::Minimize(h)
        } else {
            Action::Activate(h)
        };
        self.clear();
        Some(action)
    }
    pub fn draw(
        &mut self,
        g: &Graphics,
        f: &mut Frame,
        apps: &[apps::App],
        width: f32,
        bottom: f32,
    ) -> Result<()> {
        if !self.visible() {
            return Ok(());
        }
        let alpha = f.step(&mut self.progress, if self.open { 1. } else { 0. }, 38.);
        if !self.open && alpha == 0. {
            self.clear();
            return Ok(());
        }
        let Some(app) = apps.iter().find(|a| a.path == self.path) else {
            self.clear();
            return Ok(());
        };
        let slots = (((width - 2. * (MARGIN + NAV) - 16.) / SLOT).floor() as usize).max(1);
        if self.slots != slots {
            self.slots = slots;
            self.bind(app);
        }
        let paged = app.windows.len() > slots;
        let pad = if paged { NAV } else { 0. };
        self.width = 2. * (MARGIN + pad) + self.cards.len() as f32 * SLOT;
        let k = 0.94 + 0.06 * alpha;
        self.scale = k;
        let w = self.width * k;
        let h = HEIGHT * k;
        let x = (self.anchor - w * 0.5).clamp(0., (width - w).max(0.));
        let y = (bottom - 7. - h).max(30.);
        let dpi = g.dpi;
        let area = |x: f32, y: f32, w: f32, h: f32| rect(x * k, y * k, w * k, h * k);
        self.panel.draw(g, x, y, w, h, 16. * k, |g| {
            g.pill(rect(0.5, 0.5, w - 1., h - 1.), 16. * k, 0.87 * alpha);
            if paged {
                g.text(
                    "‹",
                    area(0., 0., NAV, HEIGHT),
                    if self.page > 0 { alpha } else { 0.3 * alpha },
                    true,
                    false,
                );
                g.text(
                    "›",
                    area(self.width - NAV, 0., NAV, HEIGHT),
                    if (self.page + 1) * self.slots < app.windows.len() {
                        alpha
                    } else {
                        0.3 * alpha
                    },
                    true,
                    false,
                );
            }
            for (i, c) in self.cards.iter_mut().enumerate() {
                let x = MARGIN + pad + i as f32 * SLOT;
                g.text(
                    &c.title,
                    area(x + 5., 4., SLOT - 66., 30.),
                    alpha,
                    false,
                    false,
                );
                if !c.iconic {
                    g.text("−", area(x + SLOT - 58., 4., 28., 30.), alpha, true, false);
                }
                g.text("×", area(x + SLOT - 30., 4., 28., 30.), alpha, true, false);
                let tile = area(x + 5., 37., SLOT - 10., HEIGHT - 50.);
                if let Some(t) = &c.live {
                    let dest = fit(t.size, tile, dpi);
                    if t.place(dest, alpha).is_ok() {
                        g.thumbnail_inset(dest);
                        continue;
                    }
                    c.live = None;
                }
                g.pill(tile, 9., 0.45 * alpha);
                g.cached_icon(
                    &self.path,
                    &self.name,
                    area(x + SLOT / 2. - 32., 64., 64., 64.),
                    alpha,
                );
            }
        })
    }
}

fn fit(size: SIZE, area: windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F, dpi: f32) -> RECT {
    let scale = ((area.right - area.left) / size.cx as f32)
        .min((area.bottom - area.top) / size.cy as f32)
        * dpi;
    let w = (size.cx as f32 * scale).round().max(1.) as i32;
    let h = (size.cy as f32 * scale).round().max(1.) as i32;
    let left = (((area.left + area.right) * dpi - w as f32) * 0.5).round() as i32;
    let top = (((area.top + area.bottom) * dpi - h as f32) * 0.5).round() as i32;
    RECT {
        left,
        top,
        right: left + w,
        bottom: top + h,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn landscape_and_portrait_stay_inset_at_fractional_dpi() {
        for size in [SIZE { cx: 1920, cy: 1080 }, SIZE { cx: 720, cy: 1280 }] {
            let r = fit(size, rect(10., 37., 208., 124.), 1.5);
            assert!(r.left >= 15 && r.top >= 55 && r.right <= 327 && r.bottom <= 242);
        }
    }
}
