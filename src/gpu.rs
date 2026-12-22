use crate::hf::Item;
use std::{fs, path::Path};

const GIB: u64 = 1 << 30;
pub struct Gpu {
    pub name: String,
    pub total: u64,
    pub free: u64,
    pub reserve:u64,
    pub mode:String,
    pub ram:u64,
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
        (total > 0).then(|| Gpu::new(format!("AMD {name}"), total, free))
    }).max_by_key(|g| g.total)
}

impl Gpu {
    fn new(name:String,total:u64,free:u64)->Self{
        let c=crate::settings::get();
        let reserve=setting("HFGET_RESERVE_GIB").unwrap_or(c.reserve*GIB);
        let ram=crate::resources::memory("MemAvailable").unwrap_or(0).saturating_sub(4*GIB);
        Self{name,total,free,reserve,mode:c.mode,ram}
    }
    pub fn physical()->Self{
        amd(Path::new("/sys/class/drm")).unwrap_or_else(|| Self::new("Unknown".into(),0,0))
    }
    pub fn detect() -> Self {
        if let Some(total)=setting("HFGET_VRAM_GIB"){Self::new("Manual".into(),total,total)}
        else {Self::physical()}
    }
    pub fn budget(&self)->u64 {
        (if self.mode=="capacity"{self.total}else{self.free}).saturating_sub(self.reserve)
    }
    pub fn summary(&self) -> String {
        if self.total==0 {return "Unknown VRAM · set manually: HFGET_VRAM_GIB=16 hfget".into();}
        format!("{} · {} · GPU budget {} · reserve {}", self.name,self.mode,
            crate::resources::gib(self.budget()),crate::resources::gib(self.reserve))
    }
    pub fn tag(&self, item: &Item) -> &'static str {
        let s = item.label.to_ascii_lowercase();
        if !s.ends_with(".gguf") || ["mmproj","projector","adapter","lora-","imatrix"].iter().any(|k| s.contains(*k)) { return ""; }
        if let Some((_, tail)) = s.rsplit_once("-*-of-") {
            if tail.trim_end_matches(".gguf").parse::<usize>().ok() != Some(item.files.len()) { return "Incomplete"; }
        }
        if self.total == 0 || item.size == 0 { "?" }
        else if item.size <= self.budget() { "Suggested" }
        else if self.mode=="hybrid" && item.size<=self.budget().saturating_add(self.ram) { "Hybrid" }
        else if item.size <= (if self.mode=="capacity"{self.total}else{self.free}) { "Tight" }
        else { "Too large" }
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
        let mut g = amd(&root).unwrap();
        g.mode="available".into();
        assert_eq!(g.free,15*GIB);
        let mut i = Item { label:"q-*-of-00002.gguf".into(), files:vec![0], size:16*GIB,on:false };
        assert_eq!(g.tag(&i),"Incomplete");
        i.files.push(1);
        assert_eq!(g.tag(&i),"Too large");
        g.reserve=3*GIB;
        g.mode="capacity".into();
        assert_eq!(g.budget(),13*GIB);
        g.mode="hybrid".into();
        g.ram=8*GIB;
        assert_eq!(g.tag(&i),"Hybrid");
        i.label = "mmproj.gguf".into();
        assert_eq!(g.tag(&i),"");
        fs::remove_dir_all(root).unwrap();
    }
}
