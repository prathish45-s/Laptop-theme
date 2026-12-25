use super::*;
use windows::Win32::UI::Controls::MARGINS;

// Only explicit Dock / card actions create a Flight. Shell WinEvents are
// notifications, never an instruction to animate somebody else's operation.
struct Flight {
    thumb: Thumbnail,
    source: HWND,
    path: String,
    window: RECT,
    icon: RECT,
    restoring: bool,
    progress: Spring,
}

pub struct Proxy {
    flight: Option<Flight>,
    h: HWND,
}
impl Proxy {
    pub fn new() -> Result<Self> {
        unsafe {
            let h = CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOOLWINDOW
                    | WS_EX_TOPMOST
                    | WS_EX_NOACTIVATE,
                CLASS,
                w!("Frostbar transition"),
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
            let proxy = Self { h, flight: None };
            SetLayeredWindowAttributes(h, COLORREF(0), 255, LWA_ALPHA)?;
            let margins = MARGINS {
                cxLeftWidth: -1,
                cxRightWidth: -1,
                cyTopHeight: -1,
                cyBottomHeight: -1,
            };
            let _ = DwmExtendFrameIntoClientArea(h, &margins);
            Ok(proxy)
        }
    }
    pub fn source(&self) -> Option<HWND> {
        self.flight.as_ref().map(|flight| flight.source)
    }
    pub fn cancel(&mut self) {
        self.flight = None;
        unsafe {
            let _ = ShowWindow(self.h, SW_HIDE);
        }
    }
    pub fn finish(&mut self) {
        if let Some(a) = self.flight.take() {
            if a.restoring && apps::same(a.source, &a.path) {
                apps::activate(a.source);
            }
            drop(a);
            unsafe {
                let _ = ShowWindow(self.h, SW_HIDE);
            }
        }
    }
    fn begin(&mut self, h: HWND, path: &str, icon: RECT, restoring: bool) -> Result<()> {
        let window = source_rect(h, restoring)?;
        let thumb = Thumbnail::new(self.h, h)?;
        let flight = Flight {
            thumb,
            source: h,
            path: path.to_owned(),
            window,
            icon,
            restoring,
            progress: Spring::default(),
        };
        flight.paint(self.h, 0.)?;
        self.flight = Some(flight);
        Ok(())
    }
    pub fn tick(&mut self, f: &mut Frame, icon: RECT) {
        let Some(a) = self.flight.as_mut() else {
            return;
        };
        if !unsafe { IsWindow(Some(a.source)) }.as_bool() {
            self.cancel();
            return;
        }
        // Retarget without restarting if magnification changes during flight.
        a.icon = icon;
        if !f.motion {
            self.finish();
            return;
        }
        let t = f.step(&mut a.progress, 1., 27.);
        if t == 1. || a.paint(self.h, t).is_err() {
            self.finish();
        }
    }
}
impl Drop for Proxy {
    fn drop(&mut self) {
        self.cancel();
        unsafe {
            let _ = DestroyWindow(self.h);
        }
    }
}

// Avoid SW_HIDE on a foreign top-level HWND: a crash must never strand a
// hidden application. Minimize once while its DWM relationship is alive.
// For restore, leave the real app iconic until the proxy reaches its frame.
pub fn invoke(proxy: Option<&mut Proxy>, h: HWND, path: &str, icon: RECT, toggle: bool) {
    if !apps::same(h, path) || apps::full() {
        return;
    }
    let iconic = unsafe { IsIconic(h) }.as_bool();
    if !iconic && !toggle {
        apps::activate(h);
        return;
    }
    if let Some(p) = proxy {
        if p.source() == Some(h) {
            p.finish();
            return;
        }
        p.cancel();
        if p.begin(h, path, icon, iconic).is_ok() {
            if iconic {
                return;
            }
        } else {
            p.cancel();
        }
    }
    if iconic {
        apps::activate(h);
    } else {
        unsafe {
            let _ = ShowWindowAsync(h, SW_MINIMIZE);
        }
    }
}

fn source_rect(h: HWND, iconic: bool) -> Result<RECT> {
    unsafe {
        let mut r = RECT::default();
        if iconic {
            let mut placement = WINDOWPLACEMENT {
                length: size_of::<WINDOWPLACEMENT>() as _,
                ..Default::default()
            };
            GetWindowPlacement(h, &mut placement)?;
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as _,
                ..Default::default()
            };
            let monitor = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
            GetMonitorInfoW(monitor, &mut info).ok()?;
            if placement.flags.contains(WPF_RESTORETOMAXIMIZED) {
                r = info.rcWork;
            } else {
                r = placement.rcNormalPosition;
                // WINDOWPLACEMENT uses workspace coordinates for ordinary apps.
                let dx = info.rcWork.left - info.rcMonitor.left;
                let dy = info.rcWork.top - info.rcMonitor.top;
                r.left += dx;
                r.right += dx;
                r.top += dy;
                r.bottom += dy;
            }
        } else if DwmGetWindowAttribute(
            h,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&raw mut r).cast(),
            size_of::<RECT>() as _,
        )
        .is_err()
        {
            GetWindowRect(h, &mut r)?;
        }
        if r.right <= r.left || r.bottom <= r.top {
            return Err(Error::new(E_FAIL, "Empty window bounds"));
        }
        Ok(r)
    }
}

impl Flight {
    fn paint(&self, h: HWND, t: f32) -> Result<()> {
        let u = if self.restoring { 1. - t } else { t };
        let r = arc(self.window, self.icon, u);
        let width = r.right - r.left;
        let height = r.bottom - r.top;
        self.thumb.place(
            RECT {
                right: width,
                bottom: height,
                ..Default::default()
            },
            1. - u * u,
        )?;
        unsafe {
            SetWindowPos(
                h,
                Some(HWND_TOPMOST),
                r.left,
                r.top,
                width,
                height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
        }
    }
}

// The scalar spring drives a quadratic Bezier. Size interpolation keeps the
// source aspect ratio all the way to a square icon's center.
fn arc(window: RECT, icon: RECT, t: f32) -> RECT {
    let width = (window.right - window.left) as f32;
    let height = (window.bottom - window.top) as f32;
    let span = (icon.right - icon.left).min(icon.bottom - icon.top).max(1) as f32;
    let scale = 1. + (span / width.max(height) - 1.) * t;
    let w = (width * scale).round().max(1.) as i32;
    let h = (height * scale).round().max(1.) as i32;
    let center = |a: i32, b: i32| (a as f32 + b as f32) * 0.5;
    let mix = |a: f32, b: f32| a + (b - a) * t;
    let cx = mix(
        center(window.left, window.right),
        center(icon.left, icon.right),
    );
    let cy = mix(
        center(window.top, window.bottom),
        center(icon.top, icon.bottom),
    ) - 4. * t * (1. - t) * (height * 0.22).min(150.);
    let left = (cx - w as f32 * 0.5).round() as i32;
    let top = (cy - h as f32 * 0.5).round() as i32;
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
    fn arc_matches_real_frame_and_centers_on_icon() {
        let win = RECT {
            left: -1500,
            top: 30,
            right: -300,
            bottom: 630,
        };
        let icon = RECT {
            left: 500,
            top: 920,
            right: 548,
            bottom: 968,
        };
        assert_eq!(arc(win, icon, 0.), win);
        let end = arc(win, icon, 1.);
        assert_eq!(
            (end.left, end.top, end.right, end.bottom),
            (500, 932, 548, 956)
        );
        assert!(arc(win, icon, 0.5).top < (win.top + end.top) / 2);
    }
}
