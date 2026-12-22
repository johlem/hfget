//! One non-blocking release check per interactive session. No model or token data.
use crate::{settings, standalone, KeyCode, Frame, Layout, Constraint, Line, Paragraph, Stylize, Wrap, panel};
use std::sync::mpsc::{self, Receiver, TryRecvError};

#[derive(Default)]
pub struct Notice {
    pending: Option<Receiver<Option<(String,String)>>>,
    release: Option<String>,
    notes: String,
    pub open: bool,
    confirming: bool,
    scroll: usize,
    page: usize,
    last: usize,
    pub install: Option<String>,
}

fn official_source() -> bool {
    if standalone::is_static() {return true;}
    let path = settings::path().with_file_name("source");
    let source = std::env::var("HFGET_UPDATE_SOURCE").ok().filter(|s| !s.is_empty())
        .or_else(|| std::fs::read_to_string(path).ok());
    source.is_none_or(|s| matches!(s.trim(), "" | "github:johlem/hfget" | "github:johlem/hfget/main"))
}

impl Notice {
    pub fn start(interactive: bool) -> Self {
        if !interactive || !settings::get().updates ||
            std::env::var_os("HFGET_NO_UPDATE_CHECK").is_some() || !official_source() {
            return Self::default();
        }
        let (tx,rx)=mpsc::channel();
        std::thread::spawn(move || {
            let _=tx.send(standalone::check_with_notes().ok().flatten());
        });
        Self { pending:Some(rx), ..Self::default() }
    }

    pub fn poll(&mut self) {
        if !settings::get().updates && !self.open {
            *self=Self::default();
            return;
        }
        let Some(rx)=&self.pending else {return};
        match rx.try_recv(){
            Err(TryRecvError::Empty)=>return,
            Ok(Some((version,notes)))=>{self.scroll=0; self.release=Some(version); self.notes=notes;}
            Ok(None)=>(),
            Err(TryRecvError::Disconnected)=>()
        }
        self.pending=None;
    }

    pub fn banner(&self)->Option<String>{
        Some(format!("Update available: {} → {}  ·  F12 what's new",
            env!("CARGO_PKG_VERSION"),self.release.as_deref()?))
    }

    pub fn key(&mut self,code:KeyCode)->bool{
        if !self.open {
            if code!=KeyCode::F(12){return false}
            self.open=true;
            self.scroll=0;
            return true;
        }
        if self.pending.is_some(){
            if matches!(code,KeyCode::Esc|KeyCode::F(12)){self.open=false;}
            return true;
        }
        if self.confirming {
            match code {
                KeyCode::Char('y')=>self.install=self.release.take(),
                KeyCode::Esc=>{self.confirming=false;return true;}
                KeyCode::Char('n')=>self.release=None,
                _=>return true
            }
            self.open=false;
            self.confirming=false;
            return true;
        }
        match code {
            KeyCode::Esc|KeyCode::F(12)=>self.open=false,
            KeyCode::Char('n')=>{self.open=false;self.release=None;}
            KeyCode::Enter if self.release.is_some()=>self.confirming=true,
            KeyCode::Down=>self.scroll=(self.scroll+1).min(self.last),
            KeyCode::Up=>self.scroll=self.scroll.saturating_sub(1),
            KeyCode::PageDown=>self.scroll=(self.scroll+self.page).min(self.last),
            KeyCode::PageUp=>self.scroll=self.scroll.saturating_sub(self.page),
            KeyCode::Home=>self.scroll=0,
            KeyCode::End=>self.scroll=self.last,
            _=>()
        }
        true
    }

    pub fn draw(&mut self,f:&mut Frame){
        if self.pending.is_some(){
            f.render_widget(Paragraph::new("Checking release notes…  ·  Esc close").cyan(), f.area());
            return;
        }
        let current=env!("CARGO_PKG_VERSION");
        let (version,text)=match self.release.as_deref(){
            Some(v)=>(v,self.notes.as_str()),
            None=>(current,section(include_str!("../CHANGELOG.md"),current)),
        };
        let [title,body,action,keys]=Layout::vertical([
            Constraint::Length(1),Constraint::Min(3),Constraint::Length(2),Constraint::Length(2)
        ]).horizontal_margin(1).areas(f.area());
        let heading=if self.release.is_some(){format!("What's new in hfget {version}   ·   Installed {current}")}
            else{format!("What's new in hfget {current}   ·   Installed version")};
        f.render_widget(Line::from(heading).cyan().bold(),title);
        let mut lines=wrap_notes(text,body.width.saturating_sub(2) as usize);
        if lines.is_empty(){
            lines=wrap_notes(&format!("Release notes unavailable.\nhttps://github.com/johlem/hfget/releases/tag/v{version}"),body.width.saturating_sub(2) as usize);
        }
        self.page=usize::from(body.height.saturating_sub(2)).max(1);
        self.last=lines.len().saturating_sub(self.page);
        self.scroll=self.scroll.min(self.last);
        let label=format!(" Release notes   {}–{} / {} ",self.scroll+1,(self.scroll+self.page).min(lines.len()),lines.len());
        let visible:Vec<Line>=lines.into_iter().skip(self.scroll).take(self.page).map(|s|{
            if s.starts_with('#'){Line::from(s.trim_start_matches('#').trim().to_owned()).cyan().bold()}
            else{Line::from(s)}
        }).collect();
        f.render_widget(Paragraph::new(visible).block(panel(&label)),body);
        let (prompt,controls)=if self.confirming{
            (format!("Install hfget {version} and exit?"),"y install · Esc back to notes · n later")
        }else if self.release.is_some(){
            ("Enter continue · n later · Esc close".to_string(),"↑↓ scroll · PgUp/PgDn page · Home/End")
        }else{
            ("Esc close".to_string(),"↑↓ scroll · PgUp/PgDn page · Home/End")
        };
        f.render_widget(Paragraph::new(prompt).yellow().wrap(Wrap{trim:true}),action);
        f.render_widget(Paragraph::new(controls).cyan().wrap(Wrap{trim:true}),keys);
    }
}

pub fn section<'a>(changelog:&'a str,version:&str)->&'a str{
    let header=format!("## {version}");
    let mut start=None;
    let mut offset=0;
    for line in changelog.split_inclusive('\n'){
        if line.starts_with("## "){
            if let Some(i)=start{return changelog[i..offset].trim()}
            if line.trim_end()==header{start=Some(offset+line.len());}
        }
        offset+=line.len();
    }
    start.map(|i|changelog[i..].trim()).unwrap_or("")
}

// Keep terminal control characters out and wrap long URLs without splitting UTF-8 bytes.
fn wrap_notes(text:&str,width:usize)->Vec<String>{
    let width=width.max(1);
    let mut result=Vec::new();
    for raw in text.trim().lines(){
        let mut row=String::new();
        let mut used=0;
        for word in raw.split_whitespace(){
            let clean:String=word.chars().filter(|c|!c.is_control() &&
                !matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')).collect();
            if clean.is_empty(){continue}
            if used>0 && used+1+Line::from(clean.as_str()).width()>width{
                result.push(std::mem::take(&mut row));used=0;
            }
            if used>0{row.push(' ');used+=1;}
            let word_width=Line::from(clean.as_str()).width();
            if word_width<=width {row.push_str(&clean);used+=word_width;continue}
            for c in clean.chars(){
                let mut buf=[0;4];
                let w=Line::from(&*c.encode_utf8(&mut buf)).width();
                if used>0 && used+w>width{result.push(std::mem::take(&mut row));used=0;}
                row.push(c);used+=w;
            }
        }
        result.push(row);
    }
    result
}

#[cfg(test)]
mod tests{
    use super::*;
    fn offered()->Notice {Notice{release:Some("1.2.3".into()),..Notice::default()}}
    #[test]
    fn typing_cannot_accept_or_interrupt(){
        let mut n=offered();
        assert!(!n.key(KeyCode::Char('y')));
        assert!(!n.key(KeyCode::Enter));
        assert!(n.install.is_none());
        assert!(n.key(KeyCode::F(12)));
        assert!(n.open);
        assert!(n.key(KeyCode::Char('y')));
        assert!(n.install.is_none());
        assert!(n.key(KeyCode::Enter));
        assert!(n.install.is_none());
        assert!(n.key(KeyCode::Esc));
        assert!(n.open && !n.confirming);
        n.key(KeyCode::Esc);
        assert!(!n.open && n.install.is_none());
    }
    #[test]
    fn install_only_after_review(){
        let mut n=offered();
        n.key(KeyCode::F(12));
        n.key(KeyCode::Enter);
        n.key(KeyCode::Char('y'));
        assert_eq!(n.install.as_deref(),Some("1.2.3"));
    }
    #[test]
    fn display_notes_before_confirming(){
        use ratatui::{backend::TestBackend, Terminal};
        let mut n=offered();
        n.notes="New feature\n".repeat(25);
        n.key(KeyCode::F(12));
        let mut term=Terminal::new(TestBackend::new(60,14)).unwrap();
        term.draw(|f|n.draw(f)).unwrap();
        let screen=term.backend().to_string();
        assert!(screen.contains("New feature") && !screen.contains("and exit?"));
        n.key(KeyCode::End);
        assert!(n.scroll>0);
        n.key(KeyCode::Enter);
        term.draw(|f|n.draw(f)).unwrap();
        assert!(term.backend().to_string().contains("Install hfget 1.2.3 and exit?"));
        n.key(KeyCode::Char('n'));
        assert!(n.install.is_none() && !n.open && n.banner().is_none());
    }
    #[test]
    fn local_notes_never_offer_installation(){
        let mut n=Notice::default();
        n.key(KeyCode::F(12));
        n.key(KeyCode::Enter);
        n.key(KeyCode::Char('y'));
        assert!(n.open && !n.confirming && n.install.is_none());
        assert!(!section(include_str!("../CHANGELOG.md"),env!("CARGO_PKG_VERSION")).is_empty());
    }
    #[test]
    fn exact_sections_and_plain_text(){
        let log="## 1.0.10\nWrong\n## 1.0.1\nRight\n## 1.0.0\nOlder";
        assert_eq!(section(log,"1.0.1"),"Right");
        assert_eq!(section(log,"2.0.0"),"");
        assert_eq!(wrap_notes("éééé",2),vec!["éé","éé"]);
        assert!(!wrap_notes("test\x1b[31m",50)[0].contains('\x1b'));
    }
    #[test]
    fn unavailable_check_is_silent(){
        let (tx,rx)=mpsc::channel();
        let mut n=Notice{pending:Some(rx),..Notice::default()};
        n.poll();
        assert!(n.pending.is_some());
        drop(tx);
        n.poll();
        assert!(n.banner().is_none() && n.pending.is_none());
    }
}
