//! Tout ce qui concerne le disque de destination.
use std::path::{Path, PathBuf};

pub struct Info {
    pub mount: PathBuf,
    pub fs: String,
    pub free: u64,
}

pub fn expand(s: &str) -> Result<PathBuf, String> {
    let s = s.trim().trim_matches(['"', '\'']);
    let expanded;
    let s = if s.split('/').any(|v| matches!(v, "$USER" | "${USER}")) {
        let name = username().ok_or("USER and LOGNAME are unavailable")?;
        expanded = s.split('/').map(|v| match v {
            "$USER" | "${USER}" => name.as_str(),
            _ => v,
        }).collect::<Vec<_>>().join("/");
        expanded.as_str()
    } else { s };
    let p = if s == "~" || s.starts_with("~/") {
        let home = std::env::var("HOME").map_err(|_| "HOME is not set")?;
        PathBuf::from(home).join(s[1..].trim_start_matches('/'))
    } else {
        PathBuf::from(s)
    };
    if !p.is_absolute() {
        return Err("Enter an absolute path, e.g. /mnt/backup/llm or ~/models".into());
    }
    if p.components().any(|c| c == std::path::Component::ParentDir) {
        return Err("Destination cannot contain '..'".into());
    }
    Ok(p)
}

fn mounts() -> Vec<(PathBuf, String)> {
    let text = std::fs::read_to_string("/proc/self/mounts").unwrap_or_default();
    text.lines()
        .filter_map(|l| {
            let mut c = l.split(' ');
            let mount = c.nth(1)?;
            Some((PathBuf::from(unescape(mount)), c.next()?.to_string()))
        })
        .collect()
}

/// /proc/mounts écrit les espaces sous la forme \040.
pub(crate) fn unescape(s: &str) -> String {
    s.replace("\\040", " ").replace("\\011", "\t").replace("\\134", "\\")
}

fn external(p: &Path) -> bool {
    ["/media", "/run/media", "/mnt"].iter().any(|r| p.starts_with(r))
}

/// Disques externes montés, proposés par la touche F2.
pub fn external_disks() -> Vec<PathBuf> {
    let mut v: Vec<_> = mounts().into_iter().map(|m| m.0).filter(|p| external(p)).collect();
    v.dedup();
    v
}

pub fn inspect(dest: &Path) -> Result<Info, String> {
    let mut near = dest;
    while !near.exists() {
        near = near.parent().ok_or("invalid destination")?;
    }
    if !near.is_dir() {
        return Err(format!("{} is not a directory", near.display()));
    }
    let real = near.canonicalize().map_err(|e| e.to_string())?;
    let (mount, fs) = mounts()
        .into_iter()
        .filter(|(m, _)| real.starts_with(m))
        // À longueur égale, le dernier montage recouvre les précédents.
        .max_by_key(|(m, _)| m.as_os_str().len())
        .unwrap_or((PathBuf::from("/"), "?".into()));
    if external(dest) && !external(&mount) {
        return Err(format!(
            "No drive mounted under {}. Mount it first to avoid writing to internal storage. Press F2 to list drives.",
            dest.display()
        ));
    }
    let st = rustix::fs::statvfs(&real).map_err(|e| e.to_string())?;
    Ok(Info { mount, fs, free: st.f_bavail * st.f_frsize })
}

pub fn check(info: &Info, needed: u64, biggest: u64) -> Result<(), String> {
    if ["vfat", "msdos"].contains(&info.fs.as_str()) && biggest >= 1 << 32 {
        return Err("FAT32 cannot store files of 4 GiB or larger. Use ext4 or exFAT.".into());
    }
    if needed > info.free {
        return Err(format!("Not enough space: {} required, {} free", human(needed), human(info.free)));
    }
    Ok(())
}

/// Unités décimales, comme sur Hugging Face.
pub fn human(b: u64) -> String {
    let b = b as f64;
    let (v, u) = match b {
        _ if b >= 1e12 => (b / 1e12, "TB"),
        _ if b >= 1e9 => (b / 1e9, "GB"),
        _ if b >= 1e6 => (b / 1e6, "MB"),
        _ if b >= 1e3 => (b / 1e3, "kB"),
        _ => return format!("{b} B"),
    };
    format!("{v:.1} {u}")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn guards() {
        assert!(expand("models").is_err());
        assert!(expand("/a/../b").is_err());
        assert!(inspect(Path::new("/media/personne/ABSENT/llm")).is_err());
        assert!(inspect(Path::new("/tmp/nouveau/dossier")).is_ok());
        let fat = Info { mount: "/x".into(), fs: "vfat".into(), free: 1 << 40 };
        assert!(check(&fat, 1, 5_000_000_000).is_err());
        assert!(check(&fat, 1, 1_000).is_ok());
        assert_eq!(human(52_200_000_000), "52.2 GB");
        assert_eq!(unescape("/media/j/MON\\040DISQUE"), "/media/j/MON DISQUE");
    }
}

fn username() -> Option<String> {
    ["USER", "LOGNAME"].into_iter().filter_map(|k| std::env::var(k).ok())
        .find(|s| !s.is_empty() && s != "." && s != ".." &&
              !s.contains('/') && !s.chars().any(char::is_control))
}

fn example(user: Option<&str>, mounts: &[PathBuf], nixos: bool) -> PathBuf {
    let Some(user) = user else { return "~/models".into() };
    let roots = if nixos { ["/run/media", "/media"] } else { ["/media", "/run/media"] };
    for root in roots {
        let base = Path::new(root).join(user);
        if let Some(drive) = mounts.iter().find(|p| p.parent() == Some(base.as_path())
            && !p.to_string_lossy().chars().any(char::is_control)) {
            return drive.join("llm");
        }
    }
    Path::new(roots[0]).join(user).join("BACKUP/llm")
}

pub fn example_destination() -> String {
    example(username().as_deref(), &external_disks(), Path::new("/etc/NIXOS").exists()
        || Path::new("/run/current-system/nixos-version").exists()
        || Path::new("/run/media").is_dir()).display().to_string()
}

#[test]
fn destination_examples() {
    let disks = [PathBuf::from("/run/media/alex/Shared"), PathBuf::from("/media/sam/My Disk")];
    assert_eq!(example(Some("sam"), &disks, true), PathBuf::from("/media/sam/My Disk/llm"));
    assert_eq!(example(Some("alex"), &[], true), PathBuf::from("/run/media/alex/BACKUP/llm"));
    assert_eq!(example(Some("sam"), &[], false), PathBuf::from("/media/sam/BACKUP/llm"));
    assert_eq!(example(None, &disks, true), PathBuf::from("~/models"));
}
