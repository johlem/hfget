use super::*;
use std::{fs, path::Path, os::unix::fs::MetadataExt};
use rustix::fs::{renameat_with, RenameFlags, CWD};

const TRASH:&str=".hfget-trash-";
type Result<T> = std::result::Result<T,String>;
fn err(e:impl std::fmt::Display)->String {e.to_string()}

#[derive(PartialEq,Debug)]
struct Model {
    path:PathBuf, repo:String, trash:bool, id:(u64,u64),
    files:Vec<(String,u64,u64,i64,i64)>, bytes:u64,
}

fn regular(p:&Path,dev:u64)->Result<fs::Metadata>{
    let m=p.symlink_metadata().map_err(err)?;
    if !m.is_file() || m.dev()!=dev || m.nlink()!=1 {return Err("Not a private regular file".into())}
    Ok(m)
}

fn inspect(path:&Path)->Result<Model>{
    let meta=path.symlink_metadata().map_err(err)?;
    if !meta.is_dir() || path.parent().ok_or("Missing parent")?.metadata().map_err(err)?.dev()!=meta.dev(){
        return Err("Not a local model directory".into());
    }
    let dir=path.file_name().and_then(|n|n.to_str()).ok_or("Invalid folder name")?;
    let manifest=path.join("manifest.json");
    if regular(&manifest,meta.dev())?.len()>16*1024*1024 {return Err("Manifest too large".into())}
    let v:serde_json::Value=serde_json::from_slice(&fs::read(manifest).map_err(err)?).map_err(err)?;
    let repo=v["repo"].as_str().ok_or("Missing repository")?;
    let target=hf::parse_url(repo)?;
    let name=repo.rsplit('/').next().unwrap();
    let trash=dir==format!("{TRASH}{name}");
    if target.repo!=repo || (!trash && dir!=name) || name.starts_with(TRASH) {return Err("Folder mismatch".into())}
    let entries=v["files"].as_object().filter(|x|!x.is_empty()).ok_or("Empty manifest")?;
    let mut allowed=std::collections::BTreeSet::new();
    let mut dirs=std::collections::BTreeSet::new();
    for (n,item) in entries {
        if !hf::safe_path(n) || n.ends_with(".part") || matches!(n.as_str(),"SHA256SUMS"|"manifest.json")
            || !item["sha256"].as_str().is_some_and(|s|s.len()==64 && s.bytes().all(|b|b.is_ascii_hexdigit()))
            {return Err("Invalid manifest entry".into())}
        allowed.insert(n.clone());
        for d in Path::new(n).ancestors().skip(1){dirs.insert(d.to_path_buf());}
    }
    allowed.extend(["SHA256SUMS".to_string(),"manifest.json".to_string()]);
    let mut files=Vec::new();
    let mut bytes=0u64;
    let mut pending=vec![PathBuf::new()];
    while let Some(d)=pending.pop(){
        for e in fs::read_dir(path.join(&d)).map_err(err)? {
            let e=e.map_err(err)?;
            let rel=d.join(e.file_name());
            let m=e.path().symlink_metadata().map_err(err)?;
            if m.dev()!=meta.dev() || m.is_symlink(){return Err("Link or mount detected".into())}
            if m.is_dir() && dirs.contains(&rel){pending.push(rel);continue}
            let n=rel.to_str().ok_or("Invalid path")?;
            if !allowed.remove(n) {return Err("Untracked files present".into())}
            let m=regular(&e.path(),meta.dev())?;
            if let Some(item)=entries.get(n){
                if item["size"].as_u64()!=Some(m.len()){return Err("Size mismatch".into())}
            }
            bytes=bytes.saturating_add(m.len());
            files.push((n.to_owned(),m.len(),m.ino(),m.mtime(),m.mtime_nsec()));
        }
    }
    if !allowed.is_empty(){return Err("Missing files".into())}
    files.sort();
    Ok(Model{path:path.to_owned(),repo:repo.into(),trash,id:(meta.dev(),meta.ino()),files,bytes})
}

impl Model {
    fn apply(&self,permanent:bool)->Result<()> {
        if inspect(&self.path)? != *self {return Err("Model changed. Review it again.".into())}
        let name=self.repo.rsplit('/').next().unwrap();
        if !permanent {
            let dest=self.path.with_file_name(if self.trash{name.to_owned()}else{format!("{TRASH}{name}")});
            return renameat_with(CWD,&self.path,CWD,&dest,RenameFlags::NOREPLACE).map_err(err);
        }
        if !self.trash{return Err("Move the model to trash first".into())}
        // Pin each directory. Never recurse into arbitrary contents or follow symlinks.
        use rustix::fs::{open,openat,unlinkat,AtFlags,Mode,OFlags};
        let flags=OFlags::DIRECTORY|OFlags::NOFOLLOW|OFlags::RDONLY|OFlags::CLOEXEC;
        let root=fs::File::from(open(&self.path,flags,Mode::empty()).map_err(err)?);
        let m=root.metadata().map_err(err)?;
        if (m.dev(),m.ino())!=self.id{return Err("Model moved".into())}
        let mut handles=std::collections::BTreeMap::new();
        handles.insert(PathBuf::new(),root);
        for (n,..) in &self.files {
            for d in Path::new(n).ancestors().skip(1).collect::<Vec<_>>().into_iter().rev(){
                if handles.contains_key(d){continue}
                let parent=&handles[d.parent().ok_or("Missing parent")?];
                let fd=openat(parent,d.file_name().unwrap(),flags,Mode::empty()).map_err(err)?;
                handles.insert(d.to_owned(),fs::File::from(fd));
            }
        }
        for (n,..) in &self.files {
            let p=Path::new(n);
            unlinkat(&handles[p.parent().unwrap()],p.file_name().unwrap(),AtFlags::empty()).map_err(err)?;
        }
        for d in handles.keys().rev().filter(|p|!p.as_os_str().is_empty()){
            unlinkat(&handles[d.parent().unwrap()],d.file_name().unwrap(),AtFlags::REMOVEDIR).map_err(err)?;
        }
        fs::remove_dir(&self.path).map_err(err)
    }
}

#[derive(Default)]
pub struct Library {
    pub active:bool, models:Vec<Model>, at:usize, root:PathBuf, review:bool,
    prompt:String, typed:String, note:String, scroll:u16,
}
impl Library {
    fn scan(&mut self,root:PathBuf)->Result<()> {
        self.models.clear();
        self.at=0;
        self.review=false;
        self.scroll=0;
        self.root=root;
        disk::inspect(&self.root)?;
        self.root=self.root.canonicalize().map_err(err)?;
        for entry in fs::read_dir(&self.root).map_err(err)?.flatten(){
            if let Ok(model)=inspect(&entry.path()){self.models.push(model);}
        }
        self.models.sort_by(|a,b|(a.trash,&a.repo).cmp(&(b.trash,&b.repo)));
        Ok(())
    }
    pub fn draw(&self,f:&mut Frame){
        let [title,area,msg,foot]=Layout::vertical([Constraint::Length(2),Constraint::Min(1),Constraint::Length(2),Constraint::Length(2)]).areas(f.area());
        f.render_widget(Line::from(format!(" Models   /   {}",self.root.display())).cyan().bold(),title);
        let mut keys="↑↓ select · Enter review · c clear destination history · Esc back";
        if let Some(m)=self.models.get(self.at).filter(|_|self.review){
            let mut rows=vec![Line::from(format!("{}   {} files   {}",m.repo,m.files.len(),human(m.bytes))).bold(),
                Line::from(m.path.display().to_string()),Line::from("All variants in this folder are included.").yellow()];
            rows.extend(m.files.iter().map(|(n,b,..)|Line::from(format!(" {:>10}   {n}",human(*b)))));
            f.render_widget(Paragraph::new(rows).scroll((self.scroll,0)),area);
            keys=if m.trash{"r restore · d delete permanently · ↑↓ scroll · Esc cancel"}else{"d move to trash (recoverable, no space freed) · ↑↓ scroll · Esc cancel"};
        }else if self.models.is_empty(){
            f.render_widget(Paragraph::new("No complete hfget models here. Mixed or incomplete folders are excluded."),area);
        }else{
            let rows=self.models.iter().map(|m|ListItem::new(format!("{:<9} {:>10}   {}",if m.trash{"TRASH"}else{"MODEL"},human(m.bytes),m.repo)));
            let mut state=ListState::default().with_selected(Some(self.at));
            f.render_stateful_widget(List::new(rows).highlight_symbol("› ").highlight_style(Style::new().fg(Color::Black).bg(ACCENT)),area,&mut state);
        }
        let message=if self.prompt.is_empty(){self.note.clone()}else{
            keys="Enter confirm · Esc cancel";
            format!("Type {} to confirm: {}",self.prompt,self.typed)
        };
        f.render_widget(Paragraph::new(message).yellow().wrap(Wrap{trim:true}),msg);
        f.render_widget(Paragraph::new(keys).cyan().wrap(Wrap{trim:true}),foot);
    }
}

impl App {
    pub fn library_key(&mut self,key:KeyCode)->bool{
        if !self.library.active {
            if key!=KeyCode::F(10) || !matches!(self.screen,Screen::Form) || self.dash.page!=0{return false}
            self.library=Library{active:true,..Default::default()};
            let dir=if self.input[1].trim().is_empty(){"~/models"}else{self.input[1].as_str()};
            if let Err(e)=disk::expand(dir).and_then(|d|self.library.scan(d)){self.library.note=e;}
            return true;
        }
        let lib=&mut self.library;
        if !lib.prompt.is_empty(){
            match key {
                KeyCode::Esc=>{lib.prompt.clear();lib.typed.clear();}
                KeyCode::Backspace=>{lib.typed.pop();}
                KeyCode::Char(c) if c.is_ascii_uppercase() && lib.typed.len()<8=>lib.typed.push(c),
                KeyCode::Enter if lib.typed==lib.prompt=>{
                    let action=std::mem::take(&mut lib.prompt);
                    lib.typed.clear();
                    if action=="CLEAR"{
                        lib.note=match history::clear(){
                            Ok(())=>{
                                self.input[1].clear();
                                self.cursor[1]=0;
                                "Destination history cleared. Models and settings are unchanged.".into()
                            }
                            Err(e)=>e.to_string()
                        };
                    }else if let Some(model)=lib.models.get(lib.at){
                        let result=model.apply(action=="DELETE");
                        let root=lib.root.clone();
                        let scan=lib.scan(root);
                        lib.note=match result.and(scan){
                            Ok(())=>match action.as_str(){
                                "DELETE"=>"Permanently deleted.",
                                "RESTORE"=>"Restored.",
                                _=>"Moved to trash. Review the TRASH entry to restore or permanently delete."
                            }.into(),
                            Err(e)=>format!("Action failed. Check the directory: {e}")
                        };
                    }
                }
                _=>()
            }
            return true
        }
        match key{
            KeyCode::Esc if lib.review=>{lib.review=false;lib.scroll=0;}
            KeyCode::Esc|KeyCode::Char('q')=>lib.active=false,
            KeyCode::Up if lib.review=>lib.scroll=lib.scroll.saturating_sub(1),
            KeyCode::Down if lib.review=>lib.scroll=lib.scroll.saturating_add(1).min(lib.models[lib.at].files.len().min(65535) as u16),
            KeyCode::Up=>lib.at=lib.at.saturating_sub(1),
            KeyCode::Down=>lib.at=(lib.at+1).min(lib.models.len().saturating_sub(1)),
            KeyCode::Char('c') if !lib.review=>lib.prompt="CLEAR".into(),
            KeyCode::Enter if !lib.models.is_empty()=>{lib.review=true;lib.note.clear();}
            KeyCode::Char('d') if lib.review=>lib.prompt=if lib.models[lib.at].trash{"DELETE"}else{"TRASH"}.into(),
            KeyCode::Char('r') if lib.review && lib.models[lib.at].trash=>lib.prompt="RESTORE".into(),
            _=>()
        }
        true
    }
}

#[test]
fn model_lifecycle(){
    let root=std::env::temp_dir().join(format!("hfget-library-{}",std::process::id()));
    fs::create_dir(&root).unwrap();
    let dir=root.join("demo");
    fs::create_dir_all(dir.join("quant")).unwrap();
    fs::write(dir.join("quant/a.gguf"),b"abc").unwrap();
    let sum="ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    let data=serde_json::json!({"repo":"owner/demo","files":{"quant/a.gguf":{"size":3,"sha256":sum}}});
    fs::write(dir.join("manifest.json"),data.to_string()).unwrap();
    fs::write(dir.join("SHA256SUMS"),format!("{sum}  quant/a.gguf\n")).unwrap();
    let m=inspect(&dir).unwrap();
    assert!(m.apply(true).is_err());
    fs::write(dir.join("untracked"),"keep").unwrap();
    assert!(m.apply(false).is_err());
    fs::remove_file(dir.join("untracked")).unwrap();
    std::os::unix::fs::symlink(&root,dir.join("link")).unwrap();
    assert!(inspect(&dir).is_err());
    fs::remove_file(dir.join("link")).unwrap();
    let trash=root.join(".hfget-trash-demo");
    m.apply(false).unwrap();
    inspect(&trash).unwrap().apply(false).unwrap();
    inspect(&dir).unwrap().apply(false).unwrap();
    inspect(&trash).unwrap().apply(true).unwrap();
    fs::remove_dir(root).unwrap();
}
