use super::*;
use std::sync::{atomic::AtomicIsize,mpsc};
use toml::{Table,Value};
use windows::Win32::System::Registry::*;

pub const CLOSE:u32=WM_APP+53;
pub const REDRAW:u32=WM_APP+54;
const RESULTS:u32=WM_APP+55;
static ACTIVE:AtomicIsize=AtomicIsize::new(0);
pub fn owns(h:HWND)->bool{!h.is_invalid()&&ACTIVE.load(Ordering::Relaxed)==h.0 as isize}
fn invalid(reason:impl ToString)->Error{Error::new(E_INVALIDARG,reason.to_string())}

fn chord(s:&str)->Result<(HOT_KEY_MODIFIERS,u32)>{
    let mut mods=MOD_NOREPEAT;
    let mut key=None;
    for part in s.to_ascii_uppercase().split('+').map(str::trim){
        match part{
            "ALT"=>mods|=MOD_ALT,"SHIFT"=>mods|=MOD_SHIFT,"CTRL"=>mods|=MOD_CONTROL,"WIN"=>mods|=MOD_WIN,
            _ if key.is_none()=>key=Some(match part{
                "SPACE"=>VK_SPACE.0 as u32,
                k if k.len()==1 && k.as_bytes()[0].is_ascii_alphanumeric()=>k.as_bytes()[0] as u32,
                _=>return Err(invalid("Use one letter, digit or Space with a modifier."))
            }),
            _=>return Err(invalid("Only one key per shortcut is supported.")),
        }
    }
    if mods==MOD_NOREPEAT||key.is_none(){return Err(invalid("Use a modifier and a key, e.g. Alt+Shift+D."));}
    Ok((mods,key.unwrap_or_default()))
}
pub fn register(h:HWND,id:i32,s:&str)->Result<()>{
    let (mods,key)=chord(s)?;
    unsafe{RegisterHotKey(Some(h),id,mods,key)}
}

const RUN:&str=r"Software\Microsoft\Windows\CurrentVersion\Run";
const APP:&str=env!("CARGO_PKG_NAME");
fn startup()->bool{game_mode::registry(HKEY_CURRENT_USER,RUN,APP).is_some()}
fn set_startup(on:bool)->Result<()>{
    unsafe{
        let key=HSTRING::from(RUN);
        let name=HSTRING::from(APP);
        if !on{
            let e=RegDeleteKeyValueW(HKEY_CURRENT_USER,&key,&name);
            if e!=ERROR_FILE_NOT_FOUND{e.ok()?;}
        }else{
            let path=std::env::current_exe().map_err(invalid)?;
            let data=format!("\"{}\"\0",path.display()).encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>();
            RegSetKeyValueW(HKEY_CURRENT_USER,&key,&name,REG_SZ.0,Some(data.as_ptr().cast()),data.len()as _).ok()?;
        }
    }
    Ok(())
}
enum Kind{
    Toggle,Choice(&'static [&'static str]),Text(&'static str),List,Slider(f64,f64,f64),Action
}
use Kind::*;
struct Row(&'static str,&'static str,Kind,&'static str);
const TABS:[&str;5]=["General","Bar & Dock","Appearance","Games","Backup"];
const GENERAL:&[Row]=&[
Row("taskbar_mode","Windows taskbar",Choice(&["none","autohide","hide"]),"Choose how Windows shows its taskbar while the overlay runs."),
Row("startup","Start at sign-in",Toggle,"Run this copy for your Windows account when you sign in."),
Row("search_hotkey","Search shortcut",Text("Alt+Space"),"Open Search with a key combination such as Ctrl+Space."),
Row("reveal_hotkey","Reveal shortcut",Text("Alt+Shift+D"),"Temporarily bring back the bar and Dock under your pointer."),
Row("search_override_win_key","Use Windows key",Toggle,"Warning: tapping Win opens Search instead of Windows Start."),
Row("auto_hide","Auto-hide",Toggle,"Move both surfaces away until you pause at a screen edge."),
Row("multi_display","Multiple displays",Toggle,"Place a separate menu bar and Dock on each connected display."),
Row("primary_only_dock","Primary Dock only",Toggle,"Keep menu bars on other displays but remove their Docks.")
];
const DOCK:&[Row]=&[
Row("dock_size","Icon size",Slider(24.,96.,48.),"Choose the resting icon size in logical pixels."),
Row("max_magnification","Magnification",Slider(1.,2.2,1.65),"Set how large icons grow under the pointer."),
Row("dock_margin","Dock margin",Slider(0.,64.,8.),"Leave space below the Dock."),
Row("auto_hide_dwell_ms","Edge delay (ms)",Slider(60.,1000.,100.),"How long to pause at the edge before showing hidden controls."),
Row("clock_format","Clock format",Text("HH:mm"),"Use HH:mm for 24 hours or h:mm tt for AM and PM."),
Row("show_clock","Clock",Toggle,"Show the time and calendar button."),
Row("show_wifi","Wi-Fi",Toggle,"Show the connection icon."),
Row("show_volume","Volume",Toggle,"Show the speaker icon."),
Row("menu_logo_path","Menu logo",Text(""),"Enter the full path to a logo image. Clear to reset."),
Row("previews_enabled","Window previews",Toggle,"See open windows when you pause on a Dock icon."),
Row("minimize_arc_enabled","Minimize arc",Toggle,"Animate windows toward their icons when minimizing."),
Row("search_enabled","Search",Toggle,"Enable the menu magnifier and search shortcut."),
Row("control_center_enabled","Control Center",Toggle,"Save your preference for builds with quick controls."),
Row("launchpad_enabled","Launchpad",Toggle,"Enable the Launchpad application grid with folders."),
Row("launchpad_custom_layout","Launchpad layout",Toggle,"Allow drag-to-reorder and custom folders persisted to disk."),
Row("explorer_space_quicklook","Explorer Space Quick Look",Toggle,"Press Space on a selected File Explorer item to preview it."),
Row("screenshots_enabled","Screenshots",Toggle,"Save your preference for builds with screen capture."),
Row("app_menu_enabled","Application menu",Toggle,"Click the active app name to access its menu."),
Row("today_enabled","Today",Toggle,"Show local events when you click the clock."),
Row("folder_stacks_enabled","Folder stacks",Toggle,"Browse pinned folders directly from the Dock.")
];
const APPEARANCE:&[Row]=&[
Row("glass_opacity","Glass opacity",Slider(0.,1.,0.54),"Move right for a stronger background."),
Row("adaptive_wallpaper_tint","Wallpaper tint",Toggle,"Sample the top and bottom edges when the wallpaper changes."),
Row("tint_fallback_hex","Fallback color",Text("#1E1E24"),"Use this #RRGGBB color when the wallpaper cannot be read."),
Row("reduce_transparency","Reduce transparency",Choice(&["auto","on","off"]),"Auto follows the Windows transparency setting."),
Row("refresh","Refresh Tint",Action,"Read the current wallpaper once using the applied settings.")
];
const GAMES:&[Row]=&[
Row("game_mode_enabled","Game mode",Toggle,"Hide the bar and Dock on the active game's display."),
Row("game_allowlist","Always hide for",List,"Enter executable names or full paths separated by semicolons."),
Row("game_denylist","Never hide for",List,"Exclusions override automatic detection and the allowlist."),
Row("scan","Scan Steam & Epic Games",Action,"Review local game executables and choose which ones to add.")
];
const BACKUP:&[Row]=&[
Row("export","Export setup",Action,"Save applied settings, event data and icon paths in a TOML file."),
Row("import","Import setup",Action,"Review changes and save config.toml.bak before replacing settings.")
];

const WIDTH:f32=612.;
const ROW:f32=54.;
const LIST:f32=98.;
struct Review{games:Vec<game_mode::Game>,checked:Vec<bool>}
// Settings repaints only on input. An HWND-bound software target avoids growing
// the shell's long-lived composition surface pool for a short-lived dialog.
use windows::Win32::Graphics::{Direct2D::{Common::*,*},DirectWrite::*};
struct Window{
    h:HWND,bounds:RECT,target:Option<ID2D1HwndRenderTarget>
}
impl Window{
    fn new()->Result<Self>{
        unsafe{
            let h=CreateWindowExW(WS_EX_TOPMOST|WS_EX_TOOLWINDOW,CLASS,w!("Settings"),WS_POPUP,
                0,0,1,1,None,None,Some(GetModuleHandleW(None)?.into()),None)?;
            Ok(Self{h,bounds:RECT::default(),target:None})
        }
    }
    fn draw(&mut self,g:&Graphics,x:f32,y:f32,w:f32,h:f32,paint:impl FnOnce(&Canvas))->Result<()>{
        unsafe{
            let px=|v:f32|(v*g.dpi).round()as i32;
            let (left,top)=(px(x)+g.origin.x,px(y)+g.origin.y);
            let (width,height)=(px(w).max(1),px(h).max(1));
            let bounds=RECT{left,top,right:left+width,bottom:top+height};
            if self.bounds!=bounds{
                SetWindowPos(self.h,Some(HWND_TOPMOST),left,top,width,height,SWP_NOACTIVATE|SWP_SHOWWINDOW)?;
                self.bounds=bounds;
                self.target=None;
            }
            if self.target.is_none(){
                let factory:ID2D1Factory=D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED,None)?;
                let props=D2D1_RENDER_TARGET_PROPERTIES{r#type:D2D1_RENDER_TARGET_TYPE_SOFTWARE,..Default::default()};
                self.target=Some(factory.CreateHwndRenderTarget(&props,&D2D1_HWND_RENDER_TARGET_PROPERTIES{
                    hwnd:self.h,pixelSize:D2D_SIZE_U{width:width as _,height:height as _},..Default::default()
                })?);
            }
            let target=self.target.as_ref().ok_or_else(||invalid("Unable to create settings surface"))?;
            target.SetDpi(96.*g.dpi,96.*g.dpi);
            let brush=target.CreateSolidColorBrush(&g.ink(1.),None)?;
            target.BeginDraw();
            let [r,g0,b]=g.glass;
            target.Clear(Some(&D2D1_COLOR_F{r,g:g0,b,a:1.}));
            paint(&Canvas{g,target,brush});
            if let Err(error)=target.EndDraw(None,None){
                self.target=None;
                if error.code()==windows::Win32::Foundation::D2DERR_RECREATE_TARGET{notify(REDRAW);return Ok(());}
                return Err(error);
            }
            Ok(())
        }
    }
}
impl Drop for Window{
    fn drop(&mut self){
        self.target.take();
        unsafe{let _=DestroyWindow(self.h);}
    }
}
struct Canvas<'a>{g:&'a Graphics,target:&'a ID2D1HwndRenderTarget,brush:ID2D1SolidColorBrush}
impl Canvas<'_>{
    fn text(&self,s:&str,area:D2D_RECT_F,a:f32,center:bool){
        unsafe{
            let font=&self.g.font;
            let _=font.SetTextAlignment(if center{DWRITE_TEXT_ALIGNMENT_CENTER}else{DWRITE_TEXT_ALIGNMENT_LEADING});
            let _=font.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            self.brush.SetColor(&self.g.ink(a));
            self.target.DrawText(&s.encode_utf16().collect::<Vec<_>>(),font,&area,&self.brush,D2D1_DRAW_TEXT_OPTIONS_CLIP,DWRITE_MEASURING_MODE_NATURAL);
        }
    }
    fn round(&self,area:D2D_RECT_F,radius:f32,[r,g,b,a]:[f32;4]){
        unsafe{
            self.brush.SetColor(&D2D1_COLOR_F{r,g,b,a});
            self.target.FillRoundedRectangle(&D2D1_ROUNDED_RECT{rect:area,radiusX:radius,radiusY:radius},&self.brush);
        }
    }
    fn selection(&self,area:D2D_RECT_F,a:f32){
        self.round(area,8.,[0.22,0.48,0.92,a]);
    }
}

pub struct Settings{
    panel:Window,tab:usize,page:usize,rows:usize,
    draft:Table,help:String,scale:f32,
    library:Option<mpsc::Receiver<Vec<game_mode::Game>>>,review:Option<Review>,
}
impl Settings{
    fn new(_g:&Graphics,c:&Config)->Result<Self>{
        let panel=Window::new()?;
ACTIVE.store(panel.h.0 as _,Ordering::Relaxed);
        let mut draft=c.table();
        draft.insert("startup".into(),startup().into());
        Ok(Self{panel,tab:0,page:0,rows:6,draft,help:"Select ? for help. Apply saves all tabs.".into(),scale:1.,library:None,review:None})
    }
    fn items(&self)->&'static [Row]{
        [GENERAL,DOCK,APPEARANCE,GAMES,BACKUP][self.tab]
    }
    fn yes(&self,k:&str)->bool{
        self.draft.get(k).and_then(Value::as_bool).unwrap_or(!matches!(k,"multi_display"|"auto_hide"|"primary_only_dock"|"search_override_win_key"|"startup"|"control_center_enabled"|"launchpad_enabled"|"screenshots_enabled"))
    }
    fn string(&self,k:&str,default:&str)->String{
        self.draft.get(k).and_then(Value::as_str).unwrap_or(default).to_string()
    }
    fn paths(&self,k:&str)->Vec<String>{
        self.draft.get(k).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(String::from).collect()
    }
    pub fn edit(&mut self,k:&str,text:&str){
        let v=if matches!(k,"game_allowlist"|"game_denylist"){
            Value::Array(text.split(';').map(str::trim).filter(|v|!v.is_empty()).map(|v|Value::String(v.to_lowercase())).collect())
        }else{Value::String(text.trim().into())};
        self.draft.insert(k.into(),v);
    }
    fn hint(&self,k:&str,g:&Graphics)->&'static str{
        match k{
            "primary_only_dock" if !self.yes("multi_display")=>"Multiple displays is off. Dragging between Docks needs two Docks.",
            "primary_only_dock" if self.yes(k)=>"One Dock disables dragging between displays.",
            "adaptive_wallpaper_tint" if !self.yes(k)=>"Both surfaces use the fallback color.",
"search_override_win_key" if !self.yes("search_enabled")=>"Search is off. The Windows key keeps its normal action.",
"glass_opacity" if self.string("reduce_transparency","auto")=="on"||g.solid&&self.string("reduce_transparency","auto")=="auto"=>"Solid surfaces override the opacity slider.",
            "auto_hide_dwell_ms" if !self.yes("auto_hide")=>"Enable auto-hide to use the edge delay.",
            "search_override_win_key" if self.yes(k)=>"Warning • Replaces the Start menu on a Windows key tap.",
            "search_hotkey" if !self.yes("search_enabled")=>"Search is off.",
            "control_center_enabled"|"launchpad_enabled"|"screenshots_enabled"=>"This feature is unavailable in this build.",
            "game_allowlist"|"game_denylist" if !self.yes("game_mode_enabled")=>"Game mode is off.",
            "clock_format" if !self.yes("show_clock")=>"The clock is hidden.",
            "minimize_arc_enabled" if !motion()=>"Windows has turned off animations.",
            _=>""
        }
    }
    fn count(&self)->usize{self.review.as_ref().map_or(self.items().len(),|v|v.games.len())}
    fn height(&self)->f32{LIST+ROW*self.rows as f32+94.}
    fn draw(&mut self,g:&mut Graphics,screen:&display::Screen)->Result<()>{
        let area=screen.work;
        let w=(area.right-area.left)as f32/g.dpi;
        let h=(area.bottom-area.top)as f32/g.dpi;
        
        self.scale=g.scale.min(w/WIDTH).min(h/(LIST+ROW*3.+94.));
        self.rows=(((h/self.scale-LIST-94.)/ROW).floor()as usize).clamp(3,8);
        self.page=self.page.min(self.count().saturating_sub(1)/self.rows);
        let height=self.height();
        let x=(area.left-g.origin.x)as f32/g.dpi+(w-WIDTH*self.scale)*0.5;
        let y=(area.top-g.origin.y)as f32/g.dpi+(h-height*self.scale)*0.5;
        let scale=self.scale;
        g.tint([0.12,0.13,0.18]);
        let start=self.page*self.rows;
        let title=if self.review.is_some(){"Select games to add"}else{"Settings"};
        
        let rows=self.items();
        let contents:Vec<_>=(start..(start+self.rows).min(self.count())).map(|i|{
            if let Some(r)=&self.review{
                let a=&r.games[i];
                return (format!("{}  {}",if r.checked[i]{"☑"}else{"☐"},a.name),a.path.clone(),String::new(),None);
            }
            let Row(k,label,kind,_)=&rows[i];
            let mut slider=None;
            let v=match kind{
                Toggle=>if self.yes(k){"On".into()}else{"Off".into()},
                Text(s)=>self.string(k,s),
                Choice(opts)=>self.string(k,opts[0]),
                List=>format!("{} entries  ›",self.paths(k).len()),
                Slider(lo,hi,d)=>{
                    let n=self.draft.get(*k).and_then(|v|v.as_float().or_else(||v.as_integer().map(|i|i as f64))).unwrap_or(*d);
                    slider=Some(((n-lo)/(hi-lo)).clamp(0.,1.)as f32);
                    format!("{n:.2}")
                }
                Action if *k=="scan"&&self.library.is_some()=>"Scanning…".into(),
                Action=>"Open  ›".into()
            };
            (label.to_string(),self.hint(k,g).into(),v,slider)
        }).collect();
        let last=self.review.is_some();
        let page=format!("{} / {}",self.page+1,self.count().max(1).div_ceil(self.rows));
        self.panel.draw(g,x,y,WIDTH*scale,height*scale,|g|{
            let area=|x,y,w,h|rect(x*scale,y*scale,w*scale,h*scale);
            let button=|s:&str,x,y,w,on|{
                if on{g.selection(area(x,y,w,30.),0.84);}
                g.text(s,area(x,y,w,30.),1.,true);
            };

            g.text(title,area(22.,9.,490.,32.),1.,false);
            button("×",556.,8.,36.,false);
            if last{g.text("Click each game to select its executable.",area(22.,49.,555.,32.),0.76,false);}
            else{for (i,t) in TABS.iter().enumerate(){button(t,16.+116.*i as f32,49.,114.,self.tab==i);}}
            for (i,(label,note,value,slider)) in contents.iter().enumerate(){
                let y=LIST+ROW*i as f32;
                g.text(label,area(24.,y,if last{565.}else{270.},29.),1.,false);
                if !last{
                    if let Some(f)=slider{
                        g.round(area(300.,y+13.,170.,4.),2.,[0.43,0.5,0.62,1.]);
                        g.round(area(300.+160.*f,y+8.,13.,13.),6.,[0.3,0.72,1.,1.]);
                    }
                    let x=if slider.is_some(){475.}else{298.};
                    button(if value.is_empty(){"Edit…"}else{value},x,y,548.-x,value=="On");
                    button("?",556.,y,34.,false);
                }
                g.text(note,area(24.,y+28.,560.,22.),0.7,false);
            }
            g.text(&self.help,area(22.,height-87.,570.,34.),0.9,false);
            button("‹",18.,height-43.,35.,false);
            button(&page,56.,height-43.,68.,false);
            button("›",127.,height-43.,35.,false);
            button("Cancel",368.,height-43.,98.,false);
            button(if last{"Add selected"}else{"Apply"},470.,height-43.,123.,true);
        })?;
        Ok(())
    }
}
impl Drop for Settings{
    fn drop(&mut self){ACTIVE.store(0,Ordering::Relaxed);}
}

impl Ui{
    pub fn bind_reveal(&mut self){
self.reveal_bound=false;
        unsafe{let _=UnregisterHotKey(Some(self.bar.h),REVEAL);}
        if (self.cfg.game||self.cfg.hide)&&let Err(e)=register(self.bar.h,REVEAL,&self.cfg.value("reveal_hotkey","Alt+Shift+D")){
            crate::log::warn(&format!("Reveal shortcut: {e}"));
        }else{self.reveal_bound=true;}
    }
    fn shortcut_status(&self)->Option<&'static str>{
if !self.reveal_bound{return Some("Reveal shortcut unavailable. Choose a different combination.");}
if self.cfg.search && !self.search.as_ref().is_some_and(|s|s.hotkey){return Some("Search shortcut unavailable. Choose a different combination.");}
None
}
fn save_settings(&mut self,s:&mut Settings,import:Option<backup::Setup>)->Result<()>{
        let mut draft=s.draft.clone();
        let run=draft.remove("startup").and_then(|v|v.as_bool()).unwrap_or_default();
        let mut local=None;
let candidate=if let Some(bundle)=&import{&bundle.config}else{
local.insert(Config::parse(self.cfg.file(),&toml::to_string_pretty(&draft).map_err(invalid)?).map_err(invalid)?)
};
        let a=candidate.value("search_hotkey","Alt+Space");
        let b=candidate.value("reveal_hotkey","Alt+Shift+D");
        if candidate.search && chord(&a)?==chord(&b)?{return Err(invalid("Choose two different shortcuts."));}
        chord(&b)?;
        let cards=if candidate.previews_enabled&&self.cards.is_none(){Some(preview::Preview::new(&self.g)?)}else{None};
        let change=candidate.taskbar!=self.cfg.taskbar;
        let old=startup();
        let startup_changed=import.is_none()&&run!=old;
        let write=||->Result<()>{
            if change{taskbar::Guard::change(candidate.taskbar)?;}
            if startup_changed{set_startup(run)?;}
            if let Some(bundle)=&import{backup::install(bundle)}else{candidate.store().map_err(invalid)}
        };
        if let Err(e)=write(){
            if startup_changed{let _=set_startup(old);}
            if change{let _=taskbar::Guard::change(self.cfg.taskbar);}
            return Err(e);
        }
        let next=import.map(|b|b.config).or(local).ok_or_else(||invalid("Missing settings"))?;
        let reload=self.cfg.adaptive!=next.adaptive;
        self.cfg=next;
        self.cancel_drag();
        self.search=None;
        self.bind_reveal();
        if self.cfg.search||self.cfg.quicklook&&(self.cfg.dock.stacks||self.cfg.dock.downloads){
            self.search=Some(search::Search::new(self.bar.h,&self.cfg));
        }
        self.dismiss_cards();
        self.launchpad.set_custom_layout(self.cfg.launchpad_custom_layout);
        if !self.cfg.launchpad_enabled{self.launchpad.close();}
        self.explorer_ql.set_enabled(self.cfg.explorer_space_quicklook,self.displays.hidden);
        if !self.cfg.previews_enabled{self.cards=None;}else if cards.is_some(){self.cards=cards;}
        if !self.cfg.minimize_arc_enabled{self.proxy=None;}else if self.proxy.is_none(){self.proxy=minimize_anim::Proxy::new().ok();}
        unsafe{windows::Win32::UI::Shell::DragAcceptFiles(self.dock.h,self.cfg.dock.stacks);}
self.tiles=dock_items::Dock::new(self.bar.h,self.dock.h,&self.cfg.dock);
        self.today=None;
        self.apps.clear();
self.foreground=None;
        self.g.invalidate_icons();
        self.metrics()?;
        self.refresh();
        if !self.cfg.adaptive||reload{wallpaper_tint::request(&mut self.displays,&self.cfg);}
        s.draft=self.cfg.table();
        s.draft.insert("startup".into(),startup().into());
        s.help=self.shortcut_status().unwrap_or("Settings applied.").into();
        self.render(true,true)
    }
    fn bundle(&mut self,s:&mut Settings,save:bool)->Result<()>{
        if !self.cfg.enabled("backup_enabled"){s.help="Backup is disabled in config.toml.".into();return Ok(());}
        let owner=s.panel.h;
        let path=match backup::file(owner,save){
            Err(e) if e.code()==HRESULT::from_win32(ERROR_CANCELLED.0)=>return Ok(()),
            other=>other?
        };
        if save{
            backup::export(&self.cfg,&path)?;
            s.help="Setup exported.".into();
        }else{
            let setup=backup::inspect(&self.cfg,&path)?;
            if unsafe{MessageBoxW(Some(owner),&HSTRING::from(&setup.summary),w!("Import setup"),MB_YESNO|MB_ICONWARNING|MB_DEFBUTTON2)}==IDYES{
                self.save_settings(s,Some(setup))?;
                s.help=self.shortcut_status().unwrap_or("Setup imported. The previous config is in config.toml.bak.").into();
            }
        }
        Ok(())
    }
    fn setting_click(&mut self,s:&mut Settings,x:f32,y:f32)->Result<bool>{
        let height=s.height();
        if y<43. && x>=550.{return Ok(true);}
        if y>=height-51.{
            if x<54.{s.page=s.page.saturating_sub(1);}
            else if (124. ..170.).contains(&x){s.page+=1;}
            else if x>=362.{
                if let Some(r)=s.review.take(){
                    if x>=470.{
                        let mut selected=s.paths("game_allowlist");
                        for (game,keep) in r.games.into_iter().zip(r.checked){
                            if keep&&!selected.iter().any(|p|p.eq_ignore_ascii_case(&game.path)){selected.push(game.path);}
                        }
                        s.edit("game_allowlist",&selected.join(";"));
                        s.help="Selection added. Click Apply to save.".into();
                    }
                    s.page=0;
                }else if x<470.{return Ok(true);}
                else{self.save_settings(s,None)?;return Ok(!self.cfg.enabled("settings_enabled"));}
            }
        }else if (47. ..84.).contains(&y)&&s.review.is_none(){
            s.tab=(((x-16.)/116.)as usize).min(4);s.page=0;
            s.help="Select ? for help. Apply saves all tabs.".into();
        }else if (LIST..LIST+ROW*s.rows as f32).contains(&y){
            let i=s.page*s.rows+((y-LIST)/ROW) as usize;
            if let Some(r)=&mut s.review{
                if let Some(b)=r.checked.get_mut(i){*b=!*b;}
                return Ok(false);
            }
            let Some(&Row(k,label,ref kind,hint))=s.items().get(i)else{return Ok(false);};
            s.help=hint.into();
if k=="taskbar_mode"&&!s.draft.contains_key(k){s.draft.insert(k.into(),"none".into());}
            if x>=550.{return Ok(false);}
if k=="scan" && !s.yes("game_mode_enabled"){s.help="Enable Game mode to scan for games.".into();return Ok(false);}
if k=="search_override_win_key"&&!s.yes(k)&&unsafe{MessageBoxW(Some(s.panel.h),w!("A tap on the Windows key will open Search instead of Start. Continue?"),w!("Windows shortcut"),MB_YESNO|MB_ICONWARNING|MB_DEFBUTTON2)}!=IDYES{return Ok(false);}
            let v=match kind{
                Toggle=>Some(Value::Boolean(!s.yes(k))),
                Choice(options)=>{
                    let current=s.string(k,options[0]);
                    let i=options.iter().position(|v|*v==current).unwrap_or_default();
                    Some(Value::String(options[(i+1)%options.len()].into()))
                }
                Slider(lo,hi,_)=>{
                    if x<285.{return Ok(false);}
                    let n=lo+((x-300.)as f64/160.).clamp(0.,1.)*(hi-lo);
                    Some(if *hi>3.{Value::Integer(n.round()as _)}else{Value::Float((n*100.).round()/100.)})
                }
                List|Text(_)=>{
                    let value=if let Text(default)=kind{s.string(k,default)}else{s.paths(k).join(";")};
                    self.entry=Some(input_box::Entry::new(input_box::Field::Setting(k),label,&value,self.g.dpi*s.scale)?);
                    None
                }
                Action=>{
                    match k{
                        "refresh"=>{if self.cfg.adaptive{notify(WALL_CHANGE);}else{s.help="Enable wallpaper tint and click Apply first.".into();}},
                        "export"|"import"=>self.bundle(s,k=="export")?,
                        "scan" if s.library.is_none()=>{
                            let (tx,rx)=mpsc::channel();
                            std::thread::Builder::new().name("Game library".into()).spawn(move||{
                                let com=unsafe{CoInitializeEx(None,COINIT_MULTITHREADED)}.is_ok();
                                let list=game_mode::scan();
                                if com{unsafe{CoUninitialize();}}
                                if tx.send(list).is_ok(){notify(RESULTS);}
                            }).map_err(invalid)?;
                            s.library=Some(rx);
                        }
                        _=>{}
                    }
                    None
                }
            };
            if let Some(value)=v{s.draft.insert(k.into(),value);}
        }
        Ok(false)
    }
    fn release_settings(&mut self,s:Settings)->Result<()>{drop(s);Ok(())}
    fn preferences(&mut self,msg:&MSG)->Result<()>{
        if msg.message==SETTINGS && self.settings.is_none(){
            if !self.cfg.enabled("settings_enabled"){return Ok(());}
            let mut s=Settings::new(&self.g,&self.cfg)?;
if let Some(reason)=self.shortcut_status(){s.help=reason.into();}
self.settings=Some(s);
        }
        let Some(mut s)=self.settings.take()else{return Ok(());};
        let owner=s.panel.h;
        let mut activate=false;
        match msg.message{
            CLOSE=>return self.release_settings(s),
            WM_KEYDOWN if msg.wParam.0==VK_ESCAPE.0 as usize=>return self.release_settings(s),
            SETTINGS=>activate=true,
            RESULTS=>{
                if let Some(rx)=&s.library && let Ok(games)=rx.try_recv(){
                    s.library=None;
                    s.tab=3;s.page=0;
                    if games.is_empty(){s.help="No matching Steam or Epic installations were found.".into();}
                    else{
                        s.help=format!("{} executables found. Only selected paths will be added.",games.len());
                        s.review=Some(Review{checked:vec![false;games.len()],games});
                    }
                }
            }
            WM_LBUTTONUP=>{
                let p=s.panel.bounds;
                let scale=s.scale*self.g.dpi;
                match self.setting_click(&mut s,(msg.pt.x-p.left)as f32/scale,(msg.pt.y-p.top)as f32/scale){
                    Ok(true)=>return self.release_settings(s),Ok(false)=>{},Err(e)=>report(&e.to_string())
                }
            }
            REDRAW=>{},
            _=>{self.settings=Some(s);return Ok(());}
        }
        s.draw(&mut self.g,&self.displays.screen)?;
self.g.tint(self.displays.glass.current[0]);
        self.settings=Some(s);
        if activate{unsafe{let _=SetForegroundWindow(owner);}}
        Ok(())
    }
    pub fn settings_message(&mut self,msg:&MSG)->bool{
        if owns(msg.hwnd)||matches!(msg.message,SETTINGS|REDRAW|CLOSE|RESULTS){
            if let Err(e)=self.preferences(msg){report(&e.to_string());}
            return true;
        }
        false
    }
}
#[test]
fn shortcuts(){
    assert_eq!(chord("Alt+Shift+d").unwrap().1,68);
    assert!(chord("Space").is_err());
    assert!(chord("Win+A+B").is_err());
}
