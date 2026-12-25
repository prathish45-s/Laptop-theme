use super::*;
use std::path::PathBuf;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
pub const PREVIEW: i32 = 0x3b1;

pub struct File {
    pub path: PathBuf,
    bitmap: Option<ID2D1Bitmap1>,
}
pub struct Stack {
    pub folder: PathBuf,
    pub removable: bool,
    pub id: u64,
    pub hovered: Option<usize>,
    pub files: Vec<File>,
    pub state: &'static str,
    pub columns: usize,
    pub scale: f32,
    pub quick: bool,
    key: Option<HWND>,
}
pub enum Choice {
    Open(PathBuf),
    Look(PathBuf),
    Remove,
    Stay,
}
const CELL: f32 = 110.;
const HEIGHT: f32 = 94.;
impl Stack {
    pub fn new(folder: PathBuf, removable: bool, id: u64, quick: bool) -> Self {
        Self {
            folder,
            removable,
            id,
            hovered: None,
            files: vec![],
            state: "Loading…",
            columns: 4,
            scale: 1.,
            quick,
            key: None,
        }
    }
    pub fn ready(&mut self, items: Option<Vec<dock_items::FileTile>>, g: &Graphics) {
        self.state = if items.is_some() {
            "Folder is empty"
        } else {
            "Folder unavailable"
        };
        self.files = items
            .unwrap_or_default()
            .into_iter()
            .map(|item| File {
                path: item.path,
                bitmap: item.image.and_then(|i| g.upload_preview(i).ok()),
            })
            .collect();
        self.release();
    }
    pub fn release(&mut self) {
        if let Some(h) = self.key.take() {
            unsafe {
                let _ = UnregisterHotKey(Some(h), PREVIEW);
            }
        }
        self.hovered = None;
    }
    pub fn selected(&self) -> Option<PathBuf> {
        self.files.get(self.hovered?).map(|f| f.path.clone())
    }
    pub fn pointer(&mut self, owner: HWND, x: f32, y: f32, right: bool) -> Choice {
        let (x, y) = (x / self.scale, y / self.scale);
        let width = self.columns as f32 * CELL + 24.;
        if right && (!self.quick || y < 46.) {
            return Choice::Stay;
        }
        if y < 46. {
            if self.removable && x > width - 92. {
                return Choice::Remove;
            }
            return Choice::Open(self.folder.clone());
        }
        let pos = if x >= 12. && x < width - 12. && y >= 46. {
            let c = ((x - 12.) / CELL) as usize;
            let row = ((y - 46.) / HEIGHT) as usize;
            (row * self.columns + c < self.files.len()).then_some(row * self.columns + c)
        } else {
            None
        };
        if self.hovered != pos {
            self.release();
            self.hovered = pos;
            if self.quick
                && pos.is_some()
                && unsafe {
                    RegisterHotKey(
                        Some(owner),
                        PREVIEW,
                        MOD_CONTROL | MOD_NOREPEAT,
                        VK_SPACE.0 as _,
                    )
                }
                .is_ok()
            {
                self.key = Some(owner);
            }
        }
        if let Some(path) = self.selected() {
            if self.quick && (right || (x - 12.) % CELL > 79. && (y - 46.) % HEIGHT < 28.) {
                Choice::Look(path)
            } else {
                Choice::Open(path)
            }
        } else {
            Choice::Stay
        }
    }
    pub fn draw(
        &mut self,
        g: &Graphics,
        p: &mut Panel,
        alpha: f32,
        s: f32,
        anchor: f32,
        bottom: f32,
        screen: f32,
    ) -> Result<()> {
        self.scale = s;
        self.columns = (((screen - 36.) / CELL) as usize).clamp(1, 4);
        let w = (self.columns as f32 * CELL + 24.) * s;
        let h = (46. + HEIGHT * self.files.len().div_ceil(self.columns).max(1) as f32 + 40.) * s;
        let x = (anchor - w * 0.5).clamp(0., (screen - w).max(0.));
        let title = self
            .folder
            .file_name()
            .unwrap_or_default()
            .to_string_lossy();
        p.draw(g, x, (bottom - h - 6.).max(30.), w, h, 19., |g| {
            g.pill(rect(0.5, 0.5, w - 1., h - 1.), 19., 0.86 * alpha);
            g.text(
                &format!("{title}    ↗"),
                rect(20., 4., w - 124., 40.),
                alpha,
                false,
                false,
            );
            if self.removable {
                g.text("Unpin", rect(w - 90., 4., 76., 40.), alpha, true, false);
            }
            if self.files.is_empty() {
                g.text(
                    self.state,
                    rect(0., 46., w, HEIGHT),
                    alpha * 0.76,
                    true,
                    false,
                );
            }
            for (i, item) in self.files.iter().enumerate() {
                let x = (12. + (i % self.columns) as f32 * CELL) * s;
                let y = (46. + (i / self.columns) as f32 * HEIGHT) * s;
                if self.hovered == Some(i) {
                    g.selection(rect(x, y, CELL * s - 1., HEIGHT * s - 2.), alpha * 0.85);
                }
                if let Some(img) = &item.bitmap {
                    g.preview_image(img, rect(x + 24., y + 7., 60. * s, 56. * s), alpha);
                } else {
                    g.text("\u{e8a5}", rect(x, y, CELL * s, 62.), alpha, true, true);
                }
                if self.quick && self.hovered == Some(i) {
                    g.text(
                        "\u{e890}",
                        rect(x + 79. * s, y, 30., 28.),
                        alpha,
                        true,
                        true,
                    );
                }
                let name = item.path.file_name().unwrap_or_default().to_string_lossy();
                let label = if name.chars().count() > 14 {
                    format!(
                        "{}…{}",
                        name.chars().take(8).collect::<String>(),
                        name.chars()
                            .rev()
                            .take(5)
                            .collect::<Vec<_>>()
                            .into_iter()
                            .rev()
                            .collect::<String>()
                    )
                } else {
                    name.to_string()
                };
                g.text(
                    &label,
                    rect(x + 3., y + 61. * s, CELL * s - 6., 28.),
                    alpha,
                    true,
                    false,
                );
            }
            g.text(
                if self.quick {
                    "Click to open   ·   Ctrl+Space or right-click to preview"
                } else {
                    "Click a file to open it"
                },
                rect(8., h - 36., w - 16., 27.),
                alpha * 0.72,
                true,
                false,
            );
        })
    }
}
impl Drop for Stack {
    fn drop(&mut self) {
        self.release();
    }
}
