//! Terminals of other laptops that a window here shows. Each has a connection of its own.
use super::link::{FromLaptop, Link, NoAnswer};
use super::Laptops;
use crate::phone::messages::FromDevice;
use std::sync::Arc;
use std::time::Duration;
use tabmux_protocol::{far_id, ServerEvent, SizeChange, TermSize};
use tokio::sync::mpsc;
use tokio::task::AbortHandle;

/// The other laptop closed only this connection, for whatever reason.
const TRY_AGAIN: Duration = Duration::from_secs(1);

/// Who decides the size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Holder {
    Us,
    /// The user works with it here, and the other laptop is about to hear that.
    UsSoon,
    Others,
}

pub(super) struct Terminal {
    /// The window that shows it.
    window: u64,
    /// The size that fits this window.
    fits: Option<TermSize>,
    /// The size it has.
    pub shown: Option<TermSize>,
    holder: Holder,
    line: Option<mpsc::UnboundedSender<Wish>>,
    task: Option<AbortHandle>,
}

pub(super) enum Wish {
    Keys(Vec<u8>),
    Hold(TermSize),
    Look(bool),
}

impl Terminal {
    fn new(window: u64) -> Self {
        Self {
            window,
            fits: None,
            shown: None,
            // Windows only show what the user selected.
            holder: Holder::UsSoon,
            line: None,
            task: None,
        }
    }

    pub fn is_ours(&self) -> bool {
        self.holder != Holder::Others
    }

    fn wish(&self, wish: Wish) {
        if let Some(line) = &self.line {
            let _ = line.send(wish);
        }
    }

    /// The user works with it here.
    fn take(&mut self) {
        if self.holder == Holder::Others {
            self.holder = Holder::UsSoon;
            if let Some(size) = self.fits {
                self.wish(Wish::Hold(size));
            }
        }
    }

    fn fit(&mut self, size: TermSize) {
        let changed = self.fits.replace(size) != Some(size);
        if changed && self.is_ours() {
            self.wish(Wish::Hold(size));
        }
    }

    pub fn hang_up(&mut self) {
        self.line = None;
        if self.holder == Holder::Us {
            self.holder = Holder::UsSoon;
        }
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        self.hang_up();
    }
}

impl Laptops {
    fn with_terminal<T>(
        &self,
        laptop: &str,
        tab: &str,
        work: impl FnOnce(&mut Terminal) -> T,
    ) -> Option<T> {
        self.with(laptop, |l| l.terminals.get_mut(tab).map(work))?
    }

    /// The window has this much room for a terminal.
    pub(super) fn fit(&self, window: u64, laptop: &str, tab: &str, size: TermSize) {
        self.with(laptop, |l| {
            let terminal = l.terminals.entry(tab.into());
            terminal.or_insert_with(|| Terminal::new(window)).fit(size);
        });
    }

    pub(super) fn type_keys(&self, laptop: &str, tab: &str, keys: Vec<u8>) {
        self.with_terminal(laptop, tab, |t| t.wish(Wish::Keys(keys)));
    }

    /// The user works with a terminal here, so it gets the size of this window.
    pub(super) async fn take(&self, laptop: &str, tab: &str) {
        self.with_terminal(laptop, tab, Terminal::take);
        self.publish().await;
    }

    /// Sends a window the whole terminal, and then all it prints.
    pub(super) fn show(self: &Arc<Self>, window: u64, laptop: &str, tab: &str) {
        self.with(laptop, |l| {
            let is_open = l.questions.is_some();
            let terminal = l.terminals.entry(tab.into());
            let terminal = terminal.or_insert_with(|| Terminal::new(window));
            terminal.window = window;
            terminal.hang_up();
            if is_open {
                self.start_showing(laptop, tab, terminal);
            }
        });
    }

    fn start_showing(self: &Arc<Self>, laptop: &str, tab: &str, terminal: &mut Terminal) {
        let showing = Arc::clone(self).keep_showing(laptop.into(), tab.into());
        terminal.task = Some(tokio::spawn(showing).abort_handle());
    }

    /// After the connection to the laptop was lost.
    pub(super) fn show_all_again(self: &Arc<Self>, laptop: &str) {
        let on_screen = self.on_screen.borrow().clone();
        self.with(laptop, |l| {
            for (tab, terminal) in &mut l.terminals {
                // Somebody there may work with what nobody looks at here.
                if on_screen.as_ref() != Some(&far_id(laptop, tab)) {
                    terminal.holder = Holder::Others;
                }
                terminal.hang_up();
                self.start_showing(laptop, tab, terminal);
            }
        });
    }

    /// Nobody looks at the terminals of a window that is gone.
    pub fn close_window(&self, window: u64) {
        for laptop in self.all().iter_mut() {
            laptop.terminals.retain(|_, t| t.window != window);
        }
    }

    /// Tells the other laptops which of their terminals is on the screen here.
    pub(super) async fn follow_screen(self: Arc<Self>) {
        let mut on_screen = self.on_screen.clone();
        while on_screen.changed().await.is_ok() {
            let now = on_screen.borrow_and_update().clone();
            for laptop in self.all().iter() {
                for (tab, terminal) in &laptop.terminals {
                    let is_it = now.as_ref() == Some(&far_id(&laptop.other.id, tab));
                    terminal.wish(Wish::Look(is_it));
                }
            }
        }
    }

    async fn keep_showing(self: Arc<Self>, laptop: String, tab: String) {
        while self.show_once(&laptop, &tab).await.is_err() {
            self.with_terminal(&laptop, &tab, |t| t.line = None);
            tokio::time::sleep(TRY_AGAIN).await;
        }
    }

    /// Returns once there is nothing to show any more.
    async fn show_once(&self, laptop: &str, tab: &str) -> Result<(), NoAnswer> {
        let Some(goal) = self.goal(laptop) else {
            return Ok(());
        };
        let mut link = Link::dial(&goal.other, goal.port).await?;
        let hello = FromDevice::Hello {
            token: goal.key,
            ask: false,
            quiet: true,
        };
        link.say(&hello).await?;
        let (line, mut wishes) = mpsc::unbounded_channel();
        let id = far_id(laptop, tab);
        let open = self.with_terminal(laptop, tab, |terminal| {
            terminal.line = Some(line);
            FromDevice::Open {
                tab_id: tab.into(),
                // First its size, so that it does not have to be drawn twice.
                size: terminal.fits.filter(|_| terminal.is_ours()),
                looking: self.on_screen.borrow().as_ref() == Some(&id),
            }
        });
        let Some(open) = open else { return Ok(()) };
        link.say(&open).await?;

        let events = self.manager.lock().await.event_sender();
        let mut picture: Option<(Vec<u8>, Vec<SizeChange>)> = None;
        // The first thing it says about the size after the picture.
        let mut is_settled = false;
        loop {
            tokio::select! {
                wish = wishes.recv() => match wish {
                    Some(Wish::Keys(keys)) => link.type_keys(&keys).await?,
                    Some(Wish::Hold(TermSize { cols, rows })) => {
                        link.say(&FromDevice::Hold { cols, rows }).await?;
                    }
                    Some(Wish::Look(on)) => link.say(&FromDevice::Look { on }).await?,
                    None => return Ok(()),
                },
                heard = link.hear() => match heard? {
                    FromLaptop::Tick => link.say(&FromDevice::Tick).await?,
                    FromLaptop::Picture => {
                        picture = Some(Default::default());
                        is_settled = false;
                    }
                    FromLaptop::Output(bytes) => match &mut picture {
                        Some((data, _)) => data.extend(bytes),
                        None => {
                            let (tab_id, data) = (id.clone(), bytes);
                            let _ = events.send(ServerEvent::TabOutput { tab_id, data });
                        }
                    },
                    FromLaptop::Size { size, held } => match &mut picture {
                        Some((data, sizes)) => sizes.push(SizeChange { at: data.len(), size }),
                        None => {
                            let is_first = !std::mem::replace(&mut is_settled, true);
                            self.with_terminal(laptop, tab, |terminal| {
                                terminal.shown = Some(size);
                                terminal.holder = match (held, terminal.holder) {
                                    (true, _) => Holder::Us,
                                    // It has not heard yet that the user works here.
                                    (false, Holder::UsSoon) if !is_first => Holder::UsSoon,
                                    (false, _) => Holder::Others,
                                };
                            });
                            // Everybody hears about a size before what is drawn for it.
                            self.publish().await;
                        }
                    },
                    FromLaptop::Ready => {
                        if let Some((data, sizes)) = picture.take() {
                            let tab_id = id.clone();
                            let _ = events.send(ServerEvent::TabPicture { tab_id, data, sizes });
                        }
                    }
                    FromLaptop::Exited { code } => {
                        let tab_id = id.clone();
                        let _ = events.send(ServerEvent::TabExited { tab_id, code });
                    }
                    FromLaptop::Closed | FromLaptop::Refused => return Ok(()),
                    _ => {}
                },
            }
        }
    }
}
