use crate::hf::Item;
use std::{fs, path::Path};

const GIB: u64 = 1 << 30;
pub struct Gpu {
    name: String,
    total: u64,
    free: u64,
}

fn setting(key: &str) -> Option<u64> {
    let n: f64 = std::env::var(key).ok()?.parse().ok()?;
    (n.is_finite() && (0.0..=65536.0).contains(&n)).then_some((n * GIB as f64) as u64)
}

fn amd(root: &Path) -> Option<Gpu> {
    fs::read_dir(root).ok()?.flatten().filter_map(|entry| {
        let name = entry.file_name().into_string().ok()?;
        name.strip_prefix("card")?.parse::<u32>().ok()?;
        let read = |key: &str| fs::read_to_string(entry.path().join("device").join(key))
            .ok()?.trim().parse::<u64>().ok();
        let total = read("mem_info_vram_total")?;
        let free = total.saturating_sub(read("mem_info_vram_used")?);
        (total > 0).then_some(Gpu { name: format!("AMD {name}"), total, free })
    }).max_by_key(|g| g.total)
}

impl Gpu {
    pub fn detect() -> Self {
        if let Some(total) = setting("HFGET_VRAM_GIB") {
            return Self { name: "Manuel".into(), total, free: total };
        }
        amd(Path::new("/sys/class/drm")).unwrap_or_else(||
            Self { name: "Inconnu".into(), total: 0, free: 0 })
    }
    fn budget(&self) -> u64 {
        self.free.saturating_sub(setting("HFGET_RESERVE_GIB").unwrap_or(3 * GIB))
    }
    pub fn summary(&self) -> String {
        if self.total == 0 { return "VRAM inconnue · réglage manuel : HFGET_VRAM_GIB=16 hfget".into(); }
        let gib = |n: u64| n as f64 / GIB as f64;
        format!("{} · {:.1}/{:.1} Gio libres · budget GGUF ≈ {:.1} Gio",
            self.name, gib(self.free), gib(self.total), gib(self.budget()))
    }
    pub fn tag(&self, item: &Item) -> &'static str {
        let s = item.label.to_ascii_lowercase();
        if !s.ends_with(".gguf") || ["mmproj","projector","adapter","lora-","imatrix"].iter().any(|k| s.contains(*k)) { return ""; }
        if let Some((_, tail)) = s.rsplit_once("-*-of-") {
            if tail.trim_end_matches(".gguf").parse::<usize>().ok() != Some(item.files.len()) { return "Incomplet"; }
        }
        if self.total == 0 || item.size == 0 { "?" }
        else if item.size <= self.budget() { "Conseillé" }
        else if item.size <= self.free { "Serré" }
        else { "Dépasse" }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn detect_card() {
        let root = std::env::temp_dir().join(format!("hfget-gpu-{}",std::process::id()));
        for (card, n) in [("card0", 2), ("card1", 16), ("card1-DP-1", 32)] {
            let dir = root.join(card).join("device");
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("mem_info_vram_total"), (n*GIB).to_string()).unwrap();
            fs::write(dir.join("mem_info_vram_used"), GIB.to_string()).unwrap();
        }
        let g = amd(&root).unwrap();
        assert_eq!(g.free,15*GIB);
        let mut i = Item { label:"q-*-of-00002.gguf".into(), files:vec![0], size:16*GIB,on:false };
        assert_eq!(g.tag(&i),"Incomplet");
        i.files.push(1);
        assert_eq!(g.tag(&i),"Dépasse");
        i.label = "mmproj.gguf".into();
        assert_eq!(g.tag(&i),"");
        fs::remove_dir_all(root).unwrap();
    }
}
