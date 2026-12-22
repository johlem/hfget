//! One non-blocking release check per interactive session. No model or token data.
use crate::{settings, standalone, KeyCode};
use std::sync::mpsc::{self, Receiver, TryRecvError};

#[derive(Default)]
pub struct Notice {
    pending: Option<Receiver<Option<String>>>,
    release: Option<String>,
    pub confirming: bool,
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
            let _=tx.send(standalone::check().ok().flatten());
        });
        Self { pending:Some(rx), ..Self::default() }
    }

    pub fn poll(&mut self) {
        if !settings::get().updates {
            *self=Self::default();
            return;
        }
        let Some(rx)=&self.pending else {return};
        match rx.try_recv(){
            Err(TryRecvError::Empty)=>return,
            Ok(release)=>self.release=release,
            Err(TryRecvError::Disconnected)=>()
        }
        self.pending=None;
    }

    pub fn banner(&self)->Option<String>{
        let v=self.release.as_deref()?;
        Some(if self.confirming {
            format!("Install {v} and exit hfget?  y install  ·  Esc later")
        }else{
            format!("Update available: {} → {v}  ·  F12 review",env!("CARGO_PKG_VERSION"))
        })
    }

    pub fn key(&mut self,code:KeyCode)->bool{
        if self.release.is_none(){return false}
        if self.confirming {
            match code {
                KeyCode::Char('y')=>self.install=self.release.take(),
                KeyCode::Esc | KeyCode::Char('n')=>self.release=None,
                _=>return true
            }
            self.confirming=false;
            return true;
        }
        if code==KeyCode::F(12){self.confirming=true;return true}
        false
    }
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
        assert!(n.key(KeyCode::Enter));
        assert!(n.install.is_none());
        assert!(n.key(KeyCode::Esc));
        assert!(n.banner().is_none() && n.install.is_none());
    }
    #[test]
    fn install_only_after_review(){
        let mut n=offered();
        n.key(KeyCode::F(12));
        n.key(KeyCode::Char('y'));
        assert_eq!(n.install.as_deref(),Some("1.2.3"));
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
