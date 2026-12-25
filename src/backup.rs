use super::*;
use std::{fs,path::{Path,PathBuf}};
use windows::Win32::UI::Shell::*;
use toml::{Table,Value};
pub fn file(owner:HWND,save:bool)->Result<PathBuf>{
    unsafe{
        let dlg:IFileDialog=CoCreateInstance(if save{&FileSaveDialog}else{&FileOpenDialog},None,CLSCTX_INPROC_SERVER)?;
        dlg.SetFileTypes(&[Common::COMDLG_FILTERSPEC{pszName:w!("Frostbar configuration bundle"),pszSpec:w!("*.toml")}])?;
        dlg.SetDefaultExtension(w!("toml"))?;
        dlg.SetOptions(dlg.GetOptions()?|FOS_FORCEFILESYSTEM|FOS_NOCHANGEDIR|if save{FOS_OVERWRITEPROMPT}else{FOS_FILEMUSTEXIST})?;
        if save{dlg.SetFileName(w!("Frostbar-Setup.toml"))?;}
        dlg.Show(Some(owner))?;
        let s=dlg.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let p=PathBuf::from(s.to_hstring().to_os_string());
        CoTaskMemFree(Some(s.0.cast()));
        Ok(p)
    }
}
fn invalid(s:impl ToString)->Error{Error::new(E_INVALIDARG,s.to_string())}
fn read(p:&Path)->Result<String>{
    if fs::metadata(p).map_err(invalid)?.len()>8*1024*1024{return Err(invalid("File exceeds 8 MiB"));}
    fs::read_to_string(p).map_err(invalid)
}
pub fn export(cfg:&Config,path:&Path)->Result<()>{
    if path.canonicalize().unwrap_or_else(|_|path.to_path_buf()).parent()==cfg.directory().canonicalize().ok().as_deref() && ["config.toml","config.toml.bak","events.json","events.json.bak"].iter().any(|name|path.file_name().is_some_and(|v|v.eq_ignore_ascii_case(name))){return Err(invalid("Choose a different bundle filename."));}
    let mut bundle=Table::new();
    bundle.insert("schema_version".into(),1i64.into());
    bundle.insert("config_toml".into(),Value::String(read(&cfg.file())?));
    let events=cfg.directory().join("events.json");
    if events.exists(){bundle.insert("events_json".into(),Value::String(read(&events)?));}
    let mut icons=cfg.table().get("app_icons").and_then(Value::as_table).cloned().unwrap_or_default();
    if let Some(logo)=cfg.logo(){icons.insert("menu_logo".into(),logo.into());}
    bundle.insert("icons".into(),Value::Table(icons));
    let data=toml::to_string_pretty(&bundle).map_err(invalid)?;
    if data.len()>8*1024*1024{return Err(invalid("Bundle exceeds 8 MiB"));}
    let tmp=path.with_extension(format!("{}.export.tmp",std::process::id()));
fs::write(&tmp,data).and_then(|_|fs::rename(&tmp,path)).map_err(invalid)
}
pub struct Setup{
    pub config:Config,
    pub events:Option<String>,
    pub summary:String
}
pub fn inspect(cfg:&Config,path:&Path)->Result<Setup>{
    let bundle=read(path)?.parse::<Table>().map_err(invalid)?;
    if bundle.get("schema_version").and_then(Value::as_integer)!=Some(1){return Err(invalid("Unsupported backup version."));}
    let s=bundle.get("config_toml").and_then(Value::as_str).ok_or_else(||invalid("Missing configuration"))?;
    if s.trim().is_empty(){return Err(invalid("Empty configuration"));}
let config=Config::parse(cfg.file(),s).map_err(invalid)?;
    let table=config.table();
    let events=bundle.get("events_json").map(|v|v.as_str().ok_or_else(||invalid("Expected JSON text"))).transpose()?;
    if let Some(text)=events{
        let json=windows::Data::Json::JsonArray::Parse(&HSTRING::from(text))?;
        for i in 0..json.Size()?{
            let e=json.GetObjectAt(i)?;
            let _=e.GetNamedString(windows::core::h!("title"))?;
if e.HasKey(windows::core::h!("time"))?{let _=e.GetNamedString(windows::core::h!("time"))?;}
            if today::Date::parse(&e.GetNamedString(windows::core::h!("date"))?.to_string_lossy()).is_none(){return Err(invalid("Invalid event date"));}
        }
    }
    let mut missing=vec![];
    for p in table.get("app_icons").and_then(Value::as_table).into_iter().flat_map(|t|t.values()).filter_map(Value::as_str).chain(table.get("menu_logo_path").and_then(Value::as_str)){
        if !p.is_empty()&&!Path::new(p).is_file(){missing.push(p);}
    }
    let old=cfg.table();
let changes=table.iter().filter(|(k,v)|old.get(*k)!=Some(*v)).count()+old.keys().filter(|k|!table.contains_key(*k)).count();
    let mut summary=format!("Replace the current configuration? {changes} changed, removed or added entries, {} pins, {} stacks.\nCalendar: {}.\nA config.toml.bak copy will be saved. Only import trusted settings: launch arguments and executable paths will be applied.",config.pins.len(),config.folders().len(),if events.is_some(){"replace with imported events"}else{"keep existing events"});
    summary+=&format!("\nTaskbar mode: {}. Windows key override: {}.",config.value("taskbar_mode","none"),config.win_tap);
if !missing.is_empty(){summary+=&format!("\n{} external icons missing; standard icons will be used.\n{}",missing.len(),missing.into_iter().take(3).collect::<Vec<_>>().join("\n"));}
    Ok(Setup{config,events:events.map(String::from),summary})
}
pub fn snapshot(path:&Path)->Result<()>{
    let tmp=path.with_extension(format!("{}.bak.tmp",std::process::id()));
    fs::copy(path,&tmp).and_then(|_|fs::rename(tmp,path.with_extension("toml.bak"))).map_err(invalid)
}
pub fn install(setup:&Setup)->Result<()>{
    let cfg=&setup.config;
    snapshot(&cfg.file())?;
    let path=cfg.directory().join("events.json");
    let tmp=path.with_extension("json.import");
    if let Some(events)=&setup.events{
        if path.exists(){fs::copy(&path,path.with_extension("json.bak")).map_err(invalid)?;}
        fs::write(&tmp,events).map_err(invalid)?;
    }
    cfg.store().map_err(invalid)?;
    if setup.events.is_some() && let Err(e)=fs::rename(tmp,path){
        let restore=cfg.file().with_extension("rollback.tmp");
fs::copy(cfg.file().with_extension("toml.bak"),&restore).and_then(|_|fs::rename(restore,cfg.file())).map_err(invalid)?;
        return Err(invalid(e));
    }
    Ok(())
}
