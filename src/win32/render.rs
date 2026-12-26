use super::*;
use windows::Win32::UI::Accessibility::HIGHCONTRASTW;
use std::collections::HashMap;
use windows::Win32::{
    Graphics::{
        Direct2D::{Common::*, *},
        Direct3D::*,
        Direct3D11::*,
        DirectComposition::*,
        DirectWrite::*,
        Dxgi::{Common::*, *},
        Imaging::*,
    },
    System::Com::*,
    UI::{Controls::MARGINS, HiDpi::*, Shell::*},
};
use windows_numerics::Matrix3x2;

pub fn rect(x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}
fn white(a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: 1.,
        g: 1.,
        b: 1.,
        a,
    }
}

pub struct Graphics {
    comp: IDCompositionDevice,
    ctx: ID2D1DeviceContext,
    brush: ID2D1SolidColorBrush,
    write: IDWriteFactory,
    labels: std::cell::RefCell<HashMap<(bool, u32), IDWriteTextFormat>>,
    pub(super) font: IDWriteTextFormat,
    glyph: IDWriteTextFormat,
    wic: IWICImagingFactory,
    icons: HashMap<String, Option<ID2D1Bitmap1>>,
    pub dpi:f32,pub origin:POINT,pub scale:f32,pub(super) glass:[f32;3],ink:[f32;3],pub solid:bool,contrast:bool,
}
impl Graphics {
    pub fn new() -> Result<Self> {
        unsafe {
            let mut d = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut d),
                None,
                None,
            )?;
            let dx: IDXGIDevice = d.unwrap().cast()?;
            let comp = DCompositionCreateDevice(&dx)?;
            let ctx = D2D1CreateDevice(&dx, None)?
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            ctx.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let brush = ctx.CreateSolidColorBrush(&white(1.), None)?;
            let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let format = |family: PCWSTR, size| -> Result<IDWriteTextFormat> {
                let f = write.CreateTextFormat(
                    family,
                    None,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!("en-us"),
                )?;
                f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                Ok(f)
            };
            let font = format(w!("Segoe UI Variable Text"), 13.)?;
            let glyph = format(w!("Segoe Fluent Icons"), 15.)?;
            let wic = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            Ok(Self {
                comp,
                ctx,
                brush,
                write,
                labels: Default::default(),
                font,
                glyph,
                wic,
                icons: HashMap::new(),
                origin:POINT::default(),scale:1.,glass:[0.1;3],ink:[1.;3],solid:false,contrast:false,dpi: GetDpiForSystem() as f32 / 96.,
            })
        }
    }
    pub fn bar_height(&self)->f32{28.*self.scale}
pub fn opacity(&self,a:f32)->f32{if self.solid{1.}else{a}}
pub fn accessibility(&mut self,cfg:&Config){
    let mut hc=HIGHCONTRASTW{cbSize:size_of::<HIGHCONTRASTW>()as _,..Default::default()};
    self.contrast=unsafe{SystemParametersInfoW(SPI_GETHIGHCONTRAST,hc.cbSize,Some((&raw mut hc).cast()),Default::default())}.is_ok() && hc.dwFlags.0&1!=0;
    self.solid=self.contrast||cfg.reduce=="on"||cfg.reduce=="auto"&&game_mode::number(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize","EnableTransparency",1)==0;
    let scale=game_mode::number(r"Software\Microsoft\Accessibility","TextScaleFactor",100).clamp(100,225)as f32/100.;
    if self.scale!=scale{
        self.scale=scale;
        self.labels.get_mut().clear();
        unsafe{
            for (fmt,size,family) in [(&mut self.font,13.,w!("Segoe UI Variable Text")),(&mut self.glyph,15.,w!("Segoe Fluent Icons"))]{
                if let Ok(f)=self.write.CreateTextFormat(family,None,DWRITE_FONT_WEIGHT_SEMI_BOLD,DWRITE_FONT_STYLE_NORMAL,DWRITE_FONT_STRETCH_NORMAL,size*scale,w!("en-us")){
                    let _=f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                    let _=f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                    *fmt=f;
                }
            }
        }
    }
}
pub fn tint(&mut self,c:[f32;3]){
    if self.contrast{
        let color=|id|{let v=unsafe{GetSysColor(id)};[v&255,(v>>8)&255,(v>>16)&255].map(|b|b as f32/255.)};
        self.glass=color(COLOR_WINDOW);self.ink=color(COLOR_WINDOWTEXT);
    }else{
        self.glass=c.map(|v|0.04+v*0.76);
        self.ink=if wallpaper_tint::dark_text(self.glass){[0.;3]}else{[1.;3]};
    }
}
pub(super) fn ink(&self,a:f32)->D2D1_COLOR_F{let [r,g,b]=self.ink;D2D1_COLOR_F{r,g,b,a}}
pub fn commit(&self) -> Result<()> {
        unsafe { self.comp.Commit() }
    }
    pub fn invalidate_icons(&mut self) {
        self.icons.clear();
        self.labels.borrow_mut().clear();
    }
    pub fn sync(&mut self, apps: &[apps::App], size: i32, cfg: &Config) {
        self.icons.retain(|k, _| {
            (k == "::logo" && cfg.logo().is_some()) || apps.iter().any(|a| a.path == *k)
        });
        if let Some(logo) = cfg.logo()
            && !self.icons.contains_key("::logo")
        {
            let img = self.custom(logo, size).ok();
            self.icons.insert("::logo".into(), img);
        }
        for a in apps {
            if a.tile.is_none() && !self.icons.contains_key(&a.path) {
                let icon = if cfg.dock.icons {
                    cfg.option("app_icons", &a.path)
                        .and_then(|p| self.custom(p, size).ok())
                } else {
                    None
                };
                self.icons.insert(
                    a.path.clone(),
                    icon.or_else(|| self.icon(&a.path, size).ok()),
                );
            }
        }
    }
    pub fn custom(&self, path: &str, size: i32) -> Result<ID2D1Bitmap1> {
        let file = std::path::Path::new(path);
        let n = size.clamp(24, 512) as u32;
        if file
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("svg"))
        {
            let xml = std::fs::read(file).map_err(|e| Error::new(E_FAIL, e.to_string()))?;
            if xml.len() > 2 * 1024 * 1024 {
                return Err(Error::new(E_FAIL, "SVG exceeds 2 MB"));
            }
            unsafe {
                let ctx: ID2D1DeviceContext5 = self.ctx.cast()?;
                let bytes = SHCreateMemStream(Some(&xml)).ok_or_else(Error::from_thread)?;
                let doc = ctx.CreateSvgDocument(
                    &bytes,
                    D2D_SIZE_F {
                        width: n as _,
                        height: n as _,
                    },
                )?;
                let root = doc.GetRoot()?;
                for k in [w!("width"), w!("height")] {
                    root.SetAttributeValue3(k, D2D1_SVG_ATTRIBUTE_STRING_TYPE_SVG, w!("100%"))?;
                }
                let opts = D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 96.,
                    dpiY: 96.,
                    bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
                    ..Default::default()
                };
                let image = self.ctx.CreateBitmap(
                    D2D_SIZE_U {
                        width: n,
                        height: n,
                    },
                    None,
                    0,
                    &opts,
                )?;
                self.ctx.SetTarget(&image);
                self.ctx.BeginDraw();
                self.ctx.SetTransform(&Matrix3x2 {
                    M11: 1.,
                    M22: 1.,
                    ..Default::default()
                });
                self.ctx.Clear(None);
                ctx.DrawSvgDocument(&doc);
                let done = self.ctx.EndDraw(None, None);
                self.ctx.SetTarget(None);
                done?;
                Ok(image)
            }
        } else {
            self.upload_preview(quicklook::decode(file, (n, n))?)
        }
    }
    pub fn logo(&self) -> bool {
        if self.icons.get("::logo").is_some_and(Option::is_some) {
            self.cached_icon("::logo", "", rect(12., 3., 22., 22.), 1.);
            true
        } else {
            false
        }
    }
    fn icon(&self, path: &str, size: i32) -> Result<ID2D1Bitmap1> {
        unsafe {
            let mut file = [0; 260];
            let mut icon = [HICON::default()];
            let name = HSTRING::from(path);
            if name.len() < 260 {
                file[..name.len()].copy_from_slice(&name);
                PrivateExtractIconsW(&file, 0, size, size, Some(&mut icon), None, 0);
            }
            if icon[0].is_invalid() {
                let mut info = SHFILEINFOW::default();
                SHGetFileInfoW(
                    &name,
                    Default::default(),
                    Some(&mut info),
                    size_of::<SHFILEINFOW>() as _,
                    SHGFI_ICON | SHGFI_LARGEICON,
                );
                icon[0] = info.hIcon;
            }
            if icon[0].is_invalid() {
                return Err(Error::from_thread());
            }
            let bitmap = self.wic.CreateBitmapFromHICON(icon[0]);
            let _ = DestroyIcon(icon[0]);
            let convert = self.wic.CreateFormatConverter()?;
            convert.Initialize(
                &bitmap?,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.,
                WICBitmapPaletteTypeCustom,
            )?;
            self.ctx.CreateBitmapFromWicBitmap(&convert, None)
        }
    }
    // DWM owns the live pixels. Leave a transparent aperture in our
    // topmost DComp visual so the glass tint cannot dim the live area.
    pub fn thumbnail_inset(&self, pixels: RECT) {
        let d = self.dpi;
        let area = rect(
            pixels.left as f32 / d,
            pixels.top as f32 / d,
            (pixels.right - pixels.left) as f32 / d,
            (pixels.bottom - pixels.top) as f32 / d,
        );
        unsafe {
            self.ctx
                .PushAxisAlignedClip(&area, D2D1_ANTIALIAS_MODE_ALIASED);
            self.ctx.Clear(None);
            self.ctx.PopAxisAlignedClip();
        }
    }
    pub fn upload_preview(&self, img: quicklook::Image) -> Result<ID2D1Bitmap1> {
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.,
            dpiY: 96.,
            ..Default::default()
        };
        unsafe {
            self.ctx.CreateBitmap(
                D2D_SIZE_U {
                    width: img.w,
                    height: img.h,
                },
                Some(img.pixels.as_ptr().cast()),
                4 * img.w,
                &props,
            )
        }
    }
    pub fn preview_image(&self, bitmap: &ID2D1Bitmap1, area: D2D_RECT_F, alpha: f32) {
        unsafe {
            let sz = bitmap.GetPixelSize();
            let scale = ((area.right - area.left) / sz.width as f32)
                .min((area.bottom - area.top) / sz.height as f32)
                .min(1. / self.dpi);
            let (w, h) = (sz.width as f32 * scale, sz.height as f32 * scale);
            let target = rect(
                (area.left + area.right - w) / 2.,
                (area.top + area.bottom - h) / 2.,
                w,
                h,
            );
            self.ctx.DrawBitmap(
                bitmap,
                Some(&target),
                alpha,
                D2D1_INTERPOLATION_MODE_LINEAR,
                None,
                None,
            );
        }
    }
    pub fn cached_icon(&self, path: &str, name: &str, area: D2D_RECT_F, alpha: f32) {
        unsafe {
            if let Some(Some(bitmap)) = self.icons.get(path) {
                self.ctx.DrawBitmap(
                    bitmap,
                    Some(&area),
                    alpha,
                    D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                    None,
                    None,
                );
            } else {
                self.text(name, area, alpha, true, false);
            }
        }
    }
    pub fn app(&self, a: &apps::App, y: f32) {
        let s = a.size.x;
        unsafe {
            self.cached_icon(&a.path, &a.name, rect(a.center - s / 2., y - s, s, s), 1.);
            if !a.windows.is_empty() {
                self.brush.SetColor(&self.ink(0.95));
                self.ctx.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: windows_numerics::Vector2 {
                            X: a.center,
                            Y: y + a.bounce.y + 5.,
                        },
                        radiusX: 1.9,
                        radiusY: 1.9,
                    },
                    &self.brush,
                );
            }
        }
    }
    pub fn round(&self, area: D2D_RECT_F, radius: f32, [r, g, b, a]: [f32; 4]) {
        unsafe {
            self.brush.SetColor(&D2D1_COLOR_F { r, g, b, a });
            self.ctx.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: area,
                    radiusX: radius,
                    radiusY: radius,
                },
                &self.brush,
            );
        }
    }
    pub fn stroke(&self, x: f32, y: f32, u: f32, v: f32, width: f32) {
        unsafe {
            self.brush.SetColor(&D2D1_COLOR_F {
                r: 0.05,
                g: 0.05,
                b: 0.10,
                a: 1.,
            });
            self.ctx.DrawLine(
                windows_numerics::Vector2 { X: x, Y: y },
                windows_numerics::Vector2 { X: u, Y: v },
                &self.brush,
                width,
                None,
            );
        }
    }
    pub fn label_icon(&self, s: &str, area: D2D_RECT_F, size: f32) {
        self.scaled(s, area, size, [self.ink[0],self.ink[1],self.ink[2],1.], true);
    }
    pub fn label(&self, s: &str, area: D2D_RECT_F, size: f32, color: [f32; 4]) {
        let mut color=color;
if self.contrast||color[..3].iter().all(|v|*v>0.85){color[..3].copy_from_slice(&self.ink);}
self.scaled(s, area, size, color, false);
    }
    fn scaled(&self, s: &str, area: D2D_RECT_F, size: f32, [r, g, b, a]: [f32; 4], symbol: bool) {
        // Quantize the font cache so lens animation cannot grow it per frame.
        let key = (symbol, size.round().clamp(6., 116.) as u32);
        unsafe {
            let mut cache = self.labels.borrow_mut();
            if let std::collections::hash_map::Entry::Vacant(entry) = cache.entry(key) {
                let Ok(fmt) = self.write.CreateTextFormat(
                    if symbol {
                        w!("Segoe Fluent Icons")
                    } else {
                        w!("Segoe UI")
                    },
                    None,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    key.1 as f32 * self.scale.min(if symbol{1.15}else{1.35}),
                    w!("en-us"),
                ) else {
                    return;
                };
                let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                entry.insert(fmt);
            }
            self.brush.SetColor(&D2D1_COLOR_F { r, g, b, a });
            let rt: &ID2D1RenderTarget = &self.ctx;
            rt.DrawText(
                &s.encode_utf16().collect::<Vec<_>>(),
                &cache[&key],
                &area,
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }
    pub fn selection(&self, area: D2D_RECT_F, opacity: f32) {
        unsafe {
            self.brush.SetColor(&D2D1_COLOR_F {
                r: 0.16,
                g: 0.39,
                b: 0.79,
                a: opacity,
            });
            self.ctx.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: area,
                    radiusX: 10.,
                    radiusY: 10.,
                },
                &self.brush,
            );
        }
    }
    pub fn pill(&self, r: D2D_RECT_F, radius: f32, opacity: f32) {
        unsafe {
            let p = D2D1_ROUNDED_RECT {
                rect: r,
                radiusX: radius,
                radiusY: radius,
            };
            self.brush.SetColor(&D2D1_COLOR_F {
                r:self.glass[0],g:self.glass[1],b:self.glass[2],a:self.opacity(opacity),
            });
            self.ctx.FillRoundedRectangle(&p, &self.brush);
            self.brush.SetColor(&self.ink(if self.contrast{1.}else{0.35}));
            self.ctx
                .DrawRoundedRectangle(&p, &self.brush, 1. / self.dpi, None);
        }
    }
    pub fn text(&self, s: &str, area: D2D_RECT_F, alpha: f32, center: bool, symbol: bool) {
        unsafe {
            if alpha <= 0. {
                return;
            }
            let font = if symbol { &self.glyph } else { &self.font };
            let _ = font.SetTextAlignment(if center {
                DWRITE_TEXT_ALIGNMENT_CENTER
            } else {
                DWRITE_TEXT_ALIGNMENT_LEADING
            });
            self.brush.SetColor(&self.ink(alpha));
            let rt: &ID2D1RenderTarget = &self.ctx;
            rt.DrawText(
                &s.encode_utf16().collect::<Vec<_>>(),
                font,
                &area,
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }
}

// Each registration belongs to its destination HWND and is released before
// destroying the destination, including failure and interrupted animation paths.
pub struct Thumbnail {
    id: isize,
    pub size: SIZE,
}
impl Thumbnail {
    pub fn new(destination: HWND, source: HWND) -> Result<Self> {
        unsafe {
            let id = DwmRegisterThumbnail(destination, source)?;
            let mut thumb = Self {
                id,
                size: SIZE::default(),
            };
            thumb.size = DwmQueryThumbnailSourceSize(id)?;
            if thumb.size.cx <= 0 || thumb.size.cy <= 0 {
                return Err(Error::new(E_FAIL, "Empty thumbnail"));
            }
            Ok(thumb)
        }
    }
    pub fn place(&self, dest: RECT, opacity: f32) -> Result<()> {
        let props = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION
                | DWM_TNP_OPACITY
                | DWM_TNP_VISIBLE
                | DWM_TNP_SOURCECLIENTAREAONLY,
            rcDestination: dest,
            opacity: (opacity.clamp(0., 1.) * 255.).round() as u8,
            fVisible: TRUE,
            fSourceClientAreaOnly: FALSE,
            ..Default::default()
        };
        unsafe { DwmUpdateThumbnailProperties(self.id, &props) }
    }
}
impl Drop for Thumbnail {
    fn drop(&mut self) {
        unsafe {
            let _ = DwmUnregisterThumbnail(self.id);
        }
    }
}

pub struct Panel {
    pub h: HWND,
    layer: Option<(IDCompositionTarget, IDCompositionVisual)>,
    surface: Option<IDCompositionSurface>,
    capacity: (i32, i32),
    pub bounds: RECT,
    backdrop:Option<bool>,visible: bool,
    clip: Option<(RECT, i32, Option<RECT>)>,
}
impl Panel {
    pub fn new(g: &Graphics, canvas: bool) -> Result<Self> {
        unsafe {
            let ex =
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP;

            let h = CreateWindowExW(
                ex,
                CLASS,
                w!("Frostbar"),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(GetModuleHandleW(None)?.into()),
                None,
            )?;
            let mut panel = Self {
                h,
                layer: None,
                surface: None,
                capacity: (0, 0),
                bounds: RECT::default(),
                backdrop:(!canvas).then_some(true),visible: false,
                clip: None,
            };
            // The Dock draws premultiplied glass on an alpha-cleared DComp canvas.
            // Even a transparent pixel would otherwise expose a full-window backdrop.
            if !canvas {
                let margins = MARGINS {
                    cxLeftWidth: -1,
                    cxRightWidth: -1,
                    cyTopHeight: -1,
                    cyBottomHeight: -1,
                };
                let _ = DwmExtendFrameIntoClientArea(h, &margins);
                let attr = |key, v: i32| {
                    let _ = DwmSetWindowAttribute(h, key, (&raw const v).cast(), 4);
                };
                attr(DWMWA_USE_IMMERSIVE_DARK_MODE, 1);
                attr(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND.0);
                attr(DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_TRANSIENTWINDOW.0);
            }
            let target = g.comp.CreateTargetForHwnd(h, true)?;
            let visual = g.comp.CreateVisual()?;
            target.SetRoot(&visual)?;
            panel.layer = Some((target, visual));
            Ok(panel)
        }
    }
    pub fn hide(&mut self) {
        if self.visible {
            unsafe {
                let _ = ShowWindow(self.h, SW_HIDE);
            }
            self.visible = false;
        }
    }
    pub fn raise_topmost(&self) {
        if self.visible {
            unsafe {
                let _ = SetWindowPos(
                    self.h,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }
    // Region ownership passes to Windows on success. Limit input and visible
    // pixels to the pill and its tooltip without moving the canvas.
    pub fn clip_dock(
        &mut self,
        dpi: f32,
        pill: D2D_RECT_F,
        radius: f32,
        tip: Option<D2D_RECT_F>,
    ) -> Result<()> {
        let pixels = |r: D2D_RECT_F| RECT {
            left: (r.left * dpi).floor() as _,
            top: (r.top * dpi).floor() as _,
            right: (r.right * dpi).ceil() as _,
            bottom: (r.bottom * dpi).ceil() as _,
        };
        let key = (
            pixels(pill),
            (radius * 2. * dpi).round() as i32,
            tip.map(pixels),
        );
        if self.clip == Some(key) {
            return Ok(());
        }
        unsafe {
            let rounded = |r: RECT, d: i32| {
                CreateRoundRectRgn(r.left, r.top, r.right + 1, r.bottom + 1, d, d)
            };
            let region = rounded(key.0, key.1);
            if region.is_invalid() {
                return Err(Error::from_thread());
            }
            if let Some(t) = key.2 {
                let extra = rounded(t, (28. * dpi) as i32);
                let result = CombineRgn(Some(region), Some(region), Some(extra), RGN_OR);
                let _ = DeleteObject(extra.into());
                if result == RGN_ERROR {
                    let _ = DeleteObject(region.into());
                    return Err(Error::from_thread());
                }
            }
            if SetWindowRgn(self.h, Some(region), false) == 0 {
                let _ = DeleteObject(region.into());
                return Err(Error::from_thread());
            }
        }
        self.clip = Some(key);
        Ok(())
    }
    pub fn draw(
        &mut self,
        g: &Graphics,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        paint: impl FnOnce(&Graphics),
    ) -> Result<()> {
        unsafe {
            let px = |v: f32| (v * g.dpi).round() as i32;
            let (x, y, w, h) = (g.origin.x+px(x),g.origin.y+px(y), px(w).max(1), px(h).max(1));
            if self.backdrop==Some(g.solid){
let v=if g.solid{DWMSBT_NONE}else{DWMSBT_TRANSIENTWINDOW};
let _=DwmSetWindowAttribute(self.h,DWMWA_SYSTEMBACKDROP_TYPE,(&raw const v).cast(),4);
self.backdrop=Some(!g.solid);
}
let old = self.bounds;
            // DComp requires a complete first update. Reuse the rounded-up allocation
            // across hover frames and let the client rectangle clip the visual.
            let fresh = w > self.capacity.0 || h > self.capacity.1;
            if fresh {
                self.capacity = (
                    ((w + 255) / 256 * 256).max(self.capacity.0),
                    ((h + 127) / 128 * 128).max(self.capacity.1),
                );
                let s = g.comp.CreateSurface(
                    self.capacity.0 as _,
                    self.capacity.1 as _,
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    DXGI_ALPHA_MODE_PREMULTIPLIED,
                )?;
                self.layer.as_ref().unwrap().1.SetContent(&s)?;
                self.surface = Some(s);
            }
            if self.clip.is_none() && (old.right - old.left != w || old.bottom - old.top != h) {
                let diam = px(2. * r);
                let region = CreateRoundRectRgn(0, 0, w + 1, h + 1, diam, diam);
                if SetWindowRgn(self.h, Some(region), false) == 0 {
                    let _ = DeleteObject(region.into());
                }
            }
            let bounds = RECT {
                left: x,
                top: y,
                right: x + w,
                bottom: y + h,
            };
            if old != bounds || !self.visible {
                SetWindowPos(
                    self.h,
                    Some(HWND_TOPMOST),
                    x,
                    y,
                    w,
                    h,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                )?;
                self.visible = true;
                self.bounds = bounds;
            }
            let surface = self.surface.as_ref().unwrap();
            let mut offset = POINT::default();
            let area = RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            };
            let dx: IDXGISurface =
                surface.BeginDraw(if fresh { None } else { Some(&area) }, &mut offset)?;
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.,
                dpiY: 96.,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                ..Default::default()
            };
            let result = (|| {
                let target = g.ctx.CreateBitmapFromDxgiSurface(&dx, Some(&props))?;
                let c = &g.ctx;
                c.SetTarget(&target);
                c.BeginDraw();
                c.SetTransform(&Matrix3x2 {
                    M11: g.dpi,
                    M22: g.dpi,
                    M31: offset.x as _,
                    M32: offset.y as _,
                    ..Default::default()
                });
                let (cw, ch) = if fresh { self.capacity } else { (w, h) };
                c.PushAxisAlignedClip(
                    &rect(0., 0., cw as f32 / g.dpi, ch as f32 / g.dpi),
                    D2D1_ANTIALIAS_MODE_ALIASED,
                );
                c.Clear(None);
                paint(g);
                c.PopAxisAlignedClip();
                let result = c.EndDraw(None, None);
                c.SetTarget(None);
                result
            })();
            surface.EndDraw()?;
            result
        }
    }
}
impl Drop for Panel {
    fn drop(&mut self) {
        unsafe {
            self.hide();
            self.layer.take();
            self.surface.take();
            let _ = DestroyWindow(self.h);
        }
    }
}
