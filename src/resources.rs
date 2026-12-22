use std::{collections::HashSet, fs, path::{Path,PathBuf}};
use crate::{disk, gpu::Gpu};
pub const G: u64 = 1 << 30;
pub fn gib(n:u64)->String { format!("{:.1} GiB", n as f64/G as f64) }
pub fn read(p:impl AsRef<Path>)->String {
    fs::read_to_string(p).unwrap_or_default().trim().chars().filter(|c| !c.is_control()).collect()
}
fn field<'a>(s:&'a str,key:&str)->Option<&'a str>{
    s.lines().find_map(|l| l.split_once(':').filter(|(k,_)| *k==key).map(|(_,v)|v.trim()))
}
fn bytes(s:&str)->Option<u64>{
    let mut it=s.split_whitespace();
    let v=it.next()?.parse::<u64>().ok()?;
    v.checked_mul(match it.next().unwrap_or("B") {
        "KiB"|"kB"=>1024,"MiB"=>1<<20,"GiB"=>G,"B"=>1,_=>return None
    })
}
pub fn memory(key:&str)->Option<u64>{
    bytes(field(&fs::read_to_string("/proc/meminfo").ok()?,key)?)
}
fn dirs(p:impl AsRef<Path>)->impl Iterator<Item=PathBuf>{
    fs::read_dir(p).into_iter().flatten().flatten().map(|e|e.path())
}
fn client(s:&str,pci:&str)->Option<(u64,u64)>{
    if pci.is_empty() || field(s,"drm-pdev")?!=pci {return None}
    let id=field(s,"drm-client-id")?.parse().ok()?;
    let size=field(s,"drm-resident-vram").or_else(|| field(s,"drm-memory-vram"))?;
    Some((id,bytes(size)?))
}
fn processes(pci:&str,used:u64)->Vec<String>{
    let mut rows=Vec::new();
    let mut seen=HashSet::new();
    let mut restricted=0;
    let mut sum=0u64;
    for p in dirs("/proc") {
        let Some(pid)=p.file_name().and_then(|n|n.to_str()).and_then(|s|s.parse::<u32>().ok()) else {continue};
        let name=read(p.join("comm"));
        let ai=["ollama","llama","vllm","kobold","lmstudio"].iter().any(|k|name.to_lowercase().contains(*k));
        let mut total:Option<u64>=None;
        match fs::read_dir(p.join("fdinfo")){
            Err(_)=>restricted+=1,
            Ok(entries)=>for fd in entries.flatten(){
                let Ok(s)=fs::read_to_string(fd.path()) else {continue};
                if let Some((id,n))=client(&s,pci){
                    if seen.insert(id){total=Some(total.unwrap_or(0u64).saturating_add(n));}
                }
            }
        }
        if total.is_some() || ai {
            sum=sum.saturating_add(total.unwrap_or(0));
            let amount=total.map(|n|format!("{} MiB",n>>20)).unwrap_or_else(||"unknown".into());
            rows.push((total,format!("{pid:>7}  {amount:>12}   {name}{}",if ai {"  [AI]"} else {""})));
        }
    }
    rows.sort_by_key(|r|std::cmp::Reverse(r.0));
    let mut out=vec![format!("Visible GPU clients: {}   Inaccessible PID directories: {restricted}",gib(sum))];
    if used.saturating_sub(sum)>G {
        out.push(format!("! {} unattributed VRAM. Check background services and other sessions.",gib(used-sum)));
    }
    out.push("Shared buffers and permissions can skew totals. [AI] is a name match.".into());
    out.push("    PID          VRAM   PROCESS".into());
    if rows.is_empty(){out.push("No readable matching clients.".into());}
    out.extend(rows.into_iter().map(|(_,s)|s));
    out
}
fn metric(dir:&Path,key:&str,scale:f64,unit:&str)->String{
    read(dir.join(key)).parse::<f64>().map(|n|format!("{:.0} {unit}",n/scale)).unwrap_or_else(|_|"n/a".into())
}
pub fn report(page:u8,dest:&str)->Vec<String>{
    let g=Gpu::physical();
    let used=g.total.saturating_sub(g.free);
    let dev=PathBuf::from("/sys/class/drm").join(g.name.trim_start_matches("AMD ")).join("device");
    let pci=dev.canonicalize().ok().and_then(|p|p.file_name().map(|s|s.to_string_lossy().into_owned())).unwrap_or_default();
    if page==6 {return processes(&pci,used)}
    let mut out=vec![];
    if g.total==0 {out.push("! AMD VRAM unavailable. Check amdgpu and /sys/class/drm.".into());}
    else {
        let hw=dirs(dev.join("hwmon")).find(|p|read(p.join("name"))=="amdgpu").unwrap_or_else(||dev.join("hwmon"));
        let id=read(dev.join("device"));
        let model=match id.as_str(){"0x7550"=>"Radeon RX 9070 series · RDNA 4",_=>"AMD GPU"};
        out.push(format!("{model}  {}  {pci}  {id}",g.name));
        out.push(format!("VRAM   {} used / {} total   {} free",gib(used),gib(g.total),gib(g.free)));
        out.push(format!("GPU    {} busy   Memory controller {}",metric(&dev,"gpu_busy_percent",1.0,"%"),metric(&dev,"mem_busy_percent",1.0,"%")));
        out.push(format!("Edge   {}   Hotspot {}   Memory {}",metric(&hw,"temp1_input",1000.,"°C"),metric(&hw,"temp2_input",1000.,"°C"),metric(&hw,"temp3_input",1000.,"°C")));
        out.push(format!("Power  {}   Fan {}",metric(&hw,"power1_average",1e6,"W"),metric(&hw,"fan1_input",1.,"RPM")));
        out.push(format!("Core   {}   VRAM clock {}",metric(&hw,"freq1_input",1e6,"MHz"),metric(&hw,"freq2_input",1e6,"MHz")));
        if g.free<=g.reserve {out.push("! Free VRAM is at or below reserve. Check F6 before loading a model.".into());}
    }
    out.push(Gpu::detect().summary());
    if let (Some(a),Some(t))=(memory("MemAvailable"),memory("MemTotal")){
        out.push(format!("RAM    {} available / {}",gib(a),gib(t)));
        if a<t/10 {out.push("! Low available RAM. Reduce context or close unused applications.".into());}
    } else {out.push("RAM    n/a".into());}
    if let (Some(a),Some(t))=(memory("SwapFree"),memory("SwapTotal")){
        out.push(format!("Swap   {} used / {}",gib(t.saturating_sub(a)),gib(t)));
    }
    if page==8 {
        let d=if dest.is_empty(){"~/models"}else{dest};
        match disk::expand(d).and_then(|p|disk::inspect(&p)){
            Ok(i)=>{
                out.push(format!("Disk   {d}   {} free ({})",gib(i.free),i.fs));
                if i.free<5*G {out.push("! Less than 5 GiB free. Choose another drive with F2.".into());}
                if matches!(i.fs.as_str(),"vfat"|"msdos"){out.push("! FAT32 limits individual files to less than 4 GiB.".into());}
            }
            Err(e)=>out.push(format!("! Destination: {e}"))
        }
        if let Ok(s)=fs::read_to_string("/proc/loadavg"){out.push(format!("CPU load averages (1/5/15 min)   {}",s.split_whitespace().take(3).collect::<Vec<_>>().join("  ")));}
        let mut resident:Vec<_>=dirs("/proc").filter_map(|dir|{
            let pid=dir.file_name()?.to_str()?.parse::<u32>().ok()?;
            let status=fs::read_to_string(dir.join("status")).ok()?;
            let rss=bytes(field(&status,"VmRSS")?)?;
            Some((rss,pid,read(dir.join("comm"))))
        }).collect();
        resident.sort_by_key(|r|std::cmp::Reverse(r.0));
        let gpu_rows=processes(&pci,used);
        out.extend(gpu_rows.iter().take_while(|r|!r.contains("PROCESS")).cloned());
        out.push("Top RAM users by resident size (shared pages may overlap)".into());
        for (rss,pid,name) in resident.into_iter().take(5){
            out.push(format!("{pid:>7}  {:>8} MiB   {name}",rss>>20));
        }
        out.push("GPU clients and possible AI services".into());
        out.extend(gpu_rows.into_iter().skip_while(|r|!r.contains("PROCESS")));
    }
    out
}
#[test]
fn gpu_client(){
    let s="drm-pdev: 0000:03:00.0\ndrm-client-id: 7\ndrm-memory-vram: 1024 KiB\n";
    assert_eq!(client(s,"0000:03:00.0"),Some((7,1048576)));
    assert_eq!(client(s,"0000:04:00.0"),None);
    assert_eq!(bytes("4 unknown"),None);
}
