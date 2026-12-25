use super::*;
use windows::Win32::UI::Shell::{IDesktopWallpaper,DesktopWallpaper,DSS_SLIDESHOW};
use std::{collections::HashMap,path::PathBuf};
pub type Color=[f32;3];
pub fn rgb(c:[u8;3])->Color{c.map(|b|b as f32/255.)}
pub fn dark_text(c:Color)->bool{
    let [r,g,b]=c.map(|v|if v<=0.04045{v/12.92}else{((v+0.055)/1.055).powf(2.4)});
    0.2126*r+0.7152*g+0.0722*b>0.179
}

pub struct Glass{
    from:[Color;2],to:[Color;2],pub current:[Color;2],phase:Spring,
}
impl Glass{
    pub fn new(c:Color)->Self{Self{from:[c;2],to:[c;2],current:[c;2],phase:Default::default()}}
    pub fn set(&mut self,next:[Color;2]){
        if self.to!=next{self.from=self.current;self.to=next;self.phase=Default::default();}
    }
    pub fn changing(&self)->bool{self.current!=self.to}
pub fn tick(&mut self,f:&mut Frame){
        if self.current==self.to{return;}
        let a=f.step(&mut self.phase,1.,40.);
        for i in 0..2{
            for j in 0..3{
                self.current[i][j]=if a==1.{self.to[i][j]}else{self.from[i][j]+(self.to[i][j]-self.from[i][j])*a};
            }
        }
    }
}
fn sample(p:&PathBuf)->Option<[Color;2]>{
    if !["png","jpg","jpeg","bmp","webp","jfif","tif","tiff"].iter().any(|e|p.extension().is_some_and(|v|v.eq_ignore_ascii_case(e))){return None;}
    let name=p.to_string_lossy().to_lowercase();
    if name.contains("wallpaper_engine")||name.contains("lively wallpaper"){return None;}
    let bitmap=quicklook::decode(p,(64,36)).ok()?;
    let row=bitmap.w as usize*4;
    let strip=row*((bitmap.h as usize/8).max(1));
    let avg=|buf:&[u8]|{
        let mut sum=[0u32;3];let mut weight=0;
        for px in buf.chunks_exact(4){
            for k in 0..3{sum[k]+=px[2-k] as u32;}
            weight+=px[3] as u32;
        }
        (weight>0).then(||sum.map(|v|v as f32/weight as f32))
    };
    let bytes=bitmap.pixels.as_slice();
    Some([avg(&bytes[..strip])?,avg(&bytes[bytes.len()-strip..])?])
}
unsafe fn owned(s:PWSTR)->String{
    if s.is_null(){return String::new();}
    unsafe{
        let result=s.to_hstring().to_string_lossy();
        CoTaskMemFree(Some(s.0.cast()));
        result
    }
}
fn paths()->Result<Vec<(RECT,PathBuf)>>{
    unsafe{
        let svc:IDesktopWallpaper=CoCreateInstance(&DesktopWallpaper,None,CLSCTX_ALL)?;
        if let Ok(status)=svc.GetStatus() && status.0&DSS_SLIDESHOW.0!=0{return Ok(vec![]);}
        let mut rows=vec![];
        for i in 0..svc.GetMonitorDevicePathCount()?{
            let Ok(raw)=svc.GetMonitorDevicePathAt(i)else{continue;};
            let id=HSTRING::from(owned(raw));
            if id.is_empty(){continue;}
            let Ok(r)=svc.GetMonitorRECT(&id)else{continue;};
            if r.bottom<=r.top||r.right<=r.left{continue;}
            let Ok(raw)=svc.GetWallpaper(&id)else{continue;};
            let file=owned(raw);
            if !file.is_empty(){rows.push((r,PathBuf::from(file)));}
        }
        Ok(rows)
    }
}
pub type Response=(u64,Vec<(RECT,[Color;2])>);
pub fn request(state:&mut display::Manager,cfg:&Config){
    state.serial+=1;
    let id=state.serial;
    let fallback=[rgb(cfg.fallback);2];
    if !cfg.adaptive{state.colors(&[],fallback);return;}
    let tx=state.send.clone();
    let _=std::thread::Builder::new().name("Wallpaper edges".into()).spawn(move||unsafe{
        if CoInitializeEx(None,COINIT_APARTMENTTHREADED).is_err(){return;}
        let rows=paths().unwrap_or_else(|_|{
            let mut buf=[0;1024];
            if GetSystemMetrics(SM_CMONITORS)==1 && SystemParametersInfoW(SPI_GETDESKWALLPAPER,buf.len() as _,Some(buf.as_mut_ptr().cast()),Default::default()).is_ok(){
                let end=buf.iter().position(|x|*x==0).unwrap_or(buf.len());
                vec![(RECT::default(),PathBuf::from(String::from_utf16_lossy(&buf[..end])))]
            }else{vec![]}
        });
        let mut cache=HashMap::new();
        let result=rows.into_iter().map(|(r,p)|{
            let color=*cache.entry(p.clone()).or_insert_with(||sample(&p).unwrap_or(fallback));
            (r,color)
        }).collect();
        CoUninitialize();
        if tx.send((id,result)).is_ok(){notify(TINT_READY);}
    });
}
#[test]
fn contrast(){assert!(dark_text([1.;3]));assert!(!dark_text([0.10;3]));}
