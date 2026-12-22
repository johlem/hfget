use crate::{disk, hf};
use sha2::{Digest, Sha256};
use std::{fs, io::Read, path::Path};

pub fn run(args: &[String]) -> Result<(), String> {
    match args[0].as_str() {
        "--services" | "--loaded" | "--diagnose-vram" if args.len()==1 => {
            if args[0]=="--diagnose-vram" {
                for line in crate::resources::report(8,&crate::history::default_dir()){println!("{line}");}
            }
            for line in crate::services::report(args[0]=="--loaded"){println!("{line}");}
        }
        "--capacity" if args.len()==1 => println!("{}",crate::services::capacity()),
        "--unload" | "--reload" if args.len()==2 => crate::services::cli(args)?,
        "--clear-history" if args.len()==1 => {
            crate::history::clear().map_err(|e|e.to_string())?;
            println!("Destination history cleared. Models and settings are unchanged.");
        }
        "--check-update" if args.len()==1 => match crate::standalone::check()? {
            Some(v)=>println!("hfget {v} available. Run hfget --update to install."),
            None=>println!("hfget {} is up to date.",env!("CARGO_PKG_VERSION")),
        },
        "--update" if args.len() <= 2 => return install(args.get(1).map(String::as_str),None),
        "--gpu" | "--gpu-processes" | "--doctor" if args.len()==1 => {
            let page=match args[0].as_str(){"--gpu"=>5,"--gpu-processes"=>6,_=>8};
            let dir=crate::history::default_dir();
            for row in crate::resources::report(page,&dir){println!("{row}");}
        }
        "--version" if args.len() == 1 => println!("hfget {}", env!("CARGO_PKG_VERSION")),
        "--disks" if args.len() == 1 => {
            let disks = disk::external_disks();
            if disks.is_empty() { println!("No external drives mounted."); }
            for p in disks {
                let info = disk::inspect(&p)?;
                println!("{}  {}  {} free", p.display(), info.fs, disk::human(info.free));
            }
        }
        "--list" if (2..=3).contains(&args.len()) => {
            let limit = args.get(2).map(|s| s.parse::<u64>()).transpose()
                .map_err(|_| "Enter a whole number of GB.")?
                .unwrap_or(u64::MAX).saturating_mul(1_000_000_000);
            let repo = hf::Client::from_env().list(hf::parse_url(&args[1])?)?;
            let mut rows = hf::group(&repo);
            rows.retain(|i| i.size <= limit);
            rows.sort_by_key(|i| i.size);
            if rows.is_empty() { return Err("No groups within this limit.".into()); }
            for row in rows {
                println!("{:>10}  {:>3} file(s)  {}", disk::human(row.size), row.files.len(), row.label);
            }
        }
        "--verify" if args.len() == 2 => verify(Path::new(&args[1]))?,
        _ => return Err(crate::help()),
    }
    Ok(())
}

fn check(root: &Path, name: &str, meta: &serde_json::Value) -> Result<(), String> {
    if !hf::safe_path(name) { return Err("invalid path".into()); }
    let path = root.join(name).canonicalize().map_err(|e| e.to_string())?;
    if !path.starts_with(root) || !path.is_file() { return Err("invalid file".into()); }
    let mut f = fs::File::open(path).map_err(|e| e.to_string())?;
    if Some(f.metadata().map_err(|e| e.to_string())?.len()) != meta["size"].as_u64() {
        return Err("size mismatch".into());
    }
    let mut hash = Sha256::new();
    let mut buf = vec![0; 1024 * 1024];
    loop {
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 { break; }
        hash.update(&buf[..n]);
    }
    let actual = format!("{:x}", hash.finalize());
    if Some(actual.as_str()) != meta["sha256"].as_str() { return Err("SHA-256 mismatch".into()); }
    Ok(())
}

fn verify(dir: &Path) -> Result<(), String> {
    let root = dir.canonicalize().map_err(|e| e.to_string())?;
    let data = fs::read(root.join("manifest.json")).map_err(|e| format!("manifest.json : {e}"))?;
    let manifest: serde_json::Value = serde_json::from_slice(&data).map_err(|e| e.to_string())?;
    let files = manifest["files"].as_object().filter(|m| !m.is_empty()).ok_or("Empty or invalid manifest")?;
    let mut bad = 0;
    for (name, meta) in files {
        match check(&root, name, meta) {
            Ok(()) => println!("OK  {name:?}"),
            Err(e) => { bad += 1; eprintln!("ERROR  {name:?}  {e}"); }
        }
    }
    if bad > 0 { return Err(format!("{bad} error(s) across {} file(s)", files.len())); }
    println!("{} file(s) match the local manifest.", files.len());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn offline() {
        let p = std::env::temp_dir().join(format!("hfget-check-{}", std::process::id()));
        fs::create_dir(&p).unwrap();
        fs::write(p.join("manifest.json"), r#"{"files":{"x":{"size":3,"sha256":"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"}}}"#).unwrap();
        fs::write(p.join("x"), b"abc").unwrap();
        assert!(verify(&p).is_ok());
        fs::write(p.join("x"), b"abd").unwrap();
        assert!(verify(&p).is_err());
        fs::remove_file(p.join("x")).unwrap();
        assert!(verify(&p).is_err());
        fs::remove_dir_all(p).unwrap();
    }
}

pub fn install(source:Option<&str>,reviewed:Option<&str>)->Result<(),String>{
    if crate::standalone::is_static(){
        if source.is_some(){return Err("Standalone updates only use official GitHub Releases. Run hfget --update.".into())}
        return crate::standalone::update(reviewed);
    }
    let mut cmd=std::process::Command::new("bash");
    cmd.args(["-c",include_str!("../update.sh"),"hfget-update",env!("CARGO_PKG_VERSION")]);
    if let Some(s)=source {cmd.arg(s);}
    if let Some(v)=reviewed {
        cmd.env("HFGET_UPDATE_SOURCE",format!("github:johlem/hfget/v{v}"));
    }
    let status=cmd.status().map_err(|e|e.to_string())?;
    if !status.success(){return Err("Update interrupted.".into());}
    Ok(())
}
