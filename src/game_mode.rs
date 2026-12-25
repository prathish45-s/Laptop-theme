use super::*;
use std::{fs,io::{BufRead,BufReader},path::{Path,PathBuf},collections::BTreeMap};
use windows::{Data::Json::JsonObject,Win32::{System::Registry::*,UI::Shell::*}};

pub fn registry(root:HKEY,key:&str,name:&str)->Option<String>{
    let mut data=[0u16;4096];
    let mut len=size_of_val(&data) as u32;
    unsafe{RegGetValueW(root,&HSTRING::from(key),&HSTRING::from(name),RRF_RT_REG_SZ,None,Some(data.as_mut_ptr().cast()),Some(&mut len)).ok().ok()?;}
    Some(String::from_utf16_lossy(data.split(|c|*c==0).next()?))
}
pub fn number(key:&str,name:&str,default:u32)->u32{
    let mut n=0u32;
    if unsafe{RegGetValueW(HKEY_CURRENT_USER,&HSTRING::from(key),&HSTRING::from(name),RRF_RT_REG_DWORD,None,Some((&raw mut n).cast()),Some(&mut 4))}.is_ok(){n}else{default}
}
fn contains(list:&[String],exe:&str)->bool{
if exe.is_empty(){return false;}
    let name=exe.rsplit('\\').next().unwrap_or(exe);
    list.iter().any(|s|s==exe||s==name)
}
// All foreground queries run only at startup or in response to shell events.
pub fn active(cfg:&Config,monitors:&[display::Screen])->Option<String>{
    if !cfg.game{return None;}
    unsafe{
        let h=GetForegroundWindow();
        if h.is_invalid()||apps::pid(h)==std::process::id()||IsIconic(h).as_bool()||apps::shell(h){return None;}
        let path=apps::image(apps::pid(h)).unwrap_or_default().to_lowercase();
        if contains(&cfg.deny,&path){return None;}
        let monitor=MonitorFromWindow(h,MONITOR_DEFAULTTONULL);
        let screen=monitors.iter().find(|s|s.monitor==monitor)?;
        let state=SHQueryUserNotificationState().ok();
        let exclusive=matches!(state,Some(QUNS_RUNNING_D3D_FULL_SCREEN|QUNS_BUSY|QUNS_PRESENTATION_MODE));
        let mut r=RECT::default();
        GetWindowRect(h,&mut r).ok()?;
        let b=screen.bounds;
        let covers=r.left<=b.left+2&&r.right>=b.right-2&&r.top<=b.top+2&&r.bottom>=b.bottom-2;
        let borderless=GetWindowLongW(h,GWL_STYLE) as u32&WS_CAPTION.0==0;
        let matched=contains(&cfg.allow,&path);
        let ordinary=IsZoomed(h).as_bool()&&!borderless;
(matched || covers && !ordinary && (exclusive||borderless)).then(||screen.id.clone())
    }
}

#[derive(Clone,Debug)]
pub struct Game{pub name:String,pub path:String}
fn candidate(p:&Path)->bool{
    let s=p.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    s.ends_with(".exe")&&!["crash","redist","unins","setup","install","reporter","prereq","helper","anti_cheat","anticheat","dxweb","vcredist"].iter().any(|k|s.contains(k))
}
fn strings(text:&str)->Vec<String>{
    let mut values=vec![];
    let mut it=text.chars().peekable();
    while let Some(c)=it.next(){
        if c=='/'&&it.peek()==Some(&'/'){for ch in it.by_ref(){if ch=='\n'{break;}}}
        if c!='"'{continue;}
        let mut s=String::new();
        while let Some(ch)=it.next(){
            if ch=='"'{break;}
            if ch=='\\'&&matches!(it.peek(),Some('\\'|'"')){s.push(it.next().unwrap());}
            else{s.push(ch);}
        }
        values.push(s);
    }
    values
}
fn steam(root:PathBuf,out:&mut BTreeMap<String,Game>){
    let mut roots=vec![root.clone()];
    for sub in ["steamapps","config"]{
        if let Ok(txt)=fs::read_to_string(root.join(sub).join("libraryfolders.vdf")){
            for pair in strings(&txt).windows(2){
                if (pair[0].eq_ignore_ascii_case("path")||pair[0].parse::<usize>().is_ok()) && Path::new(&pair[1]).is_absolute(){
                    roots.push(PathBuf::from(&pair[1]));
                }
            }
        }
    }
    roots.sort();roots.dedup();
    for base in roots{
        let lib=base.join("steamapps");
        let Ok(files)=fs::read_dir(&lib)else{continue;};
        for manifest in files.flatten(){
            let filename=manifest.file_name().to_string_lossy().to_lowercase();
            if !filename.starts_with("appmanifest_")||!filename.ends_with(".acf"){continue;}
            let Ok(txt)=fs::read_to_string(manifest.path())else{continue;};
            let words=strings(&txt);
            let prop=|key:&str|words.windows(2).find(|p|p[0].eq_ignore_ascii_case(key)).map(|p|p[1].clone());
            let Some(dir)=prop("installdir")else{continue;};
            if Path::new(&dir).components().count()!=1||!matches!(Path::new(&dir).components().next(),Some(std::path::Component::Normal(_))){continue;}
            let title=prop("name").unwrap_or_else(||dir.clone());
            let mut tree=vec![(lib.join("common").join(dir),0)];
            let mut found=vec![];
            while let Some((p,level))=tree.pop(){
                let Ok(children)=fs::read_dir(p)else{continue;};
                for entry in children.flatten(){
                    let Ok(kind)=entry.file_type()else{continue;};
                    let p=entry.path();
                    let label=entry.file_name().to_string_lossy().to_lowercase();
                    if kind.is_dir()&&level<5&&!["redist","installer","prereq","support","crash","extras"].iter().any(|k|label.contains(k)){
                        tree.push((p,level+1));
                    }else if kind.is_file()&&candidate(&p){
                        found.push((label.contains("shipping"),entry.metadata().map(|m|m.len()).unwrap_or(0),p));
                    }
                }
            }
            found.sort_by(|a,b|b.cmp(a));
            for (_,_,p) in found.into_iter().take(4){add(out,&title,p);}
        }
    }
}
fn add(out:&mut BTreeMap<String,Game>,name:&str,p:PathBuf){
    if !candidate(&p)||!p.is_absolute()||!p.is_file(){return;}
    let path=p.to_string_lossy().to_string();
    out.insert(path.to_lowercase(),Game{name:name.to_owned(),path});
}
fn epic(json:&str,out:&mut BTreeMap<String,Game>){
    let Ok(o)=JsonObject::Parse(&HSTRING::from(json))else{return;};
let o=["installation","Installation","data"].iter().find_map(|name|o.GetNamedObject(&HSTRING::from(*name)).ok()).unwrap_or(o);
    let field=|keys:&[&str]|keys.iter().find_map(|k|o.GetNamedString(&HSTRING::from(*k)).ok().map(|v|v.to_string_lossy()));
    let root=field(&["InstallLocation","installLocation","install_location","install_path","installPath","installDir","install_directory","installationPath","path"]).unwrap_or_default();
    let name=field(&["DisplayName","displayName","display_name","appName","name"]).unwrap_or_else(||root.clone());
    if let Some(exe)=field(&["LaunchExecutable","launchExecutable","launch_executable","executable","exe","launchPath","launch_path"]){
        add(out,&name,PathBuf::from(root).join(exe));
    }else if Path::new(&root).is_absolute()&&let Ok(entries)=fs::read_dir(root){
        for e in entries.flatten(){add(out,&name,e.path());}
    }
}
pub fn scan()->Vec<Game>{
    let mut out=BTreeMap::new();
    let root=|key|std::env::var_os(key).map(PathBuf::from).unwrap_or_default();
    let valve=registry(HKEY_LOCAL_MACHINE,r"SOFTWARE\WOW6432Node\Valve\Steam","InstallPath").map(PathBuf::from).unwrap_or_else(||root("ProgramFiles(x86)").join("Steam"));
    steam(valve,&mut out);
    let mut dirs=vec![root("ProgramData").join(r"Epic\EpicGamesLauncher\Data\Manifests")];
    if let Some(dir)=registry(HKEY_LOCAL_MACHINE,r"SOFTWARE\WOW6432Node\Epic Games\EpicGamesLauncher","AppDataPath"){
        let p=PathBuf::from(dir);dirs.extend([p.join("Manifests"),p.clone()]);
    }
    dirs.sort();dirs.dedup();
    for d in dirs{
        if let Ok(files)=fs::read_dir(d){
            for f in files.flatten(){
                if f.path().extension().is_some_and(|e|e.eq_ignore_ascii_case("item")) && let Ok(data)=fs::read_to_string(f.path()){epic(&data,&mut out);}
            }
        }
    }
    let mut roots=vec![root("LOCALAPPDATA").join("com.epicgames.eglv2")];
    if let Some(key)=registry(HKEY_CURRENT_USER,r"Software\Epic Games\EpicGamesLauncher","AppDataPath"){roots.push(PathBuf::from(key));}
    roots.sort();roots.dedup();
for root in roots{
        if let Ok(file)=fs::File::open(root.join("installations.jsonl")){
            for line in BufReader::new(file).lines().map_while(std::result::Result::ok){epic(line.trim_start_matches('\u{feff}'),&mut out);}
        }
    }
    let mut games=out.into_values().collect::<Vec<_>>();
    games.sort_by_cached_key(|g|g.name.to_lowercase());
    games
}
#[test]
fn filters(){
    assert!(candidate(Path::new("demo-Win64-Shipping.exe")));
    assert!(!candidate(Path::new("CrashReportClient.exe")));
    assert_eq!(strings(r#""path" "C:\\Steam Library""#)[1],r"C:\Steam Library");
}
