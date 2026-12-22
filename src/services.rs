//! Local system services only. Never interpret a process command line as a shell command.
use crate::{gpu::Gpu, resources::gib};
use std::{fs, io::{self, IsTerminal}, process::Command};

pub const UNITS: [&str; 3] = ["llama-server.service", "ollama.service", "vllm.service"];

pub fn capacity() -> String {
    let g = Gpu::detect();
    if g.total == 0 { return "GPU capacity unavailable".into(); }
    format!("Capacity {}   ·   available budget {}   ·   reserve {}",
        gib(g.total.saturating_sub(g.reserve)), gib(g.free.saturating_sub(g.reserve)), gib(g.reserve))
}

fn clean(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(180).collect()
}

fn model(args: &str) -> Option<String> {
    let parts: Vec<_> = args.split('\0').collect();
    let value = |keys: &[&str]| {
        parts.iter().enumerate().find_map(|(i, a)| {
            if keys.contains(a) { return parts.get(i+1).copied(); }
            a.split_once('=').filter(|(k,_)| keys.contains(k)).map(|(_,v)|v)
        }).filter(|v| !v.is_empty() && !v.starts_with('-'))
    };
    let path = value(&["--model","-m","--model-id"])?;
    let name = path.rsplit('/').next()?;
    let name = name.split_once('-').filter(|(h,_)| path.starts_with("/nix/store/") && h.len()==32)
        .map_or(name, |(_,n)| n);
    let ctx = value(&["--ctx-size","-c","--max-model-len"]).unwrap_or("?");
    let device = value(&["--device","-dev"]).unwrap_or("auto");
    Some(format!("{}   ·   context {}   ·   device {}",clean(name),clean(ctx),clean(device)))
}

fn detail(unit:&str, pid:u32, group:&str) -> Vec<String> {
    let mut ids=vec![pid];
    if group.starts_with('/') && !group.contains("..") && group.len()>1 {
        if let Ok(procs)=fs::read_to_string(format!("/sys/fs/cgroup{group}/cgroup.procs")) {
            ids.extend(procs.lines().filter_map(|s|s.parse::<u32>().ok()));
        }
    }
    ids.sort_unstable();
    ids.dedup();
    let mut rows=Vec::new();
    for id in ids {
        if let Ok(args)=fs::read_to_string(format!("/proc/{id}/cmdline")) {
            if let Some(label)=model(&args) { rows.push(format!("    PID {id}   {label}")); }
        }
    }
    if unit=="ollama.service" {
        if let Ok(r)=Command::new("ollama").env("OLLAMA_HOST","127.0.0.1:11434").arg("ps").output() {
            if r.status.success() {
                rows.extend(String::from_utf8_lossy(&r.stdout).lines().skip(1)
                    .map(|s|format!("    Ollama   {}",clean(s))));
            }
        }
    }
    if rows.is_empty(){rows.push("    No model details visible. Check service permissions or runtime.".into());}
    rows
}

fn status(unit:&str) -> Result<(String,u32,String),String> {
    let result=Command::new("systemctl").args(["--system","--no-pager","--no-ask-password",
        "show","--property=LoadState,ActiveState,MainPID,ControlGroup",unit]).output()
        .map_err(|e|format!("systemctl unavailable: {e}"))?;
    let text=String::from_utf8_lossy(&result.stdout);
    let property=|name:&str| text.lines().find_map(|s|s.split_once('=').filter(|(k,_)|*k==name).map(|(_,v)|v)).unwrap_or("");
    if property("LoadState")=="not-found" {return Ok(("not installed".into(),0,String::new()));}
    if !result.status.success() || property("ActiveState").is_empty(){
        return Err("Cannot query systemd on this host".into());
    }
    Ok((property("ActiveState").into(),property("MainPID").parse().unwrap_or(0),property("ControlGroup").into()))
}

pub fn report(loaded_only:bool)->Vec<String>{
    let mut rows=Vec::new();
    for unit in UNITS {
        match status(unit){
            Ok((state,pid,group))=>{
                if loaded_only && pid==0 {continue}
                rows.push(format!("{unit:<24} {state:<15} {}",if pid>0{format!("PID {pid}")}else{String::new()}));
                if pid>0 {rows.extend(detail(unit,pid,&group));}
            }
            Err(e)=>{rows.push(format!("! {e}"));break}
        }
    }
    if rows.is_empty(){rows.push("No running supported system service found.".into());}
    rows
}

#[derive(Clone,Copy)]
pub struct Action { index:usize, verb:&'static str }
impl Action {
    pub fn new(index:usize,key:char)->Option<Self>{
        UNITS.get(index)?;
        let verb=match key{'u'=>"stop",'a'=>"start",'r'=>"restart",_=>return None};
        Some(Self{index,verb})
    }
    pub fn label(self)->String {format!("{} {}",self.verb,UNITS[self.index])}
    pub fn run(self)->Result<String,String>{
        let unit=UNITS[self.index];
        let (state,_,_)=status(unit)?;
        if state=="not installed"{return Err(format!("{unit} is not installed"))}
        let before=Gpu::physical();
        let ok=Command::new("systemctl").args(["--system","--no-pager",self.verb,unit])
            .status().map_err(|e|e.to_string())?;
        if !ok.success(){return Err(format!("{} failed. Check systemd permissions.",self.label()))}
        let after=Gpu::physical();
        let (state,_,_)=status(unit)?;
        Ok(if before.total>0 && before.name==after.name {
            format!("{unit} {state} · free VRAM {} → {}",gib(before.free),gib(after.free))
        }else{format!("{unit} {state} · VRAM unavailable")})
    }
}

pub fn cli(args:&[String])->Result<(),String>{
    let name=args.get(1).map(|s|s.as_str()).ok_or("Specify llama-server, ollama or vllm")?;
    let index=UNITS.iter().position(|u|*u==name || u.trim_end_matches(".service")==name)
        .ok_or("Unsupported service")?;
    let action=Action::new(index,if args[0]=="--unload"{'u'}else{'r'}).unwrap();
    if !io::stdin().is_terminal() {return Err("Interactive confirmation required".into())}
    println!("This interrupts active requests. Type '{}' to confirm:",action.label());
    let mut line=String::new();
    io::stdin().read_line(&mut line).map_err(|e|e.to_string())?;
    if line.trim()!=action.label(){return Err("Cancelled".into())}
    println!("{}",action.run()?);
    Ok(())
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn only_known_actions(){
        assert!(Action::new(UNITS.len(),'u').is_none());
        assert!(Action::new(0,'x').is_none());
        assert_eq!(Action::new(0,'u').unwrap().label(),"stop llama-server.service");
    }
    #[test]
    fn model_info_does_not_dump_other_arguments(){
        let args="llama-server\0--ctx-size\x0065536\0--model\0/nix/store/01234567890123456789012345678901-demo.gguf\0--device=Vulkan0\0--api-key\0secret";
        assert_eq!(model(args).unwrap(),"demo.gguf   ·   context 65536   ·   device Vulkan0");
        assert!(model("server\0--models-preset\0preset.ini").is_none());
    }
}
