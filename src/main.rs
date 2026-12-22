mod notice;
mod standalone;
mod services;
mod history;
mod library;
mod dashboard;
mod settings;
mod resources;
mod gpu;
mod cli;
mod disk;
mod download;
mod hf;

use disk::human;
use download::{Job, Phase};
use ratatui::crossterm::event::{
    self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers,
};
use ratatui::crossterm::execute;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Gauge, List, ListItem, ListState, Paragraph, Wrap};
use ratatui::{DefaultTerminal, Frame};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

const HELP: &str = "hfget — Download Hugging Face models to a drive of your choice

Usage: hfget [URL] [DESTINATION]
  hfget --list REPO [MAX_GB]     List group sizes without downloading weights
  hfget --verify DIRECTORY       Verify files offline against the local manifest
  hfget --disks                  List external drives and available space
  hfget --clear-history           Forget the last successful destination
  F10 on the home screen         Manage downloaded models and trash
  hfget --service-manager         Open AI Service Manager (F11)
  hfget --services                Show supported system services
  hfget --loaded                  Inspect models in running services
  hfget --unload SERVICE          Confirm stopping a system service
  hfget --reload SERVICE          Confirm restarting a system service
  hfget --diagnose-vram           Diagnose VRAM use and inspect services
  hfget --capacity                Compare idle and available GPU budgets
  hfget --monitor                 Live AMD GPU dashboard (F5)
  hfget --gpu-processes           List GPU clients and AI processes (F6)
  hfget --doctor                  Check VRAM, RAM, swap and storage (F8)
  hfget --gpu                     Show VRAM and estimated model budget
  hfget --search QUERY            Search GGUF models interactively (F4)
  hfget --check-update           Check for a stable release without installing
  hfget --update [SOURCE]         Update this installation (SOURCE is Nix-only)
  hfget --version
  HFGET_DIR sets the default destination. Press F3 for ~/models.

  hfget
  hfget https://huggingface.co/unsloth/Qwen4-35B-A3B-GGUF {drive}
  hfget unsloth/Qwen4-35B-A3B-GGUF:UD-Q6_K_XL ~/models

Files are saved in DESTINATION/<repository-name>/.
HF_TOKEN: read token for private or gated models.";

fn help() -> String {
    let path = disk::example_destination();
    let quoted = if path == "~/models" { path } else {
        format!("'{}'", path.replace("'", "'\\''"))
    };
    HELP.replace("{drive}", &quoted)
}

const ACCENT: Color = Color::Cyan;

enum Screen {
    Form,
    Searching(mpsc::Receiver<Result<Vec<String>, String>>),
    Results,
    Loading(mpsc::Receiver<Result<hf::Repo, String>>),
    Select,
    Run,
}

struct App {
    notice:notice::Notice,
    library: library::Library,
    example: String,
    dash: dashboard::Dashboard,
    gpu: gpu::Gpu,
    results: Vec<String>,
    query: String,
    choices: ListState,
    client: hf::Client,
    screen: Screen,
    input: [String; 2],
    cursor: [usize; 2],
    field: usize,
    disk_choice: usize,
    error: String,
    repo: Option<hf::Repo>,
    items: Vec<hf::Item>,
    list: ListState,
    dir: PathBuf,
    disk: Option<disk::Info>,
    need: u64,
    job: Option<Arc<Job>>,
    speed: VecDeque<(Instant, u64)>,
    quit: bool,
}

fn main() -> std::io::Result<()> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!("{}", help());
        return Ok(());
    }
    let manager=args.len()==1 && args[0]=="--service-manager";
    let monitor=manager || (args.len()==1 && args[0]=="--monitor");
    if monitor {args.clear();}
    let search = args.first().is_some_and(|s| s == "--search");
    if search { args = vec![args[1..].join(" ")]; }
    if !search && args.first().is_some_and(|s| s.starts_with("--")) {
        if let Err(e) = cli::run(&args) {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    if args.len() > 2 || args.iter().any(|a| a.starts_with('-')) {
        eprintln!("{}", help());
        std::process::exit(2);
    }
    let input = [args.first().cloned().unwrap_or_default(), args.get(1).cloned().unwrap_or_else(history::default_dir)];
    let mut app = App {
        notice:notice::Notice::start(!monitor),
        library: library::Library::default(),
        example: disk::example_destination(),
        dash: dashboard::Dashboard::default(),
        gpu: gpu::Gpu::detect(),
        query: String::new(),
        choices: ListState::default(),
        results: vec![],
        client: hf::Client::from_env(),
        screen: Screen::Form,
        cursor: [input[0].chars().count(), input[1].chars().count()],
        field: usize::from(!input[0].is_empty()),
        input,
        disk_choice: 0,
        error: String::new(),
        repo: None,
        items: vec![],
        list: ListState::default(),
        dir: PathBuf::new(),
        disk: None,
        need: 0,
        job: None,
        speed: VecDeque::new(),
        quit: false,
    };
    if monitor {app.page(if manager{11}else{5}); app.dash.standalone=true;}
    if search { app.search(); }
    let mut term = ratatui::init();
    let _ = execute!(std::io::stdout(), EnableBracketedPaste);
    let r = app.run(&mut term);
    let _ = execute!(std::io::stdout(), DisableBracketedPaste);
    ratatui::restore();
    r?;
    if let Some(v)=app.notice.install.as_deref(){
        if let Err(e)=cli::install(None,Some(v)){
            eprintln!("{e}");
            std::process::exit(1);
        }
        println!("Run hfget again to continue.");
        return Ok(());
    }
    std::process::exit(app.summary());
}

impl App {
    fn run(&mut self, term: &mut DefaultTerminal) -> std::io::Result<()> {
        while !self.quit {
            if let Some(action)=self.dash.execute.take(){
                let _ = execute!(std::io::stdout(), DisableBracketedPaste);
                ratatui::restore();
                println!("hfget: {}",action.label());
                let result=action.run();
                *term=ratatui::init();
                let _ = execute!(std::io::stdout(), EnableBracketedPaste);
                self.dash.completed(result);
            }
            self.notice.poll();
            self.tick();
            self.sample();
            term.draw(|f| self.draw(f))?;
            if event::poll(Duration::from_millis(150))? {
                match event::read()? {
                    Event::Key(k) if k.kind != KeyEventKind::Release => self.key(k),
                    Event::Paste(s) if !self.notice.confirming && !self.library.active && self.dash.page==0 && matches!(self.screen, Screen::Form) => {
                        s.trim().chars().filter(|c| !c.is_control()).for_each(|c| self.insert(c))
                    }
                    _ => {}
                }
            }
        }
        // Laisse au téléchargement le temps de s'arrêter proprement.
        if let Some(j) = &self.job {
            j.cancel.store(true, Ordering::Relaxed);
            let t = Instant::now();
            while !j.finished.load(Ordering::Acquire) && t.elapsed() < Duration::from_secs(15) {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        Ok(())
    }

    /// Bilan affiché dans le terminal après la fermeture ; renvoie le code de sortie.
    fn summary(&self) -> i32 {
        let Some(j) = &self.job else { return 0 };
        let files = j.files.lock().unwrap();
        let ok = files.iter().filter(|f| matches!(f.phase, Phase::Done(_))).count();
        println!("{} : {ok}/{} files completed in {}", j.repo, files.len(), j.dir.display());
        for f in files.iter() {
            if let Phase::Failed(e) = &f.phase {
                println!("  FAILED {} : {e}", f.file.path);
            }
        }
        if ok < files.len() {
            println!("To resume, run this command and select the same files:");
            println!("  hfget '{}' '{}'", self.input[0].trim(), self.input[1].trim());
            return 1;
        }
        println!("Verify later: cd '{}' && sha256sum -c SHA256SUMS", j.dir.display());
        0
    }

    fn search(&mut self) {
        self.query = self.input[0].trim().to_owned();
        if self.query.is_empty() {
            self.field = 0;
            self.error = "Type a model name, then press F4.".into();
            return;
        }
        self.error.clear();
        let q = self.query.clone();
        let c = self.client.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || drop(tx.send(c.search(&q))));
        self.screen = Screen::Searching(rx);
    }

    fn tick(&mut self) {
        if let Screen::Searching(rx) = &self.screen {
            match rx.try_recv() {
                Ok(Ok(rows)) => {
                    self.results = rows;
                    self.choices = ListState::default().with_selected(Some(0));
                    self.screen = Screen::Results;
                }
                Err(mpsc::TryRecvError::Empty) => (),
                e => {
                    self.error = match e { Ok(Err(msg)) => msg, _ => "Search interrupted".into() };
                    self.screen = Screen::Form;
                    self.field = 0;
                }
            }
        }
        if let Screen::Loading(rx) = &self.screen {
            match rx.try_recv() {
                Ok(Ok(repo)) => {
                    self.items = hf::group(&repo);
                    self.gpu = gpu::Gpu::detect();
                    let gpu = &self.gpu;
                    self.items.sort_by_key(|i| (gpu.tag(i) != "Suggested", std::cmp::Reverse(
                        if gpu.tag(i) == "Suggested" { i.size } else { 0 })));
                    let first = self.items.iter().position(|i| i.on && i.size > 50_000_000).unwrap_or(0);
                    self.list = ListState::default().with_selected(Some(first));
                    self.repo = Some(repo);
                    self.screen = Screen::Select;
                    self.refresh();
                }
                Ok(Err(e)) => {
                    self.error = e;
                    self.screen = Screen::Form;
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(_) => {
                    self.error = "Internal error reading repository".into();
                    self.screen = Screen::Form;
                }
            }
        }
        if let Some(j) = &self.job {
            self.speed.push_back((Instant::now(), *j.net.lock().unwrap()));
            while self.speed.len() > 2 && self.speed[0].0.elapsed() > Duration::from_secs(8) {
                self.speed.pop_front();
            }
        }
    }

    fn insert(&mut self, c: char) {
        let i = self.field;
        let at = byte(&self.input[i], self.cursor[i]);
        self.input[i].insert(at, c);
        self.cursor[i] += 1;
        self.error.clear();
    }

    fn can_offer_update(&self)->bool{
        !self.library.active && self.dash.page==0 && self.job.is_none() &&
            matches!(self.screen,Screen::Form|Screen::Results|Screen::Select)
    }

    fn key(&mut self, k: KeyEvent) {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && k.code == KeyCode::Char('c') {
            self.quit = true;
            return;
        }
        if self.can_offer_update() && self.notice.key(k.code){
            if self.notice.install.is_some(){self.quit=true;}
            return;
        }
        if self.library_key(k.code){return;}
        if self.dashboard_key(k.code){return;}
        match self.screen {
            Screen::Form => self.key_form(k.code, ctrl),
            Screen::Results => {
                let at = self.choices.selected().unwrap_or(0);
                match k.code {
                    KeyCode::Up => self.choices.select(Some(at.saturating_sub(1))),
                    KeyCode::Down => self.choices.select(Some((at+1).min(self.results.len()-1))),
                    KeyCode::Esc => { self.screen = Screen::Form; self.field = 0; }
                    KeyCode::Enter => {
                        self.input[0] = self.results[at].clone();
                        if self.input[1].trim().is_empty() { self.input[1] = "~/models".into(); }
                        self.cursor = [self.input[0].chars().count(), self.input[1].chars().count()];
                        self.screen = Screen::Form;
                        self.submit();
                    }
                    _ => {}
                }
            }
            Screen::Searching(_) | Screen::Loading(_) => {
                if k.code == KeyCode::Esc {
                    self.screen = Screen::Form;
                }
            }
            Screen::Select => self.key_select(k.code),
            Screen::Run => {
                let done = self.job.as_ref().is_some_and(|j| j.finished.load(Ordering::Acquire));
                match k.code {
                    KeyCode::Char('q') => self.quit = true,
                    KeyCode::Char('v' | 'r') if done => self.start(),
                    KeyCode::Char('n') if done => {
                        self.job = None;
                        self.input[0].clear();
                        self.cursor[0] = 0;
                        self.field = 0;
                        self.screen = Screen::Form;
                    }
                    _ => {}
                }
            }
        }
    }

    fn key_form(&mut self, code: KeyCode, ctrl: bool) {
        let i = self.field;
        let n = self.input[i].chars().count();
        match code {
            KeyCode::Esc => self.quit = true,
            KeyCode::Tab | KeyCode::BackTab | KeyCode::Up | KeyCode::Down => self.field = 1 - i,
            KeyCode::Left => self.cursor[i] = self.cursor[i].saturating_sub(1),
            KeyCode::Right => self.cursor[i] = (self.cursor[i] + 1).min(n),
            KeyCode::Home => self.cursor[i] = 0,
            KeyCode::End => self.cursor[i] = n,
            KeyCode::Char('u') if ctrl => {
                self.input[i].clear();
                self.cursor[i] = 0;
            }
            KeyCode::Char(c) if !ctrl => self.insert(c),
            KeyCode::Backspace if self.cursor[i] > 0 => {
                self.cursor[i] -= 1;
                let at = byte(&self.input[i], self.cursor[i]);
                self.input[i].remove(at);
            }
            KeyCode::Delete if self.cursor[i] < n => {
                let at = byte(&self.input[i], self.cursor[i]);
                self.input[i].remove(at);
            }
            KeyCode::F(4) => self.search(),
            KeyCode::Enter if i == 0 && !self.input[0].contains('/') => self.search(),
            KeyCode::F(3) => {
                self.input[1] = "~/models".into();
                self.cursor[1] = self.input[1].chars().count();
                self.field = 1;
            }
            KeyCode::F(2) => {
                self.example = disk::example_destination();
                let disks = disk::external_disks();
                if disks.is_empty() {
                    self.error = "No external drives mounted under /media, /run/media or /mnt".into();
                } else {
                    let d = disks[self.disk_choice % disks.len()].join("llm");
                    self.disk_choice += 1;
                    self.input[1] = d.display().to_string();
                    self.cursor[1] = self.input[1].chars().count();
                    self.field = 1;
                    self.error.clear();
                }
            }
            KeyCode::Enter if i == 0 && self.input[1].is_empty() => match hf::parse_url(&self.input[0]) {
                Ok(_) => self.field = 1,
                Err(e) => self.error = e,
            },
            KeyCode::Enter => self.submit(),
            _ => {}
        }
    }

    fn submit(&mut self) {
        let target = match hf::parse_url(&self.input[0]) {
            Ok(t) => t,
            Err(e) => {
                self.field = 0;
                self.error = e;
                return;
            }
        };
        let dir = disk::expand(&self.input[1]).map(|d| d.join(target.repo.split('/').next_back().unwrap()));
        match dir.and_then(|d| disk::inspect(&d).map(|i| (d, i))) {
            Ok((d, i)) => (self.dir, self.disk) = (d, Some(i)),
            Err(e) => {
                self.field = 1;
                self.error = e;
                return;
            }
        }
        self.error.clear();
        let (tx, rx) = mpsc::channel();
        let c = self.client.clone();
        std::thread::spawn(move || drop(tx.send(c.list(target))));
        self.screen = Screen::Loading(rx);
    }

    fn selected(&self) -> Vec<hf::RemoteFile> {
        let Some(repo) = &self.repo else { return vec![] };
        self.items.iter().filter(|i| i.on).flat_map(|i| &i.files).map(|&f| repo.files[f].clone()).collect()
    }

    /// Recalcule la place nécessaire et les blocages éventuels.
    fn refresh(&mut self) {
        let files = self.selected();
        self.need = download::needed(&self.dir, &files);
        let biggest = files.iter().map(|f| f.size).max().unwrap_or(0);
        self.error = match disk::inspect(&self.dir) {
            Ok(i) => {
                let r = disk::check(&i, self.need, biggest);
                self.disk = Some(i);
                r.err().unwrap_or_default()
            }
            Err(e) => e,
        };
    }

    fn key_select(&mut self, code: KeyCode) {
        let last = self.items.len() - 1;
        let at = self.list.selected().unwrap_or(0).min(last);
        let go = match code {
            KeyCode::Up | KeyCode::Char('k') => at.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => (at + 1).min(last),
            KeyCode::PageUp => at.saturating_sub(10),
            KeyCode::PageDown => (at + 10).min(last),
            KeyCode::Home => 0,
            KeyCode::End => last,
            KeyCode::F(4) if !self.results.is_empty() => {
                self.input[0] = self.query.clone();
                self.cursor[0] = self.query.chars().count();
                self.error.clear();
                self.screen = Screen::Results;
                return;
            }
            KeyCode::Char('x') => {
                for item in &mut self.items { item.on = false; }
                self.refresh();
                at
            }
            KeyCode::Char(' ') => {
                self.items[at].on ^= true;
                self.refresh();
                at
            }
            KeyCode::Esc => {
                self.error.clear();
                self.screen = Screen::Form;
                return;
            }
            KeyCode::Char('q') => {
                self.quit = true;
                return;
            }
            KeyCode::Enter => {
                self.refresh();
                if self.selected().is_empty() {
                    self.error = "Press Space to select at least one item".into();
                } else if self.error.is_empty() {
                    self.start();
                }
                return;
            }
            _ => at,
        };
        self.list.select(Some(go));
    }

    fn start(&mut self) {
        let Some(repo) = &self.repo else { return };
        let job = Arc::new(Job::new(
            self.client.clone(),
            repo.target.repo.clone(),
            repo.commit.clone(),
            self.dir.clone(),
            self.selected(),
        ));
        let j = job.clone();
        std::thread::spawn(move || j.run());
        self.job = Some(job);
        self.speed.clear();
        self.screen = Screen::Run;
    }

    // ---------- affichage ----------

    fn draw(&mut self, f: &mut Frame) {
        if self.library.active{return self.library.draw(f);}
        if self.dash.page!=0{return self.draw_dashboard(f);}
        let [head, body, msg, foot] = Layout::vertical([
            Constraint::Length(2),
            Constraint::Min(3),
            Constraint::Length(2),
            Constraint::Length(2),
        ])
        .horizontal_margin(1)
        .areas(f.area());

        let step = match self.screen {
            Screen::Form | Screen::Searching(_) | Screen::Results | Screen::Loading(_) => 0,
            Screen::Select => 1,
            Screen::Run => 2,
        };
        let mut title = vec![Span::styled(" hfget ", Style::new().fg(Color::Black).bg(ACCENT).bold()), "  ".into()];
        for (i, s) in ["1 Search & destination", "2 Select", "3 Download"].iter().enumerate() {
            let st = if i == step { Style::new().fg(ACCENT).bold() } else { Style::new().fg(Color::DarkGray) };
            title.push(Span::styled(*s, st));
            if i < 2 {
                title.push("  ›  ".dark_gray());
            }
        }
        f.render_widget(Line::from(title), head);
        if self.can_offer_update() && head.height>=2 {
            if let Some(text)=self.notice.banner(){
                f.render_widget(Line::from(text).yellow().bold(),Rect::new(head.x,head.y+1,head.width,1));
            }
        }

        let keys = match self.screen {
            Screen::Form => {
                self.draw_form(f, body);
                "F4 search · Enter confirm · Tab switch · F2 drive · F3 ~/models · Ctrl+U clear"
            }
            Screen::Results => {
                let title = format!(" GGUF · {} · {} repositories ", self.query, self.results.len());
                let rows = self.results.iter().map(|s| ListItem::new(s.as_str()));
                let list = List::new(rows).block(panel(&title)).highlight_symbol("› ")
                    .highlight_style(Style::new().fg(Color::Black).bg(ACCENT));
                f.render_stateful_widget(list, body, &mut self.choices);
                "↑↓ select · Enter view variants · Esc edit search"
            }
            Screen::Searching(_) | Screen::Loading(_) => {
                self.draw_form(f, body);
                "Esc cancel"
            }
            Screen::Select => {
                self.draw_select(f, body);
                "Space toggle · x clear all · Enter download · F4 results · Esc back"
            }
            Screen::Run => self.draw_run(f, body),
        };

        let text = if matches!(self.screen, Screen::Searching(_)) {
            Line::from("Searching Hugging Face for GGUF models…").yellow()
        } else if matches!(self.screen, Screen::Results) {
            Line::from(self.gpu.summary()).cyan()
        } else if matches!(self.screen, Screen::Loading(_)) {
            Line::from("Loading files from Hugging Face…").yellow()
        } else if matches!(self.screen, Screen::Run) {
            Line::from(self.job.as_ref().map(|j| j.log.lock().unwrap().clone()).unwrap_or_default()).yellow()
        } else {
            Line::from(self.error.as_str()).light_red()
        };
        f.render_widget(Paragraph::new(text).wrap(Wrap { trim: true }), msg);
        let credit = Line::from("F1 help · F5 GPU · F8 doctor · F9 settings · F10 library · F11 services").dark_gray();
        let keys=if self.notice.confirming {"y install and exit · Esc later"}else{keys};
        f.render_widget(Paragraph::new(vec![Line::from(keys).fg(ACCENT), credit]), foot);
    }

    fn draw_form(&self, f: &mut Frame, area: Rect) {
        let [a, b, help] =
            Layout::vertical([Constraint::Length(3), Constraint::Length(3), Constraint::Min(0)]).areas(area);
        for (i, (r, name)) in [(a, " GGUF search (F4) or model URL "), (b, " Destination folder ")].into_iter().enumerate() {
            let active = self.field == i && matches!(self.screen, Screen::Form);
            let block = panel(name).border_style(Style::new().fg(if active { ACCENT } else { Color::DarkGray }));
            let w = r.width.saturating_sub(3) as usize;
            let skip = self.cursor[i].saturating_sub(w);
            let shown: String = self.input[i].chars().skip(skip).take(w).collect();
            f.render_widget(Paragraph::new(shown).block(block), r);
            if active {
                f.set_cursor_position((r.x + 1 + (self.cursor[i] - skip) as u16, r.y + 1));
            }
        }
        let token = if self.client.has_token() { "HF_TOKEN detected" } else { "No token (public models only)" };
        let text = vec![
            Line::from(""),
            Line::from(self.gpu.summary()).cyan(),
            Line::from("Type a name (e.g. Qwen3) and press F4. F10 manages models and history.").bold(),
            Line::from("  https://huggingface.co/unsloth/Qwen4-35B-A3B-GGUF"),
            Line::from("  https://huggingface.co/unsloth/Qwen4-35B-A3B-GGUF/tree/main/UD-Q6_K_XL"),
            Line::from("Example destinations").bold(),
            Line::from(if self.example == "~/models" { "  ~/models".to_owned() } else { format!("  {}     ~/models", self.example) }),
            Line::from(""),
            Line::from("A subfolder named after the repository is created automatically.").dark_gray(),
            Line::from(format!("Access: {token}")).dark_gray(),
        ];
        f.render_widget(Paragraph::new(text), help);
    }

    fn draw_select(&mut self, f: &mut Frame, area: Rect) {
        let [list, info] = Layout::vertical([Constraint::Min(4), Constraint::Length(6)]).areas(area);
        let repo = self.repo.as_ref().unwrap();
        let rows = self.items.iter().map(|i| {
            let (mark, st) = if i.on { ("[x] ", Style::new().fg(Color::Green)) } else { ("[ ] ", Style::new()) };
            let n = if i.files.len() > 1 { format!("  {} files", i.files.len()) } else { String::new() };
            ListItem::new(Line::from(vec![
                Span::styled(mark, st),
                Span::styled(format!("{:<10}", self.gpu.tag(i)), Style::new().fg(match self.gpu.tag(i) {
                    "Suggested" => Color::Green, "Hybrid" => ACCENT, "Tight" => Color::Yellow,
                    "Too large" | "Incomplete" => Color::LightRed, _ => Color::DarkGray,
                })),
                Span::styled(format!("{:>10}", human(i.size)), Style::new().fg(Color::Yellow)),
                Span::styled(format!("  {}", i.label), st),
                Span::from(n).dark_gray(),
            ]))
        });
        let title = format!(" {} · {} ", repo.target.repo, &repo.commit[..7]);
        let w = List::new(rows)
            .block(panel(&title))
            .highlight_symbol("› ")
            .highlight_style(Style::new().add_modifier(Modifier::BOLD | Modifier::REVERSED));
        f.render_stateful_widget(w, list, &mut self.list);

        let total: u64 = self.items.iter().filter(|i| i.on).map(|i| i.size).sum();
        let mut lines = vec![
            Line::from(self.gpu.summary()).cyan(),
            Line::from(vec!["Folder    ".dark_gray(), self.dir.display().to_string().into()]),
            Line::from(vec![
                "Selected  ".dark_gray(),
                human(total).yellow().bold(),
                format!("   left to download: {}", human(self.need)).into(),
            ]),
        ];
        if let Some(d) = &self.disk {
            let c = if d.free >= self.need { Color::Green } else { Color::Red };
            lines.push(Line::from(vec![
                "Drive     ".dark_gray(),
                format!("{} ({})   free: ", d.mount.display(), d.fs).into(),
                human(d.free).fg(c).bold(),
            ]));
        }
        f.render_widget(Paragraph::new(lines).block(panel(" Summary ")), info);
    }

    fn draw_run(&self, f: &mut Frame, area: Rect) -> &'static str {
        let j = self.job.as_ref().unwrap();
        let finished = j.finished.load(Ordering::Acquire);
        let files = j.files.lock().unwrap();
        let [g, stats, list] =
            Layout::vertical([Constraint::Length(3), Constraint::Length(2), Constraint::Min(3)]).areas(area);

        let total: u64 = files.iter().map(|x| x.file.size).sum();
        let done: u64 = files.iter().map(|x| x.done.min(x.file.size)).sum();
        let ratio = if total == 0 { 1.0 } else { done as f64 / total as f64 };
        let failed = files.iter().filter(|x| matches!(x.phase, Phase::Failed(_))).count();
        let color = if !finished { ACCENT } else if failed > 0 { Color::Red } else { Color::Green };
        f.render_widget(
            Gauge::default()
                .block(panel(&format!(" {} ", j.repo)))
                .gauge_style(Style::new().fg(color).bg(Color::Black))
                .ratio(ratio.clamp(0.0, 1.0))
                .label(format!("{:.1} %   {} / {}", (ratio * 1000.0).floor() / 10.0, human(done), human(total))),
            g,
        );

        let checking = files.iter().any(|x| x.phase == Phase::Checking);
        let rate = match (self.speed.front(), self.speed.back()) {
            (Some(a), Some(b)) if b.0 > a.0 => b.1.saturating_sub(a.1) as f64 / (b.0 - a.0).as_secs_f64(),
            _ => 0.0,
        };
        let line = if finished && failed > 0 {
            Line::from(format!("{failed} file(s) failed. Press r to retry")).light_red().bold()
        } else if finished {
            Line::from("Download verified. You can unmount the drive after quitting.").green().bold()
        } else if checking {
            Line::from("Reading files and computing SHA-256…").yellow()
        } else {
            let eta = if rate > 1000.0 { clock((total - done) as f64 / rate) } else { "…".into() };
            Line::from(format!("{}/s   time left: {eta}", human(rate as u64)))
        };
        f.render_widget(line, stats);

        let current = files.iter().position(|x| matches!(x.phase, Phase::Downloading | Phase::Checking));
        let rows = files.iter().map(|x| {
            let pct = || if x.file.size == 0 { 100 } else { x.done * 100 / x.file.size };
            let (s, c) = match &x.phase {
                Phase::Waiting => ("queued".to_string(), Color::DarkGray),
                Phase::Downloading => (format!("↓ {} %", pct()), ACCENT),
                Phase::Checking => (format!("verifying {}%", pct()), Color::Yellow),
                Phase::Done(true) => ("✓ SHA-256 verified".into(), Color::Green),
                Phase::Done(false) => ("✓ size verified".into(), Color::Green),
                Phase::Failed(e) => (format!("✗ {e}"), Color::LightRed),
            };
            ListItem::new(vec![
                Line::from(vec![x.file.path.clone().into(), format!("  {}", human(x.file.size)).dark_gray()]),
                Line::from(format!("  {s}")).fg(c),
            ])
        });
        let mut st = ListState::default().with_selected(current);
        f.render_stateful_widget(List::new(rows).block(panel(" Files ")), list, &mut st);

        match (finished, failed) {
            (false, _) => "q stop (select the same files later to resume)",
            (true, 0) => "v verify again · n new model · q quit",
            (true, _) => "r retry · n new model · q quit",
        }
    }
}

fn panel(title: &str) -> Block<'_> {
    Block::bordered().border_type(BorderType::Rounded).border_style(Style::new().fg(Color::DarkGray)).title(title)
}

fn byte(s: &str, chars: usize) -> usize {
    s.char_indices().nth(chars).map_or(s.len(), |(i, _)| i)
}

fn clock(s: f64) -> String {
    let s = s as u64;
    if s >= 3600 { format!("{} h {:02}", s / 3600, s % 3600 / 60) } else { format!("{} min {:02}", s / 60, s % 60) }
}
