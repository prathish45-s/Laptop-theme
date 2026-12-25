use super::*;
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};
use windows::Win32::Graphics::Imaging::*;

pub struct Image {
    pub pixels: Vec<u8>,
    pub w: u32,
    pub h: u32,
}
pub struct Content {
    pub path: PathBuf,
    pub details: String,
    pub body: String,
    pub image: Option<Image>,
}
impl Content {
    pub fn read(path: PathBuf, max: (u32, u32)) -> Self {
        let mut card = Self {
            path,
            details: "Unavailable".into(),
            body: String::new(),
            image: None,
        };
        let Ok(m) = fs::metadata(&card.path) else {
            return card;
        };
        if !m.is_file() {
            card.details = "Folder".into();
            return card;
        }
        card.details = format!("{} bytes", m.len());
        if let Ok(t) = m.modified()
            && let Ok(elapsed) = t.duration_since(UNIX_EPOCH)
        {
            let seconds = elapsed.as_secs();
            // Civil date from days since the Unix epoch, in UTC.
            let z = seconds / 86400 + 719468;
            let era = z / 146097;
            let day = z % 146097;
            let year = (day - day / 1460 + day / 36524 - day / 146096) / 365;
            let doy = day - (365 * year + year / 4 - year / 100);
            let mp = (5 * doy + 2) / 153;
            let d = doy - (153 * mp + 2) / 5 + 1;
            let month = (mp + 2) % 12 + 1;
            let y = year + era * 400 + u64::from(month <= 2);
            card.details += &format!(
                "    Modified {y}-{month:02}-{d:02} {:02}:{:02} UTC",
                seconds / 3600 % 24,
                seconds / 60 % 60
            );
        }
        let ext = card
            .path
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase();
        match ext.as_str() {
            "png" | "jpg" | "jpeg" | "bmp" | "webp" => {
                card.image = decode(&card.path, max).ok();
                if card.image.is_none() {
                    card.body = "Image preview unavailable".into();
                }
            }
            "txt" | "log" | "md" | "markdown" | "rs" | "py" | "html" | "css" | "js" | "ts"
            | "jsx" | "tsx" | "json" | "toml" | "yaml" | "yml" | "xml" | "ini" | "c" | "h"
            | "cpp" | "java" | "go" | "ps1" | "cs" | "sql" | "sh" | "csv" | "bat" | "rb"
            | "php" | "swift" | "kt" | "vue" | "lua" | "cfg" | "rtf" | "" => {
                let mut bytes = Vec::new();
                if let Ok(file) = fs::File::open(&card.path)
                    && file.take(256 * 1024).read_to_end(&mut bytes).is_ok()
                {
                    card.body = if bytes.starts_with(&[255, 254]) {
                        String::from_utf16_lossy(
                            &bytes[2..]
                                .chunks_exact(2)
                                .map(|a| u16::from_le_bytes([a[0], a[1]]))
                                .collect::<Vec<_>>(),
                        )
                    } else if bytes.contains(&0) {
                        String::new()
                    } else {
                        String::from_utf8_lossy(&bytes)
                            .trim_start_matches('\u{feff}')
                            .into()
                    };
                }
            }
            _ => (),
        }
        card
    }
}
pub fn decode(path: &Path, limit: (u32, u32)) -> Result<Image> {
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let decoder = factory.CreateDecoderFromFilename(
            &HSTRING::from(path.as_os_str()),
            None,
            GENERIC_READ,
            WICDecodeMetadataCacheOnDemand,
        )?;
        let frame = decoder.GetFrame(0)?;
        let (mut x, mut y) = (0, 0);
        frame.GetSize(&mut x, &mut y)?;
        if x == 0 || y == 0 || x as u64 * y as u64 > 100_000_000 {
            return Err(Error::new(E_FAIL, "Invalid image dimensions"));
        }
        let factor = (limit.0 as f64 / x as f64)
            .min(limit.1 as f64 / y as f64)
            .min(1.);
        let w = (x as f64 * factor).round().max(1.) as u32;
        let h = (y as f64 * factor).round().max(1.) as u32;
        let scaled = factory.CreateBitmapScaler()?;
        scaled.Initialize(&frame, w, h, WICBitmapInterpolationModeFant)?;
        let convert = factory.CreateFormatConverter()?;
        convert.Initialize(
            &scaled,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.,
            WICBitmapPaletteTypeCustom,
        )?;
        let mut pixels = vec![0; (w * h * 4) as usize];
        convert.CopyPixels(std::ptr::null(), 4 * w, &mut pixels)?;
        Ok(Image { w, h, pixels })
    }
}

#[derive(Default)]
pub struct Card {
    bitmap: Option<windows::Win32::Graphics::Direct2D::ID2D1Bitmap1>,
    pub data: Option<Content>,
    pub offset: usize,
    pub opening: Spring,
}
impl Card {
    // Upload exactly once. The CPU buffer drops here, and the bitmap belongs
    // exclusively to the visible card, outside the persistent Dock icon cache.
    pub fn accept(&mut self, mut data: Content, g: &Graphics) {
        self.bitmap = data
            .image
            .take()
            .and_then(|image| g.upload_preview(image).ok());
        self.data = Some(data);
    }
    pub fn scroll(&mut self, delta: isize) {
        if let Some(data) = &self.data {
            self.offset = self
                .offset
                .saturating_add_signed(delta)
                .min(data.body.lines().count().saturating_sub(1));
        }
    }
    pub fn paint(&self, g: &Graphics, width: f32, height: f32, a: f32) {
        let Some(c) = &self.data else {
            return;
        };
        let name = c.path.file_name().unwrap_or_default().to_string_lossy();
        g.text(&name, rect(24., 10., width - 154., 32.), a, false, false);
        g.text(
            &c.details,
            rect(24., 42., width - 48., 24.),
            a * 0.8,
            false,
            false,
        );
        g.text(
            &c.path.to_string_lossy(),
            rect(24., 66., width - 48., 24.),
            a * 0.7,
            false,
            false,
        );
        g.pill(rect(width - 112., 15., 88., 32.), 10., 0.84 * a);
        g.text("Open", rect(width - 112., 15., 88., 32.), a, true, false);
        if let Some(img) = &self.bitmap {
            g.preview_image(img, rect(20., 104., width - 40., height - 140.), a);
        } else {
            for (i, line) in c
                .body
                .lines()
                .skip(self.offset)
                .take(((height - 136.) / 19.) as usize)
                .enumerate()
            {
                let line = line
                    .chars()
                    .take(240)
                    .collect::<String>()
                    .replace('\t', "    ");
                g.text(
                    &line,
                    rect(24., 102. + 19. * i as f32, width - 48., 19.),
                    a,
                    false,
                    false,
                );
            }
        }
        g.text(
            "Esc  Back       Enter  Open",
            rect(18., height - 32., width - 36., 24.),
            a * 0.7,
            true,
            false,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_code_and_binary_fallback() {
        let base = std::env::temp_dir().join(format!("frostbar-look-{}", std::process::id()));
        let code = base.with_extension("rs");
        let other = base.with_extension("dat");
        fs::write(&code, vec![b'a'; 300_000]).unwrap();
        fs::write(&other, [0, 255, 8, 0]).unwrap();
        let text = Content::read(code.clone(), (640, 480));
        let meta = Content::read(other.clone(), (640, 480));
        fs::remove_file(code).unwrap();
        fs::remove_file(other).unwrap();
        assert_eq!(text.body.len(), 256 * 1024);
        assert!(meta.body.is_empty() && meta.image.is_none());
        assert!(meta.details.contains("4 bytes"));
    }
}
