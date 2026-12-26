use super::*;
use wallpaper_tint::Glass;
use std::{collections::HashMap,sync::mpsc};
use windows::Win32::UI::Shell::DragAcceptFiles;

#[derive(Clone,Default)]
pub struct Screen{
    pub id:String,pub monitor:HMONITOR,pub primary:bool,pub bounds:RECT,pub work:RECT,pub dpi:f32,
}
impl Screen{
    pub fn size(&self)->(f32,f32,f32){
        let r=self.bounds;
        ((r.right-r.left) as f32/self.dpi,(r.bottom-r.top) as f32/self.dpi,(self.work.bottom-r.top) as f32/self.dpi)
    }
}
pub fn screens()->Vec<Screen>{
    unsafe extern "system" fn visit(h:HMONITOR,_:HDC,_:*mut RECT,l:LPARAM)->BOOL{
        unsafe{
            let mut d=MONITORINFOEXW::default();
            d.monitorInfo.cbSize=size_of::<MONITORINFOEXW>() as _;
            if GetMonitorInfoW(h,&mut d.monitorInfo).as_bool(){
                let m=d.monitorInfo;
                let name=String::from_utf16_lossy(&d.szDevice[..d.szDevice.iter().position(|v|*v==0).unwrap_or(32)]);
                let mut device=DISPLAY_DEVICEW{cb:size_of::<DISPLAY_DEVICEW>()as _,..Default::default()};
                let id=if EnumDisplayDevicesW(&HSTRING::from(&name),0,&mut device,EDD_GET_DEVICE_INTERFACE_NAME).as_bool() && device.DeviceID[0]!=0{
                    String::from_utf16_lossy(&device.DeviceID[..device.DeviceID.iter().position(|v|*v==0).unwrap_or(128)])
                }else{name};
                let(mut dpi,mut other)=(96,96);
                let _=GetDpiForMonitor(h,MDT_EFFECTIVE_DPI,&mut dpi,&mut other);
                let list=&mut *(l.0 as *mut Vec<Screen>);
                list.push(Screen{id,monitor:h,primary:m.dwFlags&1!=0,bounds:m.rcMonitor,work:m.rcWork,dpi:dpi.max(96)as f32/96.});
            }
            TRUE
        }
    }
    let mut list:Vec<Screen>=vec![];
    unsafe{let _=EnumDisplayMonitors(None,None,Some(visit),LPARAM((&raw mut list)as _));}
    list.sort_by_key(|s|!s.primary);
    list
}
#[derive(Default)]
struct Lens{size:Spring,center:f32,bounce:crate::anim::Bounce}
pub struct Extra{
    bar:Panel,dock:Option<Panel>,screen:Screen,
    top:Spring,bottom:Spring,hover:Option<usize>,mouse:Option<f32>,
    lens:HashMap<String,Lens>,glass:Glass,hidden:bool,
}
pub struct Drag{pub target:HWND,pub point:POINT,pub windows:Vec<HWND>,pub exe:String,pub moved:bool}
pub struct Manager{pub main:HWND,
    pub screen:Screen,pub glass:Glass,
    rest:Vec<Extra>,
    pub hidden:bool,
    pub reveal:Option<String>,pub game:Option<String>,
    pub all:Vec<Screen>,
    pub palette:Vec<(RECT,[wallpaper_tint::Color;2])>,
pub serial:u64,
    pub send:mpsc::Sender<wallpaper_tint::Response>,
    pub responses:mpsc::Receiver<wallpaper_tint::Response>,
    pub drag:Option<Drag>
}
impl Manager{
    pub fn rest_game(&self,h:HWND)->bool{self.rest.iter().any(|x|x.bar.h==h && x.hidden)}
pub fn new(cfg:&Config,main:HWND)->Self{
        let(send,responses)=mpsc::channel();
        Self{main,screen:Default::default(),glass:Glass::new(wallpaper_tint::rgb(cfg.fallback)),rest:vec![],hidden:false,all:vec![],send,responses,palette:vec![],serial:0,game:None,reveal:None,drag:None}
    }
    pub fn colors(&mut self,data:&[(RECT,[wallpaper_tint::Color;2])],fallback:[wallpaper_tint::Color;2]){
self.palette=data.to_vec();self.recolor(fallback);
}
pub fn recolor(&mut self,fallback:[wallpaper_tint::Color;2]){
let color=|r:RECT|self.palette.iter().find(|(bounds,_)|*bounds==r||*bounds==RECT::default()).map_or(fallback,|(_,c)|*c);
        self.glass.set(color(self.screen.bounds));
        for other in &mut self.rest{other.glass.set(color(other.screen.bounds));}
    }
    pub fn check(&mut self,cfg:&Config){
        let now=game_mode::active(cfg,&self.all);
        if self.game!=now{self.reveal=None;}
        self.game=now;
        let hide=|s:&Screen|self.game.as_ref()==Some(&s.id)&&self.reveal.as_ref()!=Some(&s.id);
        self.hidden=hide(&self.screen);
        for x in &mut self.rest{x.hidden=hide(&x.screen);}
    }
    pub fn raise_z_order(&self){
        for x in &self.rest{
            if !x.hidden{
                x.bar.raise_topmost();
                if let Some(d)=&x.dock{d.raise_topmost();}
            }
        }
    }
}

impl Ui{
    pub(super) fn displays(&mut self)->Result<()>{
        let all=screens();
        let Some(primary)=all.first().cloned()else{return Ok(());};
        self.cancel_drag();
        self.dismiss_cards();
        self.open=false;
        self.popup=None;
        self.stack=None;
        self.app_panel=None;
        self.tiles.watch(self.bar.h,None);
        if let Some(p)=&mut self.proxy{p.cancel();}
        self.revealed=None;self.edge=None;self.mouse=None;self.hover=None;
        self.menu.hide();
        self.displays.reveal=None;
        unsafe{let _=KillTimer(Some(self.bar.h),REVEAL_END);}
        let mut old=std::mem::take(&mut self.displays.rest);
        let mut next=vec![];
        if self.cfg.multi{
            for m in all.iter().skip(1){
                let mut x=if let Some(i)=old.iter().position(|x|x.screen.id==m.id){
                    old.swap_remove(i)
                }else{
                    Extra{screen:m.clone(),bar:Panel::new(&self.g,false)?,dock:None,top:Default::default(),bottom:Default::default(),hover:None,mouse:None,lens:HashMap::new(),glass:Glass::new(wallpaper_tint::rgb(self.cfg.fallback)),hidden:false}
                };
                x.screen=m.clone();
                x.mouse=None;x.hover=None;
                if self.cfg.primary_dock{x.dock=None;}
                else if x.dock.is_none(){
                    let dock=Panel::new(&self.g,true)?;
                    
                    x.dock=Some(dock);
                }
                if let Some(d)=&x.dock{unsafe{DragAcceptFiles(d.h,self.cfg.dock.stacks);}}
next.push(x);
            }
        }
        self.displays.rest=next;
        self.displays.screen=primary;
        self.displays.all=all;
self.displays.recolor([wallpaper_tint::rgb(self.cfg.fallback);2]);
        self.displays.check(&self.cfg);
        self.geometry();
        Ok(())
    }
    fn geometry(&mut self){
        let s=&self.displays.screen;
        (self.width,self.height,self.work)=s.size();
        self.g.dpi=s.dpi;
        self.g.origin=POINT{x:s.bounds.left,y:s.bounds.top};
    }
    // Temporarily select a pair to share the same rendering and input code.
    // Always swap back before returning to the message pump, including errors.
    fn exchange(&mut self,i:usize){
        use std::mem::swap;
        let x=&mut self.displays.rest[i];
        swap(&mut self.bar,&mut x.bar);
        if let Some(dock)=&mut x.dock{swap(&mut self.dock,dock);}
        swap(&mut self.top,&mut x.top);
        swap(&mut self.bottom,&mut x.bottom);
        swap(&mut self.displays.screen,&mut x.screen);
        swap(&mut self.displays.glass,&mut x.glass);
        swap(&mut self.displays.hidden,&mut x.hidden);
        swap(&mut self.hover,&mut x.hover);
        swap(&mut self.mouse,&mut x.mouse);
        if x.lens.len()>self.apps.len(){x.lens.retain(|key,_|self.apps.iter().any(|a|a.path==*key));}
        for a in &mut self.apps{
            let state=if let Some(state)=x.lens.get_mut(&a.path){state}else{x.lens.entry(a.path.clone()).or_default()};
            swap(&mut state.size,&mut a.size);swap(&mut state.center,&mut a.center);swap(&mut state.bounce,&mut a.bounce);
        }
        self.geometry();
    }
    pub(super) fn draw_search(&mut self,f:&mut Frame)->Result<bool>{
        if self.search.is_none(){return Ok(false);}
        let index=self.displays.rest.iter().position(|m|m.bar.h==self.search_screen);
        if let Some(i)=index{self.exchange(i);}
        self.g.tint(self.displays.glass.current[0]);
        let result=if let Some(s)=&mut self.search{s.draw(&self.g,f,self.width,self.work)}else{Ok(false)};
        if let Some(i)=index{self.exchange(i);}
        result
    }
    pub(super) fn each_display(&mut self,f:&mut Frame,bar:bool,dock:bool)->Result<()>{
        let mut bar_active=false;
        
        let n=self.displays.rest.len();
        let active=self.owner_screen;
        for i in 0..=n{
            let extra=i<n;
            let pair=!extra || self.displays.rest[i].dock.is_some();
            if extra{self.exchange(i);}
            let mut local=Frame{motion:f.motion,dt:f.dt,active:false};
            self.focus_surface=self.bar.h==active;
            let painting=self.paint_pair(&mut local,bar,dock,pair);
            bar_active|=self.bar_active;
            if extra{self.exchange(i);}
            painting?;
            f.active|=local.active;
        }
        self.focus_surface=self.bar.h==active;
        self.bar_active=bar_active;
        Ok(())
    }
    pub(super) fn route(&mut self,msg:&MSG)->Result<()>{
        let mut h=msg.hwnd;
if self.settings_message(msg){return Ok(());}
        if matches!(msg.message,WM_TIMER) && [SCAN,MINUTE,DEBOUNCE,REVEAL_END,launchpad::FOLDER_DWELL].contains(&msg.wParam.0){h=self.bar.h;}
        if matches!(msg.message,WM_HOTKEY|SEARCH_SHOW) && let Ok(p)=unsafe{cursor_position()}{
            let monitor=unsafe{MonitorFromPoint(p,MONITOR_DEFAULTTOPRIMARY)};
            if let Some(x)=self.displays.rest.iter().find(|a|a.screen.monitor==monitor){h=x.bar.h;}
        }
        if h==self.menu.h||self.cards.as_ref().is_some_and(|c|c.owns(h))||
            (matches!(msg.message,WM_TIMER)&&msg.wParam.0==PREVIEW_DWELL){h=self.owner_screen;}
        let index=self.displays.rest.iter().position(|x|x.bar.h==h||x.dock.as_ref().is_some_and(|p|p.h==h));
        let input=matches!(msg.message,WM_MOUSEMOVE|WM_LBUTTONDOWN|WM_RBUTTONUP|WM_LBUTTONUP|WM_HOTKEY|SEARCH_SHOW);
        if input && (index.is_some()||h==self.bar.h||h==self.dock.h) {
            let next=index.map_or(self.bar.h,|i|self.displays.rest[i].bar.h);
            if next!=self.owner_screen{
                self.dismiss_cards();self.mouse=None;self.hover=None;self.open=false;self.revealed=None;
                for x in &mut self.displays.rest{x.hover=None;x.mouse=None;}
                self.owner_screen=next;
self.edge=None;
self.bar_dirty=true;
if let Some(p)=&mut self.proxy{p.cancel();}
for x in &self.displays.rest{unsafe{let _=KillTimer(Some(x.bar.h),LEAVE);}}
unsafe{let _=KillTimer(Some(self.bar.h),LEAVE);}
            }
        }
        if msg.message==WM_TIMER && [DWELL,LEAVE,PREVIEW_DWELL,PREVIEW_EXIT].contains(&msg.wParam.0) && msg.hwnd!=self.owner_screen{
unsafe{let _=KillTimer(Some(msg.hwnd),msg.wParam.0);}
return Ok(());
}
if let Some(i)=index{self.exchange(i);}
        let handled=self.handle_display(msg);
        if let Some(i)=index{self.exchange(i);}
        handled?;
if std::mem::take(&mut self.render_pending){self.render_main(true,true)?;}
Ok(())
    }
    pub(super) fn handle_display(&mut self,msg:&MSG)->Result<()>{
        if msg.message==WM_HOTKEY&&msg.wParam.0==REVEAL as usize{self.displays.check(&self.cfg);}
        if msg.message==WM_LBUTTONDOWN && msg.hwnd==self.dock.h && (!self.cfg.hide ||self.revealed==Some(self.dock.h)||self.displays.reveal.is_some()) && self.cfg.multi && !self.cfg.primary_dock{
            let cursor=self.local(msg.pt,&self.dock).0;
            if let Some(i)=self.hit(cursor){
                let a=&self.apps[i];
                if !a.windows.is_empty(){
                    self.displays.drag=Some(Drag{target:HWND::default(),point:msg.pt,windows:a.windows.clone(),exe:a.path.clone(),moved:false});
                    unsafe{let _=SetCapture(self.dock.h);}
                }
            }
        }
        if let Some(d)=&mut self.displays.drag{
            if msg.message==WM_MOUSEMOVE{
                d.moved|=msg.pt.x.abs_diff(d.point.x)>6||msg.pt.y.abs_diff(d.point.y)>6;
                if d.moved{
let to=self.displays.rest.iter().filter(|other|!other.hidden).filter_map(|x|x.dock.as_ref().map(|dock|(&x.screen,dock.h))).find(|(m,_)|{
let r=m.bounds;
msg.pt.x>=r.left && msg.pt.x<r.right && msg.pt.y>=m.work.bottom-(120.*m.dpi)as i32 && msg.pt.y<r.bottom
}).map(|(_,h)|h).unwrap_or_default();
if to!=d.target{d.target=to;return self.render(false,true);}
return Ok(());
}
            }
            if msg.message==WM_LBUTTONUP{
d.moved|=msg.pt.x.abs_diff(d.point.x)>6||msg.pt.y.abs_diff(d.point.y)>6;
                let Some(d)=self.displays.drag.take()else{return Ok(());};
                let _=unsafe{ReleaseCapture()};
                if d.moved{
                    for x in &self.displays.rest{
                        if let Some(target)=&x.dock && (unsafe{WindowFromPoint(msg.pt)})==target.h{
                            transfer(&d,&x.screen);
                            break;
                        }
                    }
                    self.mouse=None;self.hover=None;
                    return self.render(false,true);
                }
            }
        }
        self.message(msg)
    }
    pub(super) fn cancel_drag(&mut self){
        if self.displays.drag.take().is_some(){unsafe{let _=ReleaseCapture();}}
    }
}
unsafe fn cursor_position()->Result<POINT>{let mut p=POINT::default();unsafe{GetCursorPos(&mut p)?;}Ok(p)}
fn transfer(d:&Drag,to:&Screen){
    unsafe{
        for &h in &d.windows{
            if !apps::same(h,&d.exe)||!IsWindowVisible(h).as_bool()||IsIconic(h).as_bool(){continue;}
            let from=MonitorFromWindow(h,MONITOR_DEFAULTTONEAREST);
            if from==to.monitor{continue;}
            let mut info=MONITORINFO{cbSize:size_of::<MONITORINFO>()as _,..Default::default()};
            if !GetMonitorInfoW(from,&mut info).as_bool(){continue;}
            let max=IsZoomed(h).as_bool();
            let mut r=RECT::default();
            if max{
                let mut wp=WINDOWPLACEMENT{length:size_of::<WINDOWPLACEMENT>() as _,..Default::default()};
                if GetWindowPlacement(h,&mut wp).is_err(){continue;}
                r=wp.rcNormalPosition;
                let dx=info.rcWork.left-info.rcMonitor.left;
                let dy=info.rcWork.top-info.rcMonitor.top;
                r.left+=dx;r.right+=dx;r.top+=dy;r.bottom+=dy;
                let _=ShowWindow(h,SW_RESTORE);
            }else if GetWindowRect(h,&mut r).is_err(){continue;}
            let p=project(r,info.rcWork,to.work);
            let _=SetWindowPos(h,None,p.left,p.top,p.right-p.left,p.bottom-p.top,SWP_NOZORDER|SWP_NOACTIVATE|SWP_NOOWNERZORDER);
            if max{let _=ShowWindow(h,SW_MAXIMIZE);}
        }
    }
}
fn project(r:RECT,a:RECT,b:RECT)->RECT{
    let axis=|x:i32,y:i32,lo:i32,hi:i32,l:i32,h:i32|{
        let scale=(h-l).max(1) as f64/(hi-lo).max(1) as f64;
        let length=(((y-x) as f64*scale).round() as i32).clamp(1,(h-l).max(1));
        let start=(l+((x-lo)as f64*scale).round()as i32).clamp(l,(h-length).max(l));
        (start,start+length)
    };
    let (left,right)=axis(r.left,r.right,a.left,a.right,b.left,b.right);
    let (top,bottom)=axis(r.top,r.bottom,a.top,a.bottom,b.top,b.bottom);
    RECT{left,top,right,bottom}
}
#[test]
fn negative_origin(){
    let source=RECT{left:0,top:0,right:2000,bottom:1000};
    let dest=RECT{left:-1000,top:30,right:0,bottom:530};
    assert_eq!(project(RECT{left:200,top:100,right:1200,bottom:700},source,dest),RECT{left:-900,top:80,right:-400,bottom:380});
}
