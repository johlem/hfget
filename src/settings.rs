use std::{fs,path::PathBuf,sync::{OnceLock,Mutex}};
#[derive(Clone)]
pub struct Settings {
    pub updates:bool, pub mode:String, pub reserve:u64, pub interval:u64, pub dir:String, pub theme:String,
}
pub fn path()->PathBuf {
    std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from)
        .unwrap_or_else(||PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config"))
        .join("hfget/config.toml")
}
fn parse(s:&str)->Settings {
    let mut c=Settings{updates:true,mode:"available".into(),reserve:3,interval:1,dir:String::new(),theme:"dark".into()};
    let mut section="";
    for line in s.lines().map(str::trim) {
        if line.starts_with('['){section=line;continue}
        let Some((key,val))=line.split_once('=') else {continue};
        let v=val.trim().trim_matches('"');
        match (section,key.trim()) {
            ("[updates]","check_on_start")=>c.updates=v!="false",
            ("[gpu]","mode") if matches!(v,"capacity"|"available"|"hybrid")=>c.mode=v.into(),
            ("[gpu]","reserve_gib")=>c.reserve=v.parse::<u64>().unwrap_or(3).min(256),
            ("[gpu]","refresh_seconds")=>c.interval=v.parse::<u64>().unwrap_or(1).clamp(1,60),
            ("[downloads]","directory")=>c.dir=v.into(),
            ("[interface]","theme") if matches!(v,"dark"|"light")=>c.theme=v.into(),
            _=>()
        }
    }
    c
}
fn state()->&'static Mutex<Settings>{
    static STATE:OnceLock<Mutex<Settings>>=OnceLock::new();
    STATE.get_or_init(||Mutex::new(parse(&fs::read_to_string(path()).unwrap_or_default())))
}
pub fn get()->Settings {state().lock().unwrap().clone()}
pub fn change(key:char){
    let mut c=state().lock().unwrap();
    match key {
        'u'=>c.updates=!c.updates,
        'c'=>c.mode=if c.mode=="capacity" {"available"} else {"capacity"}.into(),
        'm'=>c.mode=match c.mode.as_str(){"available"=>"capacity","capacity"=>"hybrid",_=>"available"}.into(),
        '+'=>c.reserve=(c.reserve+1).min(256),
        '-'=>c.reserve=c.reserve.saturating_sub(1),
        't'=>c.theme=if c.theme=="light"{"dark"}else{"light"}.into(),
        'r'=>c.interval=match c.interval{1=>2,2=>5,_=>1},
        _=>()
    }
}
pub fn save()->std::io::Result<()> {
    let c=get();
    let p=path();
    fs::create_dir_all(p.parent().unwrap())?;
    let mut text=fs::read_to_string(&p).or_else(|e|if e.kind()==std::io::ErrorKind::NotFound {Ok(String::new())}else{Err(e)})?;
    for (section,key,value) in [("[updates]","check_on_start",c.updates.to_string()),("[gpu]","mode",format!("{:?}",c.mode)),("[gpu]","reserve_gib",c.reserve.to_string()),("[gpu]","refresh_seconds",c.interval.to_string()),("[interface]","theme",format!("{:?}",c.theme))] {
        let mut lines:Vec<String>=text.lines().map(String::from).collect();
        let start=lines.iter().position(|l|l.trim()==section).unwrap_or_else(||{lines.push(section.into());lines.len()-1})+1;
        let end=(start..lines.len()).find(|&i|lines[i].trim().starts_with('[')).unwrap_or(lines.len());
        let entry=format!("{key} = {value}");
        if let Some(i)=(start..end).find(|&i|lines[i].split_once('=').is_some_and(|(k,_)|k.trim()==key)){
            lines[i]=entry;
        }else{lines.insert(end,entry);}
        text=lines.join("\n")+"\n";
    }
    let tmp=p.with_extension(format!("tmp-{}",std::process::id()));
    {use std::io::Write; let mut f=fs::File::create_new(&tmp)?;f.write_all(text.as_bytes())?;}
    fs::rename(tmp,p)
}
#[test]
fn config(){
    assert!(parse("").updates);
    assert!(!parse("[updates]\ncheck_on_start = false").updates);
    let c=parse("[gpu]\nmode = \"capacity\"\nrefresh_seconds = 0\n[downloads]\ndirectory = \"~/models\"");
    assert_eq!(c.mode,"capacity");assert_eq!(c.interval,1);assert_eq!(c.dir,"~/models");
}
