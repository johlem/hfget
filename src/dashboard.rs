use super::*;

#[derive(Default)]
pub struct Dashboard {
    pub page:u8,
    pub standalone:bool,
    scroll:u16,
    rows:Vec<String>,
    last:Option<Instant>,
    pending:Option<mpsc::Receiver<Vec<String>>>,
    note:String,
    selected:usize,
    confirm:Option<services::Action>,
    pub execute:Option<services::Action>,
}
impl Dashboard {
    pub fn completed(&mut self, result:Result<String,String>){
        self.note=result.unwrap_or_else(|e|format!("! {e}"));
        self.pending=None;
        self.last=None;
        self.rows.clear();
    }
}
impl App {
    pub fn page(&mut self,n:u8){
        self.dash=Dashboard{page:n,standalone:self.dash.standalone,..Default::default()};
        self.gpu=gpu::Gpu::detect();
    }
    pub fn sample(&mut self){
        let page=self.dash.page;
        if page==0{return}
        if let Some(rx)=&self.dash.pending {
            match rx.try_recv(){
                Ok(rows)=>self.dash.rows=rows,
                Err(mpsc::TryRecvError::Empty)=>return,
                Err(_)=>self.dash.rows=vec!["! Could not read sensors".into()],
            }
            self.dash.pending=None;
        }
        if self.dash.last.is_some_and(|t|t.elapsed()<Duration::from_secs(settings::get().interval)){return}
        self.dash.last=Some(Instant::now());
        self.gpu=gpu::Gpu::detect();
        if matches!(page,5|6|8|11){
            let dest=self.input[1].clone();
            let (tx,rx)=mpsc::channel();
            self.dash.pending=Some(rx);
            std::thread::spawn(move||drop(tx.send(if page==11{services::report(false)}else{resources::report(page,&dest)})));
        }
    }
    pub fn dashboard_key(&mut self,k:KeyCode)->bool{
        if let Some(action)=self.dash.confirm.take(){
            if k==KeyCode::Char('y') {self.dash.execute=Some(action);}
            else {self.dash.note="Action cancelled".into();}
            return true;
        }
        if let KeyCode::F(n @ (1|5..=9|11))=k {self.page(n);return true;}
        if self.dash.page==0{return false}
        match k {
            KeyCode::Esc|KeyCode::Char('q')=>{
                if self.dash.standalone {self.quit=true;} else {self.page(0);}
            }
            KeyCode::Up if self.dash.page==11=>{
                self.dash.selected=self.dash.selected.saturating_sub(1);
                self.dash.scroll=0;
            }
            KeyCode::Down if self.dash.page==11=>{
                self.dash.selected=(self.dash.selected+1).min(services::UNITS.len()-1);
                self.dash.scroll=0;
            }
            KeyCode::Char(c @ ('a'|'u'|'r')) if self.dash.page==11=>{
                let unit=services::UNITS[self.dash.selected];
                if self.dash.rows.iter().any(|r|r.starts_with(unit) && !r.contains("not installed")){
                    self.dash.confirm=services::Action::new(self.dash.selected,c);
                    self.dash.note.clear();
                } else {self.dash.note=format!("{unit} unavailable. Check systemd.");}
            }
            KeyCode::Char('c') if self.dash.page==5=>{
                settings::change('c');
                self.gpu=gpu::Gpu::detect();
                self.dash.last=None;
                self.dash.pending=None;
                self.dash.note="Session mode changed · s save".into();
            }
            KeyCode::Up=>self.dash.scroll=self.dash.scroll.saturating_sub(1),
            KeyCode::Down=>self.dash.scroll=self.dash.scroll.saturating_add(1),
            KeyCode::PageUp=>self.dash.scroll=self.dash.scroll.saturating_sub(10),
            KeyCode::PageDown=>self.dash.scroll=self.dash.scroll.saturating_add(10),
            KeyCode::Char('u') if self.dash.page==9=>{
                settings::change('u');
                self.dash.note="Startup check changed · s save for next launch".into();
            }
            KeyCode::Char(c @ ('m' |'+'|'-'|'r'|'t')) if matches!(self.dash.page,7|9)=>{
                settings::change(c);
                self.gpu=gpu::Gpu::detect();
                self.dash.note="Session changed · s save".into();
            }
            KeyCode::Char('s') if matches!(self.dash.page,5|7|9)=>{
                self.dash.note=match settings::save(){Ok(())=>"Settings saved".into(),Err(e)=>format!("! {e}")};
            }
            _=>()
        }
        true
    }
    pub fn draw_dashboard(&mut self,f:&mut Frame){
        let c=settings::get();
        let light=c.theme=="light";
        let ink=if light{Color::Black}else{Color::White};
        let bg=if light{Color::White}else{Color::Black};
        let accent=if light{Color::Blue}else{Color::Cyan};
        let p=self.dash.page;
        let title=match p {1=>"Help",5=>"Live GPU",6=>"GPU processes",7=>"Model compatibility",8=>"Resource diagnostics",11=>"AI Service Manager",_=>"Settings"};
        let [head,bar,body,status,foot]=Layout::vertical([Constraint::Length(2),Constraint::Length(if p==5{2}else{0}),Constraint::Min(1),Constraint::Length(1),Constraint::Length(1)]).horizontal_margin(1).areas(f.area());
        f.render_widget(Block::default().style(Style::new().fg(ink).bg(bg)),f.area());
        f.render_widget(Line::from(format!(" hfget   /   {title}     ·     refresh {}s",c.interval)).fg(accent).bold(),head);
        if p==5 {
            let g=gpu::Gpu::physical();
            if g.total>0{
                let ratio=g.total.saturating_sub(g.free) as f64/g.total as f64;
                let color=if ratio>0.9{Color::Red}else if ratio>0.75{Color::Yellow}else{Color::Green};
                f.render_widget(Gauge::default().ratio(ratio).gauge_style(Style::new().fg(color).bg(Color::DarkGray))
                    .label(format!("VRAM  {:.0}% used",ratio*100.)),bar);
            }
        }
        let mut rows=match p{
            1=>vec!["Search   Type a name and press F4. Enter opens the selected repository.".into(),
                "Storage  F2 drives · F3 ~/models · F10 model library on home screen.".into(),
                "Files    Space toggles a variant. x clears all. Enter downloads.".into(),
                "Monitor  F5 then c toggles Capacity. F11 opens AI Service Manager.".into(),
                "Transfer Downloads continue while monitoring. Ctrl+C quits hfget.".into(),
                "CLI      hfget --monitor | --gpu | --gpu-processes | --doctor".into()],
            11=>{
                let unit=services::UNITS[self.dash.selected];
                let g=gpu::Gpu::physical();
                let mut lines=vec![format!("Selected: {unit}   ·   system scope"),
                    if g.total>0{format!("Free VRAM now: {}",resources::gib(g.free))}else{"VRAM unavailable".into()},
                    "Stopping or restarting interrupts active requests.".into(),
                    "a start   u stop   r restart   ·   boot settings stay unchanged".into(),String::new()];
                if self.dash.rows.is_empty(){lines.push("Checking systemd…".into());}
                for row in &self.dash.rows {
                    lines.push(if row.starts_with(unit){format!("› {row}")}else{format!("  {row}")});
                }
                lines
            }
            7=>vec![self.gpu.summary(),"Available uses free VRAM. Capacity assumes the card is idle.".into(),
                format!("Hybrid allows {} extra RAM after a 4 GiB safety margin.",resources::gib(self.gpu.ram)),
                "Estimates only. Context, other workloads and runtime overhead matter.".into(),
                "m mode   +/- reserve   s save".into(),String::new()],
            9=>vec![format!("m     Recommendation mode     {}",c.mode),
                format!("+/-   VRAM reserve            {} GiB",resources::gib(self.gpu.reserve).trim_end_matches(" GiB")),
                format!("r     Refresh interval        {} s",c.interval),
                format!("u     Check updates on start  {}",if c.updates{"on"}else{"off"}),
                format!("t     Dashboard theme         {}",c.theme),
                "s     Save preferences".into(),String::new(),settings::path().display().to_string(),
                "HFGET_VRAM_GIB and HFGET_RESERVE_GIB override estimates.".into(),
                "Language: English   ·   Download integrity checks: always on".into()],
            _=>self.dash.rows.clone()
        };
        if p==5 {
            rows.insert(0,format!("Mode: {}   ·   c toggle Capacity / Available   ·   s save",c.mode));
            rows.insert(1,services::capacity());
            if c.mode=="capacity"{rows.insert(2,"Planning only: assumes an idle GPU. Running services are unchanged.".into());}
        }
        if p==7 {
            let count=rows.len();
            for item in &self.items{
                let tag=self.gpu.tag(item);
                if !tag.is_empty(){rows.push(format!("{tag:<12} {:>10}   {}",resources::gib(item.size),item.label));}
            }
            if rows.len()==count{rows.push("Open a GGUF repository with F4, then press F7 to compare variants.".into());}
        }
        if rows.is_empty(){rows.push("Reading system counters…".into());}
        self.dash.scroll=self.dash.scroll.min(rows.len().saturating_sub(body.height as usize).min(u16::MAX as usize) as u16);
        let lines:Vec<Line>=rows.into_iter().map(|s|{
            let color=if s.starts_with('!'){Color::LightRed}else if s.starts_with("Suggested"){Color::Green}else if s.starts_with("Hybrid"){accent}else{ink};
            Line::from(s).fg(color)
        }).collect();
        f.render_widget(Paragraph::new(lines).scroll((self.dash.scroll,0)),body);
        if let Some(action)=self.dash.confirm {
            f.render_widget(Line::from(format!("Confirm {}?   y yes · Esc cancel",action.label())).yellow().bold(),status);
        }else{
            f.render_widget(Line::from(self.dash.note.as_str()).fg(accent),status);
        }
        f.render_widget(Line::from(if p==11 {"↑↓ service · PgUp/PgDn scroll · a start · u stop · r restart · Esc back"}else{"F5 GPU · F6 PIDs · F7 models · F8 doctor · F9 settings · F11 services · Esc back"}).fg(accent),foot);
    }
}
