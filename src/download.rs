//! Téléchargement avec reprise, détection de blocage et contrôle SHA-256.
use crate::hf::{check_status, Client, RemoteFile};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const BLOCK: usize = 1 << 20;
const SYNC_EVERY: u64 = 256 << 20;
const MAX_TRIES: u32 = 8;

#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    Waiting,
    Downloading,
    Checking,
    /// `true` : comparé à l'empreinte officielle ; `false` : taille seule contrôlée.
    Done(bool),
    Failed(String),
}

pub struct FileState {
    pub file: RemoteFile,
    pub done: u64,
    pub phase: Phase,
}

pub struct Job {
    pub client: Client,
    pub repo: String,
    pub commit: String,
    pub dir: PathBuf,
    pub files: Mutex<Vec<FileState>>,
    pub net: Mutex<u64>,
    pub log: Mutex<String>,
    pub cancel: AtomicBool,
    pub finished: AtomicBool,
    pub stall: Duration,
    pub backoff: Duration,
}

enum Fail {
    Cancelled,
    /// Inutile de réessayer (404, disque plein…).
    Fatal(String),
    Retry(String),
}

fn io(what: &str) -> impl Fn(std::io::Error) -> Fail + '_ {
    move |e| Fail::Fatal(format!("{what} : {e}"))
}

pub fn part_path(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(".part");
    s.into()
}

fn len(p: &Path) -> Option<u64> {
    fs::metadata(p).ok().filter(|m| m.is_file()).map(|m| m.len())
}

/// Octets restant à écrire, en tenant compte de ce qui est déjà sur le disque.
pub fn needed(dir: &Path, files: &[RemoteFile]) -> u64 {
    files
        .iter()
        .map(|f| {
            let p = dir.join(&f.path);
            if len(&p) == Some(f.size) {
                return 0;
            }
            f.size.saturating_sub(len(&part_path(&p)).unwrap_or(0))
        })
        .sum()
}

impl Job {
    pub fn new(client: Client, repo: String, commit: String, dir: PathBuf, files: Vec<RemoteFile>) -> Self {
        let files = files.into_iter().map(|file| FileState { file, done: 0, phase: Phase::Waiting }).collect();
        Self {
            client,
            repo,
            commit,
            dir,
            files: Mutex::new(files),
            net: Mutex::new(0),
            log: Mutex::new(String::new()),
            cancel: AtomicBool::new(false),
            finished: AtomicBool::new(false),
            stall: Duration::from_secs(60),
            backoff: Duration::from_secs(2),
        }
    }

    fn set(&self, i: usize, phase: Phase) {
        self.files.lock().unwrap()[i].phase = phase;
    }
    fn done(&self, i: usize, n: u64) {
        self.files.lock().unwrap()[i].done = n;
    }
    fn say(&self, s: impl Into<String>) {
        *self.log.lock().unwrap() = s.into();
    }
    fn stop(&self) -> Result<(), Fail> {
        if self.cancel.load(Ordering::Relaxed) { Err(Fail::Cancelled) } else { Ok(()) }
    }

    pub fn run(self: &Arc<Self>) {
        let n = self.files.lock().unwrap().len();
        let mut sums = BTreeMap::new();
        for i in 0..n {
            let file = self.files.lock().unwrap()[i].file.clone();
            match self.one(i, &file) {
                Ok(sum) => {
                    self.done(i, file.size);
                    self.set(i, Phase::Done(file.sha256.is_some()));
                    sums.insert(file.path, sum);
                }
                Err(Fail::Cancelled) => break,
                Err(Fail::Fatal(e)) | Err(Fail::Retry(e)) => self.set(i, Phase::Failed(e)),
            }
        }
        if !sums.is_empty() {
            match self.write_reports(&sums) {
                Ok(()) => {
                    self.say("Saved SHA256SUMS and manifest.json");
                    #[cfg(not(test))]
                    if sums.len()==n {
                        if let Some(dir)=self.dir.parent() {
                            if let Err(e)=crate::history::remember(dir){
                                self.say(&format!("Download complete. Could not remember destination: {e}"));
                            }
                        }
                    }
                }
                Err(e) => self.say(format!("Could not save reports: {e}")),
            }
        }
        self.finished.store(true, Ordering::Release);
    }

    fn one(self: &Arc<Self>, i: usize, f: &RemoteFile) -> Result<String, Fail> {
        let path = self.dir.join(&f.path);
        let part = part_path(&path);
        fs::create_dir_all(path.parent().unwrap()).map_err(io("creating folder"))?;

        // Déjà présent : on relit le disque au lieu de retélécharger.
        if len(&path) == Some(f.size) {
            self.set(i, Phase::Checking);
            let sum = hex(self.hash_file(i, &path)?.finalize());
            if f.sha256.as_ref().is_none_or(|s| *s == sum) {
                return Ok(sum);
            }
            self.say(format!("{} is corrupt. Downloading again", f.path));
        }

        let mut tries = 0;
        let mut bad_hash = false;
        loop {
            let before = len(&part).unwrap_or(0);
            match self.attempt(i, f, &part) {
                Ok(sum) if f.sha256.as_ref().is_none_or(|s| *s == sum) => {
                    fs::rename(&part, &path).map_err(io("renaming"))?;
                    return Ok(sum);
                }
                Ok(_) => {
                    fs::remove_file(&part).map_err(io("removing"))?;
                    if bad_hash {
                        return Err(Fail::Fatal("SHA-256 mismatch twice. File rejected".into()));
                    }
                    bad_hash = true;
                    self.say(format!("{} : checksum mismatch, retrying", f.path));
                }
                Err(Fail::Retry(e)) => {
                    // Le compteur repart à zéro dès que ça avance.
                    tries = if len(&part).unwrap_or(0) > before { 1 } else { tries + 1 };
                    if tries >= MAX_TRIES {
                        return Err(Fail::Fatal(format!("{e} (stopped after {MAX_TRIES} attempts)")));
                    }
                    let wait = self.backoff * 2u32.pow(tries - 1).min(30);
                    self.say(format!("{e} : attempt {}/{MAX_TRIES} in {} s", tries + 1, wait.as_secs()));
                    let t = Instant::now();
                    while t.elapsed() < wait {
                        self.stop()?;
                        std::thread::sleep(Duration::from_millis(50).min(wait));
                    }
                }
                Err(e) => return Err(e),
            }
        }
    }

    fn attempt(self: &Arc<Self>, i: usize, f: &RemoteFile, part: &Path) -> Result<String, Fail> {
        let mut pos = len(part).unwrap_or(0);
        if pos > f.size {
            fs::remove_file(part).map_err(io("removing"))?;
            pos = 0;
        }
        let mut hash = Sha256::new();
        if pos > 0 {
            self.set(i, Phase::Checking);
            hash = self.hash_file(i, part)?;
        }
        self.set(i, Phase::Downloading);
        let mut out = OpenOptions::new().create(true).append(true).open(part).map_err(io("opening"))?;

        if pos < f.size {
            // Un fil lit le réseau ; ici on écrit. Un blocage se voit au délai de réception.
            let (tx, rx) = sync_channel::<Result<(bool, Vec<u8>), Fail>>(8);
            let (me, url) = (self.clone(), self.client.file_url(&self.repo, &self.commit, &f.path));
            let from = pos;
            std::thread::spawn(move || {
                let resp = match me.client.get(&url, from) {
                    Ok(r) => r,
                    Err(e) => return drop(tx.send(Err(Fail::Retry(e)))),
                };
                let code = resp.status().as_u16();
                if let Err(e) = check_status(code) {
                    let again = code == 429 || code >= 500;
                    return drop(tx.send(Err(if again { Fail::Retry(e) } else { Fail::Fatal(e) })));
                }
                let mut body = resp.into_body().into_reader();
                let mut restart = from > 0 && code != 206;
                loop {
                    let mut buf = vec![0; BLOCK];
                    let msg = match body.read(&mut buf) {
                        Ok(0) => return,
                        Ok(n) => {
                            buf.truncate(n);
                            Ok((std::mem::take(&mut restart), buf))
                        }
                        Err(e) => Err(Fail::Retry(format!("connection lost: {e}"))),
                    };
                    let end = msg.is_err();
                    if tx.send(msg).is_err() || end {
                        return;
                    }
                }
            });

            let (mut last, mut synced) = (Instant::now(), pos);
            while pos < f.size {
                self.stop()?;
                let (restart, buf) = match rx.recv_timeout(Duration::from_millis(200)) {
                    Ok(m) => m?,
                    Err(RecvTimeoutError::Timeout) if last.elapsed() < self.stall => continue,
                    Err(RecvTimeoutError::Timeout) => return Err(Fail::Retry("no data received".into())),
                    Err(RecvTimeoutError::Disconnected) => return Err(Fail::Retry("connection closed early".into())),
                };
                last = Instant::now();
                if restart {
                    // Le serveur a ignoré la reprise et renvoie tout depuis le début.
                    out.set_len(0).map_err(io("writing"))?;
                    (pos, synced, hash) = (0, 0, Sha256::new());
                }
                if pos + buf.len() as u64 > f.size {
                    drop(out);
                    fs::remove_file(part).map_err(io("removing"))?;
                    return Err(Fail::Fatal("server sent more data than expected".into()));
                }
                out.write_all(&buf).map_err(io("writing"))?;
                hash.update(&buf);
                pos += buf.len() as u64;
                self.done(i, pos);
                *self.net.lock().unwrap() += buf.len() as u64;
                // Vide le cache régulièrement : la progression reflète le vrai disque.
                if pos - synced >= SYNC_EVERY {
                    out.sync_data().map_err(io("writing"))?;
                    synced = pos;
                    last = Instant::now();
                }
            }
        }
        out.sync_all().map_err(io("writing"))?;
        Ok(hex(hash.finalize()))
    }

    fn hash_file(&self, i: usize, p: &Path) -> Result<Sha256, Fail> {
        let mut f = File::open(p).map_err(io("reading"))?;
        // Demande au noyau d'oublier son cache, pour relire réellement le disque.
        let _ = f.sync_all();
        let _ = rustix::fs::fadvise(&f, 0, None, rustix::fs::Advice::DontNeed);
        let (mut h, mut buf, mut n) = (Sha256::new(), vec![0; BLOCK], 0u64);
        loop {
            self.stop()?;
            let r = f.read(&mut buf).map_err(io("reading"))?;
            if r == 0 {
                return Ok(h);
            }
            h.update(&buf[..r]);
            n += r as u64;
            self.done(i, n);
        }
    }

    /// Complète les rapports existants : plusieurs versions peuvent partager le dossier.
    fn write_reports(&self, sums: &BTreeMap<String, String>) -> std::io::Result<()> {
        let p = self.dir.join("SHA256SUMS");
        let mut all: BTreeMap<String, String> = fs::read_to_string(&p)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.split_once("  ").map(|(s, f)| (f.to_string(), s.to_string())))
            .collect();
        all.extend(sums.clone());
        let text: String = all.iter().map(|(f, s)| format!("{s}  {f}\n")).collect();
        fs::write(&p, text)?;

        let p = self.dir.join("manifest.json");
        let mut m: serde_json::Value = fs::read_to_string(&p)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .filter(|v: &serde_json::Value| v["files"].is_object())
            .unwrap_or_else(|| serde_json::json!({ "files": {} }));
        m["repo"] = self.repo.clone().into();
        for s in self.files.lock().unwrap().iter() {
            if let Some(sum) = sums.get(&s.file.path) {
                m["files"][&s.file.path] = serde_json::json!({
                    "size": s.file.size,
                    "sha256": sum,
                    "official_sha256_match": s.file.sha256.is_some(),
                    "commit": self.commit,
                });
            }
        }
        fs::write(&p, serde_json::to_string_pretty(&m).unwrap() + "\n")
    }
}

fn hex(b: impl AsRef<[u8]>) -> String {
    b.as_ref().iter().map(|x| format!("{x:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::sync::atomic::AtomicUsize;

    #[derive(Clone, Copy, PartialEq)]
    enum Mode { Normal, CutFirst, StallFirst, IgnoreRange, Corrupt, NotFound }

    fn data() -> Vec<u8> {
        (0..3_000_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect()
    }

    fn server(mode: Mode) -> (String, Arc<AtomicUsize>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let hits = Arc::new(AtomicUsize::new(0));
        let h = hits.clone();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let (mut s, n) = (s.unwrap(), h.fetch_add(1, Ordering::SeqCst));
                std::thread::spawn(move || {
                    let mut from = 0usize;
                    for line in BufReader::new(s.try_clone().unwrap()).lines() {
                        let line = line.unwrap().to_lowercase();
                        if line.is_empty() { break; }
                        if let Some(r) = line.strip_prefix("range: bytes=") {
                            from = r.trim_end_matches('-').parse().unwrap();
                        }
                    }
                    let mut d = data();
                    if mode == Mode::NotFound {
                        let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                        return;
                    }
                    if mode == Mode::Corrupt { d[42] ^= 1; }
                    if mode == Mode::IgnoreRange { from = 0; }
                    let code = if from > 0 { "206 Partial Content" } else { "200 OK" };
                    let body = &d[from..];
                    let _ = write!(s, "HTTP/1.1 {code}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                    if n == 0 && matches!(mode, Mode::CutFirst | Mode::StallFirst) {
                        let _ = s.write_all(&body[..1_000_000]);
                        if mode == Mode::StallFirst { std::thread::sleep(Duration::from_secs(5)); }
                        return;
                    }
                    let _ = s.write_all(body);
                });
            }
        });
        (base, hits)
    }

    fn run(name: &str, mode: Mode, prep: impl Fn(&Path)) -> (PathBuf, Phase, usize) {
        let dir = std::env::temp_dir().join(format!("hfget-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("Q6")).unwrap();
        prep(&dir.join("Q6/m.gguf"));
        let (base, hits) = server(mode);
        let sha = hex(Sha256::digest(data()));
        let f = RemoteFile { path: "Q6/m.gguf".into(), size: 3_000_000, sha256: Some(sha) };
        let mut job = Job::new(Client::new(&base, None), "a/b".into(), "0".repeat(40), dir.clone(), vec![f]);
        job.stall = Duration::from_millis(600);
        job.backoff = Duration::from_millis(10);
        let job = Arc::new(job);
        job.run();
        let phase = job.files.lock().unwrap()[0].phase.clone();
        (dir, phase, hits.load(Ordering::SeqCst))
    }

    fn good(r: &(PathBuf, Phase, usize)) {
        assert_eq!(r.1, Phase::Done(true));
        assert_eq!(fs::read(r.0.join("Q6/m.gguf")).unwrap(), data());
        assert!(!r.0.join("Q6/m.gguf.part").exists());
        assert!(fs::read_to_string(r.0.join("SHA256SUMS")).unwrap().ends_with("  Q6/m.gguf\n"));
        fs::remove_dir_all(&r.0).unwrap();
    }

    #[test]
    fn simple() { good(&run("simple", Mode::Normal, |_| {})); }
    #[test]
    fn coupure_reseau() { let r = run("cut", Mode::CutFirst, |_| {}); assert_eq!(r.2, 2); good(&r); }
    #[test]
    fn blocage_reseau() { let r = run("stall", Mode::StallFirst, |_| {}); assert_eq!(r.2, 2); good(&r); }
    #[test]
    fn reprise() { good(&run("resume", Mode::Normal, |p| fs::write(part_path(p), &data()[..1_234_567]).unwrap())); }
    #[test]
    fn reprise_ignoree() { good(&run("norange", Mode::IgnoreRange, |p| fs::write(part_path(p), &data()[..1_234_567]).unwrap())); }
    #[test]
    fn part_complet() {
        let r = run("full", Mode::Normal, |p| fs::write(part_path(p), data()).unwrap());
        assert_eq!(r.2, 0);
        good(&r);
    }
    #[test]
    fn deja_present() { let r = run("have", Mode::Normal, |p| fs::write(p, data()).unwrap()); assert_eq!(r.2, 0); good(&r); }
    #[test]
    fn present_mais_abime() {
        let r = run("rot", Mode::Normal, |p| { let mut d = data(); d[7] ^= 1; fs::write(p, d).unwrap() });
        assert_eq!(r.2, 1);
        good(&r);
    }
    #[test]
    fn empreinte_fausse() {
        let r = run("bad", Mode::Corrupt, |_| {});
        assert!(matches!(r.1, Phase::Failed(_)));
        assert!(!r.0.join("Q6/m.gguf").exists() && !r.0.join("SHA256SUMS").exists());
        fs::remove_dir_all(&r.0).unwrap();
    }
    #[test]
    fn introuvable() {
        let r = run("404", Mode::NotFound, |_| {});
        assert!(matches!(r.1, Phase::Failed(_)));
        assert_eq!(r.2, 1);
        fs::remove_dir_all(&r.0).unwrap();
    }
}
