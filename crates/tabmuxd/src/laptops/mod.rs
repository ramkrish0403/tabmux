//! The user's other laptops. Finds them, connects to those that allow it, and passes on
//! what the window wants there. See
//! `docs/superpowers/specs/2026-12-23-laptops-design.md`.
mod link;
mod requests;
mod terminal;

use crate::manager::SessionManager;
use crate::phone::messages::{FromDevice, Workspace};
use crate::phone::{Network, Other, Phone};
use link::{Clock, FromLaptop, Link, NoAnswer};
pub use requests::Errand;
use requests::{Answer, Question};
use std::collections::HashMap;
use std::sync::{Arc, MutexGuard};
use std::time::Duration;
use tabmux_protocol::{
    far_id, split_far_id, DetectedAgent, LaptopDto, LaptopStatus, StaysAwake, TabDto, WorkspaceDto,
};
use terminal::Terminal;
use tokio::sync::{mpsc, watch, Mutex, Notify};
use tokio::task::AbortHandle;

/// Most computers that do not know this one do not run tabmux at all.
const PAUSE_FOR_STRANGERS: Duration = Duration::from_secs(20);
const LONGEST_PAUSE: Duration = Duration::from_secs(5);

pub struct Laptops {
    manager: Arc<Mutex<SessionManager>>,
    phone: Arc<Phone>,
    /// Never held while waiting for anything.
    all: std::sync::Mutex<Vec<Laptop>>,
    on_screen: watch::Receiver<Option<String>>,
}

struct Laptop {
    other: Other,
    port: u16,
    /// None if it may not even run tabmux.
    status: Option<LaptopStatus>,
    code: Option<String>,
    /// The token for it, if it allowed this one.
    key: Option<String>,
    /// The user wants to be allowed there.
    asking: bool,
    /// Its version can show its files here.
    shows_files: bool,
    /// Its version can pin and move tabs.
    arranges_tabs: bool,
    /// It has no window.
    server: bool,
    /// While it is connected, if its version can be asked for it.
    stays_awake: Option<StaysAwake>,
    /// Stay listed while it sleeps.
    workspaces: Vec<Workspace>,
    /// While it is connected.
    questions: Option<mpsc::UnboundedSender<Question>>,
    /// The terminals that a window shows or has shown, by their ID there.
    terminals: HashMap<String, Terminal>,
    /// A tab that is selected here only because the one before was closed.
    moved_to: Option<String>,
    /// Something else is wanted from the connection now.
    wake: Arc<Notify>,
    task: Option<AbortHandle>,
}

impl Laptop {
    fn dto(&self) -> Option<LaptopDto> {
        let workspaces = self.workspaces.iter().map(|ws| WorkspaceDto {
            id: far_id(&self.other.id, &ws.id),
            folder: ws.folder.clone(),
            browser_profile_id: None,
            name: ws.name.clone(),
            active_tab_id: ws
                .active_tab_id
                .as_ref()
                .map(|id| far_id(&self.other.id, id)),
            tabs: ws.tabs.iter().map(|tab| self.tab(tab)).collect(),
        });
        Some(LaptopDto {
            id: self.other.id.clone(),
            name: self.name(),
            status: self.status?,
            code: self.code.clone(),
            workspaces: workspaces.collect(),
            shows_files: self.shows_files,
            arranges_tabs: self.arranges_tabs,
            server: self.server,
            stays_awake: self.stays_awake,
        })
    }

    fn tab(&self, tab: &crate::phone::messages::Tab) -> TabDto {
        let shown = self.terminals.get(&tab.id);
        let size = shown.and_then(|t| t.shown);
        let elsewhere = shown.is_some_and(Terminal::is_sized_elsewhere);
        TabDto {
            id: far_id(&self.other.id, &tab.id),
            name: tab.name.clone(),
            cwd: tab.cwd.clone().unwrap_or_default(),
            kind: tab.kind,
            file_path: tab.file_path.clone(),
            exited_code: tab.exited_code.or(tab.ended.then_some(0)),
            agent: tab.agent.clone().map(|tool| DetectedAgent {
                tool,
                session_id: None,
            }),
            attention: tab.attention.clone(),
            working: tab.working,
            doing: tab.doing.clone(),
            size,
            on_phone: elsewhere,
            on_laptop: elsewhere,
            pinned: tab.pinned,
            ..TabDto::default()
        }
    }

    fn name(&self) -> String {
        self.other.short_name().into()
    }

    fn stop(&mut self) {
        self.hang_up();
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }

    /// The connection is gone. Whoever waits for an answer hears so.
    fn hang_up(&mut self) {
        self.questions = None;
        self.stays_awake = None;
        for terminal in self.terminals.values_mut() {
            terminal.hang_up();
        }
    }
}

/// What the connection to a laptop is for at the moment.
struct Goal {
    other: Other,
    port: u16,
    key: Option<String>,
    asking: bool,
}

impl Laptops {
    pub async fn start(manager: Arc<Mutex<SessionManager>>, phone: Arc<Phone>) -> Arc<Self> {
        let on_screen = manager.lock().await.far_tab_on_screen();
        let laptops = Arc::new(Self {
            manager,
            phone,
            all: Default::default(),
            on_screen,
        });
        tokio::spawn(Arc::clone(&laptops).follow_network());
        tokio::spawn(Arc::clone(&laptops).follow_screen());
        laptops
    }

    fn all(&self) -> MutexGuard<'_, Vec<Laptop>> {
        self.all.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Does something with one laptop, if it is still there.
    fn with<T>(&self, id: &str, work: impl FnOnce(&mut Laptop) -> T) -> Option<T> {
        self.all().iter_mut().find(|l| l.other.id == id).map(work)
    }

    /// Shows the current state in the interface.
    async fn publish(&self) {
        let mut manager = self.manager.lock().await;
        let state = self.all().iter().filter_map(Laptop::dto).collect();
        let moved_to = manager.set_laptops(state);
        if let Some((laptop, tab)) = moved_to.as_deref().and_then(split_far_id) {
            self.with(laptop, |l| l.moved_to = Some(tab.into()));
        }
    }

    async fn set_status(&self, id: &str, status: Option<LaptopStatus>) {
        self.with(id, |l| {
            l.status = status;
            l.code = None;
            l.terminals.values_mut().for_each(Terminal::forget_keys);
            if status.is_none() || status == Some(LaptopStatus::Found) {
                l.workspaces.clear();
                l.terminals.clear();
            }
        });
        self.publish().await;
    }

    /// Connects to laptops as they appear and are allowed.
    async fn follow_network(self: Arc<Self>) {
        let mut network = self.phone.network();
        loop {
            let now = network.borrow_and_update().clone();
            self.update(now);
            self.publish().await;
            if network.changed().await.is_err() {
                return;
            }
        }
    }

    fn update(self: &Arc<Self>, network: Network) {
        let key = |id: &str| {
            let mut keys = network.keys.iter();
            keys.find(|k| k.node == id).map(|k| k.token.clone())
        };
        let mut all = self.all();
        if let Some(others) = network.others {
            all.retain_mut(|laptop| {
                let stays = others.iter().any(|o| o.id == laptop.other.id);
                if !stays {
                    laptop.stop();
                }
                stays
            });
            for other in others {
                if let Some(known) = all.iter_mut().find(|l| l.other.id == other.id) {
                    if other.online && !known.other.online {
                        known.wake.notify_one();
                    }
                    known.other = other;
                    known.port = network.port;
                    continue;
                }
                let id = other.id.clone();
                let wake = Arc::new(Notify::new());
                let key = key(&id);
                all.push(Laptop {
                    status: key.is_some().then_some(LaptopStatus::Connecting),
                    other,
                    port: network.port,
                    code: None,
                    key,
                    asking: false,
                    shows_files: false,
                    arranges_tabs: false,
                    server: false,
                    stays_awake: None,
                    workspaces: Vec::new(),
                    questions: None,
                    terminals: HashMap::new(),
                    moved_to: None,
                    wake: Arc::clone(&wake),
                    task: None,
                });
                let task = tokio::spawn(Arc::clone(self).stay_connected(id, wake));
                all.last_mut().unwrap().task = Some(task.abort_handle());
            }
            all.sort_by(|a, b| (&a.other.name, &a.other.id).cmp(&(&b.other.name, &b.other.id)));
        }
        for laptop in all.iter_mut() {
            laptop.server = network.servers.contains(&laptop.other.id);
            let key = key(&laptop.other.id);
            if laptop.key != key {
                // Allowed from the other side meanwhile, or forgotten.
                laptop.asking = false;
                laptop.key = key;
                laptop.wake.notify_one();
            }
        }
    }

    fn goal(&self, id: &str) -> Option<Goal> {
        self.with(id, |l| Goal {
            other: l.other.clone(),
            port: l.port,
            key: l.key.clone(),
            asking: l.asking,
        })
    }

    async fn stay_connected(self: Arc<Self>, id: String, wake: Arc<Notify>) {
        let mut failures = 0;
        while let Some(goal) = self.goal(&id) {
            let is_stranger = goal.key.is_none() && !goal.asking;
            let ended = match is_stranger && !goal.other.online {
                true => Err(NoAnswer::Silent),
                false => self.visit(&id, goal, &wake, &mut failures).await,
            };
            let lost = self.with(&id, |l| {
                l.hang_up();
                l.key.is_some()
            });
            let Some(is_known) = lost else { return };
            let status = match ended {
                // Something else is wanted from it now.
                Ok(()) => {
                    failures = 0;
                    continue;
                }
                Err(NoAnswer::TooOld) => Some(LaptopStatus::TooOld),
                Err(_) if !is_known => None,
                Err(NoAnswer::Closed) => Some(LaptopStatus::Closed),
                Err(NoAnswer::Silent) => Some(LaptopStatus::Asleep),
            };
            let (shortest, longest) = match is_known {
                true => (Duration::from_millis(250), LONGEST_PAUSE),
                false => (Duration::from_secs(1), PAUSE_FOR_STRANGERS),
            };
            let pause = longest.min(shortest * 2u32.pow(failures.min(8)));
            // The first try after a break is made at once, and nobody notices.
            if failures > 0 || !is_known {
                self.with(&id, |l| l.asking = false);
                self.set_status(&id, status).await;
            }
            failures += 1;
            tokio::select! {
                () = tokio::time::sleep(pause) => {}
                () = wake.notified() => failures = 0,
            }
        }
    }

    /// Connects, and stays until the connection breaks or something else is wanted.
    async fn visit(
        self: &Arc<Self>,
        id: &str,
        goal: Goal,
        wake: &Notify,
        failures: &mut u32,
    ) -> Result<(), NoAnswer> {
        let mut link = Link::dial(&goal.other, goal.port).await?;
        if goal.key.is_none() && !goal.asking {
            self.set_status(id, Some(LaptopStatus::Found)).await;
            drop(link);
            tokio::select! {
                () = tokio::time::sleep(PAUSE_FOR_STRANGERS) => {}
                () = wake.notified() => {}
            }
            return Ok(());
        }
        let hello = FromDevice::Hello {
            token: goal.key.clone(),
            ask: goal.asking,
            quiet: false,
            files: true,
            images: true,
        };
        link.say(&hello).await?;
        loop {
            let heard = tokio::select! {
                heard = link.hear() => heard?,
                () = wake.notified() => match self.goal(id) {
                    Some(now) if now.asking == goal.asking && now.key == goal.key => continue,
                    _ => return Ok(()),
                },
            };
            match heard {
                FromLaptop::Compare { code, server } => {
                    self.phone.note_server(id, server).await;
                    self.with(id, |l| {
                        l.status = Some(LaptopStatus::Asking);
                        l.code = Some(code);
                    });
                    self.publish().await;
                }
                FromLaptop::Refused => {
                    self.with(id, |l| l.asking = false);
                    // It may have sent a new key since this connection began.
                    let network = self.phone.network().borrow().clone();
                    let mut keys = network.keys.into_iter();
                    let key = keys.find(|k| k.node == id).map(|k| k.token);
                    if goal.key.is_some() && goal.key == key {
                        self.with(id, |l| l.key = None);
                        // It was forgotten there, so this one forgets it too.
                        let _ = self.phone.forget_laptop(id).await;
                    }
                    return Ok(());
                }
                FromLaptop::Allowed { token } => {
                    self.with(id, |l| {
                        l.asking = false;
                        l.key = Some(token.clone());
                    });
                    self.phone.keep_key(id, token).await;
                    let token = self.phone.share_with(&goal.other).await;
                    link.say(&FromDevice::Share { token }).await?;
                }
                FromLaptop::Welcome {
                    files,
                    arranges_tabs,
                    server,
                } => {
                    self.phone.note_server(id, server).await;
                    self.with(id, |l| {
                        l.shows_files = files;
                        l.arranges_tabs = arranges_tabs;
                    });
                    break;
                }
                FromLaptop::Tick => link.say(&FromDevice::Tick).await?,
                _ => {}
            }
        }
        *failures = 0;
        self.stay(id, link, wake).await
    }

    async fn stay(
        self: &Arc<Self>,
        id: &str,
        mut link: Link,
        wake: &Notify,
    ) -> Result<(), NoAnswer> {
        let (questions, mut asked) = mpsc::unbounded_channel::<Question>();
        let mut open: HashMap<String, Answer> = HashMap::new();
        let key = self.with(id, |l| {
            l.questions = Some(questions);
            l.key.clone()
        });
        let mut is_new = true;
        let mut clock = Clock::new();
        let mut every_second = tokio::time::interval(Duration::from_secs(1));
        loop {
            tokio::select! {
                _ = every_second.tick() => {
                    if clock.slept() {
                        return Ok(());
                    }
                }
                () = wake.notified() => {
                    if self.goal(id).map(|goal| goal.key) != key {
                        return Ok(());
                    }
                }
                Some(question) = asked.recv() => {
                    open.retain(|_, answer| !answer.is_closed());
                    open.insert(question.id, question.answer);
                    link.say(&question.message).await?;
                }
                heard = link.hear() => match heard? {
                    FromLaptop::Tick => link.say(&FromDevice::Tick).await?,
                    FromLaptop::State { workspaces } => {
                        self.list(id, workspaces, std::mem::take(&mut is_new)).await;
                    }
                    FromLaptop::StaysAwake(now) => {
                        self.with(id, |l| l.stays_awake = Some(now));
                        self.publish().await;
                    }
                    heard => {
                        if let Some((question, answer)) = requests::answer(heard) {
                            if let Some(waiting) = open.remove(&question) {
                                let _ = waiting.send(answer);
                            }
                        }
                    }
                },
            }
        }
    }

    /// `is_new` tells whether this is the first list of a connection.
    async fn list(self: &Arc<Self>, id: &str, workspaces: Vec<Workspace>, is_new: bool) {
        self.with(id, |laptop| {
            laptop.status = Some(LaptopStatus::Open);
            laptop.code = None;
            laptop.workspaces = workspaces;
            let tabs = laptop.workspaces.iter().flat_map(|ws| &ws.tabs);
            let tabs: Vec<_> = tabs.map(|tab| &tab.id).collect();
            laptop.terminals.retain(|tab, _| tabs.contains(&tab));
        });
        if is_new {
            self.show_all_again(id);
        }
        self.publish().await;
    }
}
