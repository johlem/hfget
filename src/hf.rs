//! Lecture de l'URL et de la liste des fichiers via l'API Hugging Face.
use serde_json::Value;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub repo: String,
    pub rev: String,
    /// Dossier, fichier ou nom de quantification visé par l'URL (vide = tout le dépôt).
    pub focus: String,
}

#[derive(Clone, Debug)]
pub struct RemoteFile {
    pub path: String,
    pub size: u64,
    /// Empreinte officielle ; absente pour les petits fichiers texte (hors LFS).
    pub sha256: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Repo {
    pub target: Target,
    pub commit: String,
    pub files: Vec<RemoteFile>,
}

#[derive(Clone)]
pub struct Client {
    pub agent: ureq::Agent,
    pub base: String,
    token: Option<String>,
}

impl Client {
    pub fn from_env() -> Self {
        let base = std::env::var("HF_ENDPOINT").unwrap_or_else(|_| "https://huggingface.co".into());
        let token = std::env::var("HF_TOKEN").ok().filter(|t| !t.trim().is_empty());
        Self::new(&base, token)
    }

    pub fn new(base: &str, token: Option<String>) -> Self {
        let base = base.trim_end_matches('/').to_string();
        // Le jeton ne part jamais en clair, et ureq ne le transmet pas aux redirections.
        let token = token.map(|t| t.trim().to_string()).filter(|_| base.starts_with("https://"));
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_recv_response(Some(Duration::from_secs(60)))
            .user_agent("hfget/0.1")
            .build()
            .into();
        Self { agent, base, token }
    }

    pub fn has_token(&self) -> bool {
        self.token.is_some()
    }

    pub fn get(&self, url: &str, from: u64) -> Result<ureq::http::Response<ureq::Body>, String> {
        let mut req = self.agent.get(url);
        if let Some(t) = &self.token {
            req = req.header("Authorization", format!("Bearer {t}"));
        }
        if from > 0 {
            req = req.header("Range", format!("bytes={from}-"));
        }
        req.call().map_err(|e| format!("réseau : {e}"))
    }

    fn json(&self, url: &str) -> Result<(Value, Option<String>), String> {
        let mut resp = self.get(url, 0)?;
        check_status(resp.status().as_u16())?;
        let next = resp.headers().get("link").and_then(|v| v.to_str().ok()).and_then(next_link);
        let text = resp
            .body_mut()
            .with_config()
            .limit(64 << 20)
            .read_to_string()
            .map_err(|e| format!("réponse illisible : {e}"))?;
        let v = serde_json::from_str(&text).map_err(|_| "réponse inattendue de Hugging Face".to_string())?;
        Ok((v, next))
    }

    pub fn list(&self, target: Target) -> Result<Repo, String> {
        // On fige le commit : tous les fichiers viennent de la même version du dépôt.
        let (info, _) = self.json(&format!("{}/api/models/{}/revision/{}", self.base, target.repo, target.rev))?;
        let commit = info["sha"].as_str().unwrap_or_default().to_string();
        if commit.len() != 40 || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("commit du dépôt introuvable".into());
        }
        let mut url = format!("{}/api/models/{}/tree/{}?recursive=true", self.base, target.repo, commit);
        let mut files = Vec::new();
        loop {
            let (page, next) = self.json(&url)?;
            for e in page.as_array().ok_or("liste de fichiers inattendue")? {
                if e["type"] != "file" {
                    continue;
                }
                let path = e["path"].as_str().ok_or("fichier sans nom")?.to_string();
                if !safe_path(&path) {
                    return Err(format!("nom de fichier refusé par sécurité : {}", path.escape_debug()));
                }
                let size = e["lfs"]["size"].as_u64().or(e["size"].as_u64()).ok_or("fichier sans taille")?;
                let sha256 = e["lfs"]["oid"].as_str().map(|s| s.trim_start_matches("sha256:").to_lowercase());
                files.push(RemoteFile { path, size, sha256 });
            }
            match next {
                Some(n) if n.starts_with(&format!("{}/", self.base)) => url = n,
                Some(_) => return Err("pagination vers un autre site refusée".into()),
                None => break,
            }
        }
        if files.is_empty() {
            return Err("ce dépôt ne contient aucun fichier".into());
        }
        Ok(Repo { target, commit, files })
    }

    pub fn file_url(&self, repo: &str, commit: &str, path: &str) -> String {
        format!("{}/{}/resolve/{}/{}", self.base, repo, commit, encode(path))
    }
}

pub fn check_status(code: u16) -> Result<(), String> {
    match code {
        200 | 206 => Ok(()),
        401 | 403 => Err("accès refusé : dépôt inexistant, privé ou à licence à accepter. Accepte la licence sur le site, puis lance avec HF_TOKEN".into()),
        404 => Err("introuvable (404) : vérifie l'URL".into()),
        429 => Err("trop de requêtes (429) : réessaie dans quelques minutes".into()),
        c => Err(format!("réponse HTTP {c}")),
    }
}

fn next_link(h: &str) -> Option<String> {
    h.split(',').find(|p| p.contains("rel=\"next\"")).and_then(|p| Some(p.split('<').nth(1)?.split('>').next()?.to_string()))
}

fn encode(path: &str) -> String {
    path.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Un nom venu du réseau ne doit jamais pouvoir écrire hors du dossier choisi.
pub fn safe_path(p: &str) -> bool {
    !p.is_empty()
        && !p.contains('\\')
        && !p.chars().any(char::is_control)
        && p.split('/').all(|c| !c.is_empty() && c != "." && c != "..")
}

pub fn parse_url(input: &str) -> Result<Target, String> {
    let s = input.trim();
    let s = s.split(['?', '#']).next().unwrap_or("");
    let s = s.strip_prefix("https://").or_else(|| s.strip_prefix("http://")).unwrap_or(s);
    let mut parts: Vec<&str> = s.split('/').filter(|p| !p.is_empty()).collect();
    if let Some(first) = parts.first().copied() {
        if ["huggingface.co", "www.huggingface.co", "hf.co"].contains(&first) {
            parts.remove(0);
        } else if first.contains('.') && (input.contains("://") || parts.len() > 2) {
            return Err(format!("site non pris en charge : {first} (attendu : huggingface.co)"));
        }
    }
    if matches!(parts.first(), Some(&"datasets") | Some(&"spaces")) {
        return Err("seuls les modèles sont pris en charge (pas les datasets ni les spaces)".into());
    }
    if parts.len() < 2 {
        return Err("URL incomplète. Exemple : https://huggingface.co/unsloth/Qwen4-35B-A3B-GGUF".into());
    }
    // Forme Ollama : proprietaire/depot:QUANT
    let (name, quant) = parts[1].split_once(':').unwrap_or((parts[1], ""));
    let ok = |x: &str| {
        !x.is_empty() && x != "." && x != ".." && x.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
    };
    let (mut rev, mut focus) = ("main".to_string(), quant.to_string());
    if parts.len() > 3 && ["tree", "blob", "resolve"].contains(&parts[2]) {
        rev = parts[3].to_string();
        if parts.len() > 4 {
            focus = parts[4..].join("/");
        }
    }
    if !ok(parts[0]) || !ok(name) || !ok(&rev) {
        return Err("caractères inattendus dans l'URL".into());
    }
    Ok(Target { repo: format!("{}/{}", parts[0], name), rev, focus })
}

/// Une ligne cochable : une quantification complète, ou un fichier seul.
#[derive(Clone, Debug)]
pub struct Item {
    pub label: String,
    pub files: Vec<usize>,
    pub size: u64,
    pub on: bool,
}

pub fn group(repo: &Repo) -> Vec<Item> {
    let mut items: Vec<Item> = Vec::new();
    for (i, f) in repo.files.iter().enumerate() {
        let label = if f.path.to_ascii_lowercase().ends_with(".gguf") {
            shard_label(&f.path)
        } else { match f.path.split_once('/') {
            Some((dir, _)) => format!("{dir}/"),
            None => shard_label(&f.path),
        }};
        match items.iter_mut().find(|x| x.label == label) {
            Some(x) => {
                x.files.push(i);
                x.size += f.size;
            }
            None => items.push(Item { label, files: vec![i], size: f.size, on: false }),
        }
    }
    let focus = repo.target.focus.to_lowercase();
    for it in &mut items {
        let root = !it.label.contains('/') && !it.label.to_ascii_lowercase().ends_with(".gguf");
        // Petits fichiers de la racine (licence, config, tokenizer) : cochés d'office.
        it.on = root && it.size < 50_000_000 && it.label != ".gitattributes";
        if !focus.is_empty() {
            let dir = it.label.trim_end_matches('/').to_lowercase();
            it.on |= dir == focus || dir.starts_with(&format!("{focus}/"))
                || focus.starts_with(&format!("{dir}/"))
                || it.files.iter().any(|&i| {
                    let p = repo.files[i].path.to_lowercase();
                    p == focus || dir.rsplit_once("-*-of-").is_some_and(|(stem, _)| stem.ends_with(&format!("-{focus}"))) || p.ends_with(&format!("-{focus}.gguf"))
                });
        }
    }
    // Dossiers d'abord (par taille), puis fichiers de la racine.
    items.sort_by(|a, b| {
        (!a.label.ends_with('/'), a.size, &a.label).cmp(&(!b.label.ends_with('/'), b.size, &b.label))
    });
    items
}

/// `model-00001-of-00014.safetensors` -> `model-*-of-00014.safetensors`
fn shard_label(name: &str) -> String {
    if let Some(p) = name.find("-of-") {
        let (head, tail) = name.split_at(p);
        if let Some(d) = head.rfind('-') {
            let n = &head[d + 1..];
            if n.len() >= 4 && n.bytes().all(|b| b.is_ascii_digit()) {
                return format!("{}-*{}", &head[..d], tail);
            }
        }
    }
    name.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls() {
        let t = |s: &str| parse_url(s).map(|t| (t.repo, t.rev, t.focus));
        let r = |a: &str, b: &str, c: &str| Ok((a.to_string(), b.to_string(), c.to_string()));
        assert_eq!(t("https://huggingface.co/unsloth/Q-GGUF"), r("unsloth/Q-GGUF", "main", ""));
        assert_eq!(t(" unsloth/Q-GGUF "), r("unsloth/Q-GGUF", "main", ""));
        assert_eq!(t("https://huggingface.co/unsloth/Q/tree/main/UD-Q6_K_XL"), r("unsloth/Q", "main", "UD-Q6_K_XL"));
        assert_eq!(t("https://huggingface.co/a/b/blob/main/x/y.gguf?download=true"), r("a/b", "main", "x/y.gguf"));
        assert_eq!(t("hf.co/a/b:UD-Q4_K_M"), r("a/b", "main", "UD-Q4_K_M"));
        assert!(t("https://evil.com/a/b").is_err());
        assert!(t("https://huggingface.co/datasets/a/b").is_err());
        assert!(t("https://huggingface.co/a").is_err());
        assert!(t("a/..").is_err());
    }

    #[test]
    fn paths() {
        assert!(safe_path("UD-Q4/x.gguf"));
        for p in ["../x", "a/../../x", "/etc/passwd", "a//b", "a\\b", "a\x1b[2J", ""] {
            assert!(!safe_path(p), "{p:?}");
        }
    }

    #[test]
    fn variants() {
        let repo = Repo {
            target: parse_url("a/b:Q4").unwrap(),
            commit: String::new(),
            files: ["dir/m-Q4-00001-of-00002.gguf","dir/m-Q4-00002-of-00002.gguf","dir/m-Q8.gguf"]
                .into_iter().map(|p| RemoteFile {path:p.into(),size:100,sha256:None}).collect(),
        };
        let items = group(&repo);
        assert_eq!(items.len(),2);
        assert_eq!(items.iter().find(|i| i.on).unwrap().size,200);
        assert_eq!(encode("Qwen & +"),"Qwen%20%26%20%2B");
    }

    #[test]
    fn grouping() {
        let f = |p: &str, size| RemoteFile { path: p.into(), size, sha256: None };
        let repo = Repo {
            target: parse_url("a/b/tree/main/Q6").unwrap(),
            commit: String::new(),
            files: vec![
                f("Q6/m-00001-of-00002.gguf", 60_000_000), f("Q6/m-00002-of-00002.gguf", 60_000_000),
                f("Q4/m.gguf", 70_000_000), f("README.md", 10), f(".gitattributes", 10), f("mmproj.gguf", 900_000_000),
                f("m-00001-of-00002.safetensors", 90_000_000), f("m-00002-of-00002.safetensors", 90_000_000),
            ],
        };
        let on: Vec<_> = group(&repo).into_iter().filter(|i| i.on).map(|i| (i.label, i.files.len())).collect();
        assert_eq!(on, [("README.md".to_string(), 1), ("Q6/m-*-of-00002.gguf".to_string(), 2)]);
        assert!(group(&repo).iter().any(|i| i.label == "m-*-of-00002.safetensors" && i.files.len() == 2));
    }
}

impl Client {
    pub fn search(&self, query: &str) -> Result<Vec<String>, String> {
        let url = format!("{}/api/models?search={}&filter=gguf&sort=downloads&direction=-1&limit=40",
            self.base, encode(query.trim()));
        let (page, _) = self.json(&url)?;
        let rows: Vec<_> = page.as_array().ok_or("Réponse de recherche invalide")?.iter()
            .filter_map(|v| v["id"].as_str().or_else(|| v["modelId"].as_str()))
            .filter(|s| parse_url(s).is_ok_and(|t| t.repo == *s))
            .map(str::to_owned).collect();
        if rows.is_empty() { return Err("Aucun dépôt GGUF trouvé. Essaie un terme plus court.".into()); }
        Ok(rows)
    }
}
