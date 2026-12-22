use crate::disk;
use std::{fs, io::{self,Write}, os::unix::fs::{MetadataExt,OpenOptionsExt}, path::{Path,PathBuf}};

fn file() -> Option<PathBuf> {
    let dir = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))?;
    dir.is_absolute().then(|| dir.join("hfget/last-destination.json"))
}

// Match the filesystem UUID when possible. Otherwise require the same live mount.
fn identity(dir: &Path) -> Option<serde_json::Value> {
    let path = dir.canonicalize().ok()?;
    let meta = path.metadata().ok()?;
    if !meta.is_dir() || path.to_str()?.chars().any(char::is_control) { return None; }
    let mount = disk::inspect(dir).ok()?.mount;
    let uuid = fs::read_dir("/dev/disk/by-uuid").ok().into_iter().flatten().flatten()
        .find(|e| fs::metadata(e.path()).is_ok_and(|m| m.rdev() == meta.dev()))
        .map(|e| e.file_name().to_string_lossy().into_owned());
    let id = if let Some(uuid) = uuid {
        format!("uuid:{uuid}")
    } else {
        let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
        let info = fs::read_to_string("/proc/self/mountinfo").ok()?;
        let row = info.lines().rev().find(|line| line.split_whitespace().nth(4)
            .is_some_and(|s| Path::new(&disk::unescape(s)) == mount))?;
        format!("{}:{}:{}:{}",boot.trim(),row.split_whitespace().next()?,meta.dev(),meta.ino())
    };
    Some(serde_json::json!({"path":path,"mount":mount,"identity":id}))
}

pub fn remember(dir: &Path) -> io::Result<()> {
    let Some(value) = identity(dir) else {return Err(io::Error::other("cannot identify drive"))};
    let p = file().ok_or_else(||io::Error::other("missing state directory"))?;
    fs::create_dir_all(p.parent().unwrap())?;
    let temp = p.with_extension(format!("tmp-{}",std::process::id()));
    let mut f = fs::OpenOptions::new().create_new(true).write(true).mode(0o600).open(&temp)?;
    let result = writeln!(f,"{value}").and_then(|_|fs::rename(&temp,&p));
    if result.is_err(){let _ = fs::remove_file(temp);}
    result
}
pub fn last() -> Option<String> {
    let v:serde_json::Value = serde_json::from_slice(&fs::read(file()?).ok()?).ok()?;
    let path = v["path"].as_str()?;
    (identity(Path::new(path))? == v).then(||path.to_owned())
}
pub fn default_dir() -> String {
    std::env::var("HFGET_DIR").ok().or_else(last).unwrap_or_else(||crate::settings::get().dir)
}
pub fn clear() -> io::Result<()> {
    if let Some(p) = file() {
        match fs::remove_file(p) {
            Err(e) if e.kind()!=io::ErrorKind::NotFound => return Err(e),
            _=>()
        }
    }
    Ok(())
}
#[test]
fn missing_directory_is_never_restored(){
    assert!(identity(Path::new("/nonexistent-hfget-test/missing")).is_none());
}
