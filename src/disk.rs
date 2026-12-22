//! Tout ce qui concerne le disque de destination.
use std::path::{Path, PathBuf};

pub struct Info {
    pub mount: PathBuf,
    pub fs: String,
    pub free: u64,
}

pub fn expand(s: &str) -> Result<PathBuf, String> {
    let s = s.trim().trim_matches(['"', '\'']);
    let p = if s == "~" || s.starts_with("~/") {
        let home = std::env::var("HOME").map_err(|_| "HOME introuvable")?;
        PathBuf::from(home).join(s[1..].trim_start_matches('/'))
    } else {
        PathBuf::from(s)
    };
    if !p.is_absolute() {
        return Err("donne un chemin complet, par exemple /media/johlem/BACKUP/llm ou ~/models".into());
    }
    if p.components().any(|c| c == std::path::Component::ParentDir) {
        return Err("« .. » n'est pas accepté dans la destination".into());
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
fn unescape(s: &str) -> String {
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
        near = near.parent().ok_or("destination invalide")?;
    }
    if !near.is_dir() {
        return Err(format!("{} n'est pas un dossier", near.display()));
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
            "aucun disque monté sous {} : l'écriture irait sur le disque interne. Monte le disque (F2 liste les disques montés)",
            dest.display()
        ));
    }
    let st = rustix::fs::statvfs(&real).map_err(|e| e.to_string())?;
    Ok(Info { mount, fs, free: st.f_bavail * st.f_frsize })
}

pub fn check(info: &Info, needed: u64, biggest: u64) -> Result<(), String> {
    if ["vfat", "msdos"].contains(&info.fs.as_str()) && biggest >= 1 << 32 {
        return Err("disque en FAT32 : fichiers limités à 4 Go. Il faut de l'ext4 ou de l'exFAT".into());
    }
    if needed > info.free {
        return Err(format!("place insuffisante : il faut {}, il reste {}", human(needed), human(info.free)));
    }
    Ok(())
}

/// Unités décimales, comme sur Hugging Face.
pub fn human(b: u64) -> String {
    let b = b as f64;
    let (v, u) = match b {
        _ if b >= 1e12 => (b / 1e12, "To"),
        _ if b >= 1e9 => (b / 1e9, "Go"),
        _ if b >= 1e6 => (b / 1e6, "Mo"),
        _ if b >= 1e3 => (b / 1e3, "Ko"),
        _ => return format!("{b} o"),
    };
    format!("{v:.1} {u}").replace('.', ",")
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
        assert_eq!(human(52_200_000_000), "52,2 Go");
        assert_eq!(unescape("/media/j/MON\\040DISQUE"), "/media/j/MON DISQUE");
    }
}
