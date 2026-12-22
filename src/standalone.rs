//! Updater for official static x86_64 Linux releases. No external commands or tokens.
use rustix::fs::{renameat_with, RenameFlags, CWD};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::Path,
    process::Command,
    time::Duration,
};

const ASSET: &str = "hfget-linux-x86_64";
const API: &str = "https://api.github.com/repos/johlem/hfget/releases/latest";
const MAX_SIZE: u64 = 128 * 1024 * 1024;
type Result<T> = std::result::Result<T, String>;

fn version(s: &str) -> Result<[u64; 3]> {
    let bad = "Invalid stable release version";
    let mut parts = s.split('.');
    let mut nums = [0; 3];
    for n in &mut nums {
        let p = parts.next().ok_or(bad)?;
        if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) || (p.len()>1 && p.starts_with('0')) {
            return Err(bad.into());
        }
        *n = p.parse().map_err(|_| bad)?;
    }
    if parts.next().is_some() { return Err(bad.into()); }
    Ok(nums)
}

fn checksum(text: &str) -> Result<String> {
    let (digest, name) = text.trim_end().split_once("  ").ok_or("Malformed checksum")?;
    if name != ASSET || digest.len()!=64 || !digest.bytes().all(|b|b.is_ascii_hexdigit()) {
        return Err("Invalid release checksum or asset name".into());
    }
    Ok(digest.to_ascii_lowercase())
}

fn verify(path: &Path, expected: &str, release: &str) -> Result<()> {
    let mut f = File::open(path).map_err(|e|e.to_string())?;
    let mut hash = Sha256::new();
    let mut buf = vec![0; 65536];
    loop {
        let n = f.read(&mut buf).map_err(|e|e.to_string())?;
        if n==0 { break; }
        hash.update(&buf[..n]);
    }
    if format!("{:x}",hash.finalize())!=expected {return Err("SHA-256 mismatch".into())}
    for arg in ["--version","--help"] {
        let out=Command::new(path).arg(arg).output().map_err(|e|format!("Cannot run {arg}: {e}"))?;
        if !out.status.success() || (arg=="--version" &&
            String::from_utf8_lossy(&out.stdout).trim()!=format!("hfget {release}")) {
            return Err(format!("New binary failed {arg} validation"));
        }
    }
    Ok(())
}

fn install(target:&Path, mut data:impl Read, expected:&str, release:&str) -> Result<()> {
    let parent=target.parent().ok_or("Missing installation directory")?;
    let meta=target.symlink_metadata().map_err(|e|e.to_string())?;
    if !meta.is_file() || meta.mode() & 0o6022 != 0 {
        return Err("Use a regular, non-privileged executable without group/world write access".into());
    }
    let stage=parent.join(format!(".hfget-update-{}",std::process::id()));
    let mut f=OpenOptions::new().write(true).create_new(true).mode(0o600)
        .open(&stage).map_err(|e|format!("Cannot stage update in {}: {e}",parent.display()))?;
    let mut keep_backup=false;
    let exchange=|| renameat_with(CWD,target,CWD,&stage,RenameFlags::EXCHANGE);
    let result=(|| -> Result<()> {
        let count=std::io::copy(&mut data.by_ref().take(MAX_SIZE+1),&mut f).map_err(|e|e.to_string())?;
        if count==0 || count>MAX_SIZE {return Err("Invalid download size".into())}
        f.set_permissions(fs::Permissions::from_mode(meta.mode() & 0o755)).map_err(|e|e.to_string())?;
        f.sync_all().map_err(|e|e.to_string())?;
        drop(f);
        verify(&stage,expected,release)?;
        let current=target.symlink_metadata().map_err(|e|e.to_string())?;
        if (current.dev(),current.ino())!=(meta.dev(),meta.ino()) {
            return Err("Executable changed during update".into());
        }
        exchange().map_err(|e|format!("Atomic exchange failed, original unchanged: {e}"))?;
        // The previous executable now occupies stage. Only remove it after the live check.
        if let Err(failure)=verify(target,expected,release) {
            if let Err(e)=exchange(){
                keep_backup=true;
                return Err(format!("{failure}. Rollback failed: {e}. Original saved at {}",stage.display()));
            }
            return Err(format!("{failure}. Previous version restored."));
        }
        Ok(())
    })();
    if !keep_backup {
        if let Err(e)=fs::remove_file(&stage){eprintln!("Could not remove {}: {e}",stage.display());}
    }
    result
}

fn get(agent:&ureq::Agent, url:&str)->Result<ureq::http::Response<ureq::Body>>{
    let response=agent.get(url).call().map_err(|e|format!("GitHub download failed: {e}"))?;
    if response.status().as_u16()!=200 {return Err(format!("Unexpected HTTP status {}",response.status()))}
    Ok(response)
}

fn public_tag(location:&str)->Result<&str> {
    let path=location.strip_prefix("https://github.com").unwrap_or(location);
    let tag=path.strip_prefix("/johlem/hfget/releases/tag/v").ok_or("Unexpected release redirect")?;
    version(tag)?;
    Ok(tag)
}

fn latest(agent:&ureq::Agent)->Result<serde_json::Value>{
    let mut response=agent.get(API).call().map_err(|e|format!("Release lookup failed: {e}"))?;
    match response.status().as_u16(){
        200=>{
            let text=response.body_mut().with_config().limit(2<<20).read_to_string().map_err(|e|e.to_string())?;
            serde_json::from_str(&text).map_err(|e|e.to_string())
        }
        403|429=>{
            // A shared IP can exhaust the unauthenticated API quota. Read the
            // public redirect without following it or trusting arbitrary URLs.

            let public:ureq::Agent=ureq::Agent::config_builder()
                .https_only(true).max_redirects(0)
                .timeout_global(Some(Duration::from_secs(8)))
                .user_agent(concat!("hfget/",env!("CARGO_PKG_VERSION"))).build().into();
            let redirect=public.get("https://github.com/johlem/hfget/releases/latest").call()
                .map_err(|e|format!("Public release lookup failed: {e}"))?;
            if !redirect.status().is_redirection(){return Err("Expected a release redirect".into())}
            let location=redirect.headers().get("location").and_then(|v|v.to_str().ok()).ok_or("Missing release redirect")?;
            let release=public_tag(location)?;
            Ok(serde_json::json!({"tag_name":format!("v{release}"),"draft":false,"prerelease":false}))
        }
        code=>Err(format!("GitHub release lookup returned HTTP {code}"))
    }
}

pub fn is_static()->bool {
    cfg!(all(target_os="linux",target_arch="x86_64",target_env="musl")) &&
        !std::env::current_exe().is_ok_and(|p|p.starts_with("/nix/store"))
}

fn newer(meta:&serde_json::Value,current:&str)->Result<Option<String>> {
    if meta["draft"]!=false || meta["prerelease"]!=false {return Err("Expected a stable release".into())}
    let release=meta["tag_name"].as_str().and_then(|s|s.strip_prefix('v')).ok_or("Invalid release tag")?;
    Ok((version(release)?>version(current)?).then(||release.to_owned()))
}

pub fn check()->Result<Option<String>> {
    Ok(check_with_notes()?.map(|(version,_)|version))
}

pub fn check_with_notes()->Result<Option<(String,String)>> {
    let agent:ureq::Agent=ureq::Agent::config_builder()
        .https_only(true).http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(8)))
        .user_agent("hfget-release-check").build().into();
    let meta=latest(&agent)?;
    let Some(tag)=newer(&meta,env!("CARGO_PKG_VERSION"))? else {return Ok(None)};
    let mut notes=meta["body"].as_str().unwrap_or("").trim().to_owned();
    if notes.is_empty(){
        let url=format!("https://raw.githubusercontent.com/johlem/hfget/v{tag}/CHANGELOG.md");
        if let Ok(mut response)=get(&agent,&url){
            if let Ok(contents)=response.body_mut().with_config().limit(256*1024).read_to_string(){
                notes=crate::notice::section(&contents,&tag).to_owned();
            }
        }
    }
    Ok(Some((tag,notes)))
}

pub fn update(requested:Option<&str>)->Result<()> {
    let current=env!("CARGO_PKG_VERSION");
    let target=std::env::current_exe().map_err(|e|e.to_string())?;
    let original=File::open(&target).map_err(|e|e.to_string())?;
    original.try_lock().map_err(|e|format!("Cannot lock executable for update: {e}"))?;
    let disk=original.metadata().map_err(|e|e.to_string())?;
    let running=fs::metadata("/proc/self/exe").map_err(|e|e.to_string())?;
    if (disk.dev(),disk.ino())!=(running.dev(),running.ino()){return Err("Executable changed. Retry.".into())}
    let agent:ureq::Agent=ureq::Agent::config_builder()
        .https_only(true)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(180)))
        .user_agent(concat!("hfget/",env!("CARGO_PKG_VERSION")))
        .build().into();
    println!("Checking github.com/johlem/hfget for a stable release…");
    let meta=latest(&agent)?;
    let Some(release)=newer(&meta,current)? else {
        println!("hfget {current} is already up to date.");
        return Ok(());
    };
    if requested.is_some_and(|v|v!=release.as_str()){
        return Err("The latest release changed. Reopen hfget to review it.".into());
    }
    let url=format!("https://github.com/johlem/hfget/releases/download/v{release}/{ASSET}");
    let sum=get(&agent,&format!("{url}.sha256"))?.body_mut().with_config().limit(1024)
        .read_to_string().map_err(|e|e.to_string())?;
    let expected=checksum(&sum)?;
    if let Some(digest)=meta["assets"].as_array().and_then(|a|a.iter().find(|e|e["name"]==ASSET))
        .and_then(|a|a["digest"].as_str()){
        if digest!=format!("sha256:{expected}") {return Err("GitHub asset digest disagrees with checksum".into())}
    }
    println!("Downloading hfget {release} and checking SHA-256…");
    let response=get(&agent,&url)?;
    let reader=response.into_body().into_reader();
    install(&target,reader,&expected,&release)?;
    println!("hfget {release} installed and verified.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stable_update_selection(){
        let mut release=serde_json::json!({"tag_name":"v1.10.0","draft":false,"prerelease":false});
        assert_eq!(newer(&release,"1.9.9").unwrap().as_deref(),Some("1.10.0"));
        assert!(newer(&release,"1.10.0").unwrap().is_none());
        assert!(newer(&release,"2.0.0").unwrap().is_none());
        release["prerelease"]=true.into();
        assert!(newer(&release,"1.0.0").is_err());
    }
    #[test]
    fn validate_public_redirect(){
        assert_eq!(public_tag("https://github.com/johlem/hfget/releases/tag/v0.7.0").unwrap(),"0.7.0");
        assert!(public_tag("https://example.com/johlem/hfget/releases/tag/v1.0.0").is_err());
        assert!(public_tag("/johlem/hfget/releases/tag/v0.7.0/extra").is_err());
        assert!(public_tag("/other/hfget/releases/tag/v0.7.0").is_err());
    }
    #[test]
    fn stable_tags_and_checksums(){
        assert!(version("1.10.0").unwrap()>version("1.9.9").unwrap());
        for v in ["1.0","1.2.3-rc1","1.2.3/other","1.2.3.4","01.2.3"] {assert!(version(v).is_err());}
        let hash="a".repeat(64);
        assert_eq!(checksum(&format!("{hash}  {ASSET}\n")).unwrap(),hash);
        assert!(checksum(&format!("{hash}  other")).is_err());
        assert!(checksum("bad").is_err());
    }
    #[test]
    fn atomic_update_and_recovery(){
        let dir=std::env::temp_dir().join(format!("hfget-updater-test-{}",std::process::id()));
        fs::create_dir(&dir).unwrap();
        let target=dir.join("hfget");
        fs::write(&target,b"previous").unwrap();
        fs::set_permissions(&target,fs::Permissions::from_mode(0o755)).unwrap();
        let sample=b"#!/bin/sh\necho hfget 1.0.0\n";
        let hash=format!("{:x}",Sha256::digest(sample));
        assert!(install(&target,&b"corrupt"[..],&hash,"1.0.0").unwrap_err().contains("SHA-256"));
        assert!(install(&target,&sample[..],&hash,"2.0.0").is_err());
        assert_eq!(fs::read(&target).unwrap(),b"previous");
        let broken=b"#!/bin/sh\ncase \"$0\" in */hfget) exit 42;; esac\necho hfget 1.0.0\n";
        let err=install(&target,&broken[..],&format!("{:x}",Sha256::digest(broken)),"1.0.0").unwrap_err();
        assert!(err.contains("Previous version restored"),"{err}");
        assert_eq!(fs::read(&target).unwrap(),b"previous");
        install(&target,&sample[..],&hash,"1.0.0").unwrap();
        assert_eq!(fs::read(&target).unwrap(),sample);
        fs::remove_file(target).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
