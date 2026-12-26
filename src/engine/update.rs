//! Asks the hosts for the signed list and turns what they answer into facts for the window.
//!
//! [`Updates`] holds the list in use and the versions of larp and Proton that the start uses. A
//! thread of its own asks the hosts one after the other, once a day and when the caller asks, but
//! never while a game runs: a game that starts ends a check under way. No call of the caller's
//! waits for a host, so a host that is gone, slow or wrong changes nothing but the facts.
//!
//! A host gets the plain request for a file and nothing else: no cookie, no version, no program
//! name, nothing that tells one launcher from another.

mod ask;
mod install;
mod launcher;
mod replace;
mod versions;

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, SystemTime};

use crate::engine::fetch::{Cancel, Conduct};
use crate::engine::list::{Accepted, CardMaker, List, Lists, Refused, is_host_base};

pub use install::{Installation, PackageManager, Running, Unclear};
pub use launcher::{Got, LauncherError, download_folder};
pub use replace::{
    CleanError, LauncherOffer, RelaunchError, ReplaceError, ReplaceProgress, ReplaceStep, Replaced,
    RetireError, SwapGate, can_relaunch, first_usable_state, relaunch, window_started,
};
pub use versions::{Before, NotSaved, Offer, Part, Use};

use ask::{Cancelled, Network, Pair};
use versions::Versions;

/// Where the list lies when neither the list in use nor an earlier one named a host: GitHub,
/// gtahub, Tangled and GitFlic, in that order. The file's name follows each base, and every list
/// that handed over to a new key under the name [`ask::handover_file`] gives it.
const DEFAULT_HOSTS: [&str; 4] = [
    "https://raw.githubusercontent.com/cld0x67/sixstar/list/",
    "https://git.gtahub.st/cloudy/sixstar/raw/branch/list/",
    "https://api.tangled.org/xrpc/org.tangled.temp.git.getBlob?repo=did%3Aplc%3A5xv2vone2lb35c4z3i5goi36&ref=list&path=",
    "https://gitflic.ru/project/uwuclxdy/sixstar-list/blob/raw?file=",
];
/// More key changes than this between two checks are not followed.
const MOST_HANDOVERS: usize = 8;
/// A check that took no newer list stops once this many hosts gave a valid list: the list in
/// use, an older one or another with the same serial. Every host asked sees the person's address.
const ENOUGH_ANSWERS: usize = 2;

/// How patient the asking is.
#[derive(Debug, Clone)]
struct Pace {
    /// How long after one check the next one is due.
    day: Duration,
    connect: Duration,
    /// How long one file may take from the request to its last byte.
    answer: Duration,
    /// The longest wait between two looks at the calendar clock: a wait stops while the computer
    /// sleeps, the calendar does not.
    nap: Duration,
}

impl Pace {
    const RELEASED: Self = Self {
        day: Duration::from_hours(24),
        connect: Duration::from_secs(15),
        answer: Duration::from_secs(30),
        nap: Duration::from_hours(1),
    };
}

/// What the thread that asks the hosts tells the caller, on that thread.
#[derive(Debug)]
pub enum Event {
    /// A check began.
    Checking,
    Checked(Checked),
}

/// How a check ended. The list in use before it stays in use unless it ended [`Checked::New`].
#[derive(Debug)]
pub enum Checked {
    /// A newer list is in use. Its presets and fixes count from the next start of the game.
    New(News),
    /// No host has a newer list than the one in use.
    UpToDate { at: SystemTime },
    /// Each host that sent a list sent one that does not count, for this reason.
    Refused(Vec<Refusal>),
    /// No host sent a list.
    NoAnswer {
        /// Whether the daily check is on, so that the next try comes by itself.
        daily: bool,
        hosts: Vec<Unanswered>,
    },
    /// A game runs or started during the check; the hosts are asked after it ends.
    AfterTheGame,
}

/// What a newer list brings, against the list before it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct News {
    /// Whether the presets differ.
    pub presets: bool,
    /// How many fixes the list before did not have.
    pub fixes: usize,
    /// What the person can get now.
    pub offers: Vec<Offer>,
}

/// A list a host sent that does not count.
#[derive(Debug)]
pub struct Refusal {
    pub host: String,
    pub why: Refused,
}

/// A host that sent no list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unanswered {
    pub host: String,
    /// What went wrong, for the log.
    pub detail: String,
}

/// The list, the versions the start uses, and the thread that asks the hosts.
#[derive(Debug)]
pub struct Updates {
    shared: Arc<Shared>,
    orders: Sender<Order>,
}

#[derive(Debug)]
struct Shared {
    state: Mutex<State>,
    folder: PathBuf,
    pace: Pace,
    conduct: Conduct,
    /// The local stand-in server that takes the place of the launcher's https host in tests.
    #[cfg(test)]
    door: std::sync::OnceLock<std::net::SocketAddr>,
}

#[derive(Debug)]
struct State {
    lists: Lists,
    versions: Versions,
    /// The maker of the card the game runs on, as known now: a check reads it when it ends.
    maker: Option<CardMaker>,
    daily: bool,
    /// Why no check may begin now.
    hold: Option<Hold>,
    /// The caller asked for a check that has not run yet.
    asked: bool,
    /// Ends the check under way.
    asking: Option<Cancel>,
    /// The hosts the person added, asked before the list's own hosts.
    personal_hosts: Vec<String>,
}

impl State {
    /// The hosts a check asks, in order: the person's before the list's own, each address once.
    fn ask_hosts(&self) -> Vec<String> {
        let signed = self.lists.hosts();
        let fallback;
        let official: &[String] = if signed.is_empty() {
            fallback = DEFAULT_HOSTS.map(str::to_owned);
            &fallback
        } else {
            signed
        };
        let mut seen = HashSet::new();
        let mut hosts = Vec::new();
        for host in self.personal_hosts.iter().chain(official) {
            if seen.insert(host_key(host.as_str())) {
                hosts.push(host.clone());
            }
        }
        hosts
    }

    /// Reads again what another launcher of the person's may have saved in `folder` since: first
    /// the list, which the versions are read by. While a game runs both stay as it started.
    fn catch_up(&mut self, folder: &Path) {
        if self.hold.is_none() {
            self.lists.catch_up();
            self.versions.catch_up(folder, &self.lists);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hold {
    GameRuns,
    /// The [`Updates`] is gone.
    Dropped,
}

#[derive(Debug, Clone, Copy)]
enum Order {
    /// Check now.
    Now,
    /// Something the schedule depends on changed.
    Look,
}

impl Updates {
    /// Takes the list in use and starts the thread that asks the hosts. `folder` keeps the versions
    /// the person said yes to and the time of the last check; it belongs to the launcher alone, as
    /// the folder of [`Lists`] does. `maker` picks larp's release; `told` gets every [`Event`].
    pub fn start(
        lists: Lists,
        folder: &Path,
        maker: Option<CardMaker>,
        daily: bool,
        told: impl FnMut(Event) + Send + 'static,
    ) -> io::Result<Self> {
        Self::start_from_hosts(lists, folder, maker, daily, false, Vec::new(), told)
    }

    /// Like [`Updates::start`], held from the start as while a game runs: no check is looked for
    /// until [`Updates::game_ended`].
    pub fn start_held(
        lists: Lists,
        folder: &Path,
        maker: Option<CardMaker>,
        daily: bool,
        told: impl FnMut(Event) + Send + 'static,
    ) -> io::Result<Self> {
        Self::start_from_hosts(lists, folder, maker, daily, true, Vec::new(), told)
    }

    /// Like [`Updates::start`], with list hosts the person added, tried first.
    pub fn start_with_hosts(
        lists: Lists,
        folder: &Path,
        maker: Option<CardMaker>,
        daily: bool,
        personal_hosts: Vec<String>,
        told: impl FnMut(Event) + Send + 'static,
    ) -> io::Result<Self> {
        Self::start_from_hosts(lists, folder, maker, daily, false, personal_hosts, told)
    }

    /// Like [`Updates::start_held`], with list hosts the person added, tried first.
    pub fn start_held_with_hosts(
        lists: Lists,
        folder: &Path,
        maker: Option<CardMaker>,
        daily: bool,
        personal_hosts: Vec<String>,
        told: impl FnMut(Event) + Send + 'static,
    ) -> io::Result<Self> {
        Self::start_from_hosts(lists, folder, maker, daily, true, personal_hosts, told)
    }

    fn start_from_hosts(
        lists: Lists,
        folder: &Path,
        maker: Option<CardMaker>,
        daily: bool,
        held: bool,
        personal_hosts: Vec<String>,
        told: impl FnMut(Event) + Send + 'static,
    ) -> io::Result<Self> {
        let conduct = Conduct::RELEASED;
        Self::start_with(
            lists,
            folder,
            maker,
            daily,
            held,
            (personal_hosts, Pace::RELEASED, conduct),
            told,
        )
    }

    fn start_with(
        lists: Lists,
        folder: &Path,
        maker: Option<CardMaker>,
        daily: bool,
        held: bool,
        (personal_hosts, pace, conduct): (Vec<String>, Pace, Conduct),
        told: impl FnMut(Event) + Send + 'static,
    ) -> io::Result<Self> {
        let versions = Versions::open(folder, &lists);
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                lists,
                versions,
                maker,
                daily,
                hold: held.then_some(Hold::GameRuns),
                asked: false,
                asking: None,
                personal_hosts: valid_hosts(personal_hosts),
            }),
            folder: folder.to_owned(),
            pace,
            conduct,
            #[cfg(test)]
            door: std::sync::OnceLock::new(),
        });
        let (orders, received) = mpsc::channel();
        let worker = Arc::clone(&shared);
        thread::Builder::new()
            .name("updates".to_owned())
            .spawn(move || worker.work(&received, told))?;
        Ok(Self { shared, orders })
    }

    /// Runs `read` on the lists. A check holds them only while it takes a list a host sent.
    pub fn with_lists<T>(&self, read: impl FnOnce(&Lists) -> T) -> T {
        read(&self.shared.lock().lists)
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn accept(&self, list: &[u8], signature: &[u8]) -> Result<Accepted, Refused> {
        self.shared.lock().lists.accept(list, signature)
    }

    /// Sends the launcher's download to the local stand-in server of the tests.
    #[cfg(test)]
    pub(crate) fn set_door(&self, door: std::net::SocketAddr) {
        let _ = self.shared.door.set(door);
    }

    /// Starts like [`Updates::start_with_hosts`], also letting the launcher's replacement download
    /// from the local stand-in server at `door`: for the window's own tests of a replacement.
    #[cfg(test)]
    pub(crate) fn start_through_door(
        lists: Lists,
        folder: &Path,
        maker: Option<CardMaker>,
        daily: bool,
        personal_hosts: Vec<String>,
        door: std::net::SocketAddr,
        told: impl FnMut(Event) + Send + 'static,
    ) -> io::Result<Self> {
        let updates = Self::start_with(
            lists,
            folder,
            maker,
            daily,
            false,
            (personal_hosts, Pace::RELEASED, Conduct::through(door)),
            told,
        )?;
        updates.set_door(door);
        Ok(updates)
    }

    /// Reads the list and the versions again, which another window may have changed since: nothing
    /// is offered, shown or started from before that. Leaves both alone while a game runs.
    pub(crate) fn catch_up(&self) {
        self.shared.lock().catch_up(&self.shared.folder);
    }

    /// When the hosts were last asked to the end, by this launcher or an earlier start of it.
    pub fn checked_at(&self) -> Option<SystemTime> {
        self.shared.lock().versions.checked_at()
    }

    /// Asks the hosts now, or after the game when one runs.
    pub fn check_now(&self) {
        self.order(Order::Now);
    }

    /// Turns the daily check on or off.
    pub fn set_daily(&self, on: bool) {
        self.shared.lock().daily = on;
        self.order(Order::Look);
    }

    /// The list hosts the person added, in the order tried; a value that is not a list address is
    /// skipped. The next check asks them before the list's own hosts.
    pub fn set_hosts(&self, hosts: Vec<String>) {
        self.shared.lock().personal_hosts = valid_hosts(hosts);
        self.order(Order::Look);
    }

    /// Called when Play is pressed, before the setup: ends a check under way at once, and until
    /// [`Updates::game_ended`] nothing is asked and no list is taken, so that what
    /// [`Updates::for_start`] gave is what [`Updates::started`] keeps.
    pub fn game_started(&self) {
        self.shared.hold(Hold::GameRuns);
    }

    pub fn game_ended(&self) {
        let mut state = self.shared.lock();
        if state.hold == Some(Hold::GameRuns) {
            state.hold = None;
        }
        drop(state);
        self.order(Order::Look);
    }

    /// Whether no check may begin now because a game runs.
    #[cfg(any(target_os = "linux", windows))]
    pub(crate) fn is_held(&self) -> bool {
        self.shared.lock().hold == Some(Hold::GameRuns)
    }

    /// The maker of the card the game runs on, once the system check knows it: larp's release is
    /// picked by it from now on, a check under way included.
    pub fn set_maker(&self, maker: Option<CardMaker>) {
        self.shared.lock().maker = maker;
    }

    /// What the person can get now: a larp or Proton other than the one the start uses, and a
    /// newer launcher.
    pub fn offers(&self) -> Vec<Offer> {
        let state = self.shared.lock();
        state.versions.offers(state.lists.current(), state.maker)
    }

    /// The version of a newer launcher that is not among [`Updates::offers`] because the list has
    /// no file of it for this system yet.
    pub fn launcher_without_file(&self) -> Option<String> {
        Versions::launcher_without_file(self.shared.lock().lists.current())
    }

    /// What the next start uses.
    pub fn for_start(&self) -> Use {
        let maker = self.shared.lock().maker;
        self.with_start(maker, |_, kept| kept)
    }

    /// Runs `read` on the list in use and on what the next start uses on a card of `maker`, both as
    /// they stand at one moment: no list is taken while `read` runs, so it must not wait.
    pub(crate) fn with_start<T>(
        &self,
        maker: Option<CardMaker>,
        read: impl FnOnce(&List, Use) -> T,
    ) -> T {
        let state = self.shared.lock();
        let current = state.lists.current();
        read(current, state.versions.for_start(current, maker))
    }

    /// The person said yes to the part as the list in use names it: the next start fetches and
    /// uses it, and the one before stays until [`Updates::started`].
    pub fn say_yes(&self, part: Part) -> Result<(), NotSaved> {
        let mut state = self.shared.lock();
        let State {
            lists, versions, ..
        } = &mut *state;
        versions.say_yes(part, lists, &self.shared.folder)
    }

    /// What the person said yes to could not be fetched: the versions that started last are what
    /// the next start uses again, and the newer ones are offered anew.
    pub fn take_back(&self) -> Result<(), NotSaved> {
        let mut state = self.shared.lock();
        let State {
            lists, versions, ..
        } = &mut *state;
        versions.take_back(lists, &self.shared.folder)
    }

    /// A game started with what [`Updates::for_start`] gave: that is what the start uses from now
    /// on, and the versions before it are no longer needed.
    pub fn started(&self) -> Result<(), NotSaved> {
        self.started_parts(&[Part::Larp, Part::Proton])
    }

    /// A game started with a build from its maker's release and the Proton of
    /// [`Updates::for_start`]: that Proton is what the start uses from now on, and larp's official
    /// release, which did not start, keeps what the folder held for it.
    pub fn started_build(&self) -> Result<(), NotSaved> {
        self.started_parts(&[Part::Proton])
    }

    fn started_parts(&self, parts: &[Part]) -> Result<(), NotSaved> {
        let mut state = self.shared.lock();
        let State {
            lists, versions, ..
        } = &mut *state;
        versions.started(lists, &self.shared.folder, parts)
    }

    fn order(&self, order: Order) {
        // The thread ends only with a panic, and then nothing is asked any more either way.
        if let Err(_gone) = self.orders.send(order) {}
    }
}

impl Drop for Updates {
    fn drop(&mut self) {
        self.shared.hold(Hold::Dropped);
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Ends the check under way; none begins until the hold is lifted.
    fn hold(&self, hold: Hold) {
        let mut state = self.lock();
        if state.hold != Some(Hold::Dropped) {
            state.hold = Some(hold);
        }
        if let Some(asking) = state.asking.take() {
            asking.cancel();
        }
    }

    /// Waits for each check that is due or asked for, until the [`Updates`] is dropped.
    fn work(&self, orders: &Receiver<Order>, mut told: impl FnMut(Event)) {
        loop {
            let asked = match self.until_due(SystemTime::now()) {
                Some(wait) if wait.is_zero() => false,
                Some(wait) => match orders.recv_timeout(wait.min(self.pace.nap)) {
                    Ok(Order::Now) => true,
                    Ok(Order::Look) | Err(RecvTimeoutError::Timeout) => continue,
                    Err(RecvTimeoutError::Disconnected) => return,
                },
                None => match orders.recv() {
                    Ok(Order::Now) => true,
                    Ok(Order::Look) => continue,
                    Err(_dropped) => return,
                },
            };
            if let Some(checked) = self.check(asked, &mut told) {
                told(Event::Checked(checked));
            }
        }
    }

    /// How long until a check is due; `None` while none is.
    fn until_due(&self, now: SystemTime) -> Option<Duration> {
        let state = self.lock();
        if state.hold.is_some() {
            return None;
        }
        if state.asked {
            return Some(Duration::ZERO);
        }
        if !state.daily {
            return None;
        }
        let Some(last) = state.versions.checked_at() else {
            return Some(Duration::ZERO);
        };
        // A clock that went back puts the last check ahead: it counts as long ago.
        Some(
            now.duration_since(last)
                .map_or(Duration::ZERO, |since| self.pace.day.saturating_sub(since)),
        )
    }

    /// Asks the hosts unless a game runs; `None` when nobody needs to hear of it.
    fn check(&self, asked: bool, told: &mut impl FnMut(Event)) -> Option<Checked> {
        let (cancel, before, hosts) = {
            let mut state = self.lock();
            let asked = asked || state.asked;
            match state.hold {
                Some(Hold::Dropped) => return None,
                Some(Hold::GameRuns) => {
                    state.asked = asked;
                    return asked.then_some(Checked::AfterTheGame);
                }
                None => {}
            }
            state.asked = false;
            let cancel = Cancel::default();
            state.asking = Some(cancel.clone());
            let hosts = state.ask_hosts();
            (cancel, state.lists.current().clone(), hosts)
        };
        told(Event::Checking);
        let answers = self.ask_hosts(&hosts, &cancel);
        let now = SystemTime::now();
        let mut state = self.lock();
        state.asking = None;
        let Ok(answers) = answers else {
            // The person's question still stands after the game; a daily check is due anyway.
            state.asked |= asked;
            return (state.hold == Some(Hold::GameRuns)).then_some(Checked::AfterTheGame);
        };
        let maker = state.maker;
        let State {
            lists, versions, ..
        } = &mut *state;
        versions.checked(now, &self.folder, lists);
        Some(Self::verdict(&state, &before, answers, now, maker))
    }

    fn ask_hosts(
        &self,
        hosts: &[String],
        cancel: &Cancel,
    ) -> Result<Vec<(String, Answer)>, Cancelled> {
        let network = match Network::new(&self.pace) {
            Ok(network) => network,
            Err(detail) => {
                let gone = |host: &String| (host.clone(), Answer::Unanswered(detail.clone()));
                return Ok(hosts.iter().map(gone).collect());
            }
        };
        let mut answers = Vec::new();
        let mut counted = 0;
        for host in hosts {
            let answer = self.ask_host(&network, host, cancel)?;
            let took_new = matches!(answer, Answer::Took(Ok(Accepted::New)));
            let valid = answer.counts();
            answers.push((host.clone(), answer));
            if took_new {
                break;
            }
            if valid {
                counted += 1;
                if counted == ENOUGH_ANSWERS {
                    break;
                }
            }
        }
        Ok(answers)
    }

    /// Takes the host's list, and first each list that hands over to the key that signed it.
    fn ask_host(
        &self,
        network: &Network,
        host: &str,
        cancel: &Cancel,
    ) -> Result<Answer, Cancelled> {
        let list = match network.pair(host, ask::LIST_FILE, cancel)? {
            Ok(list) => list,
            Err(detail) => return Ok(Answer::Unanswered(detail)),
        };
        let mut handovers = 0;
        loop {
            let (taken, trusted) = self.take(&list, cancel)?;
            if !matches!(taken, Err(Refused::ForeignKey)) || handovers == MOST_HANDOVERS {
                return Ok(Answer::Took(taken));
            }
            handovers += 1;
            let Some(file) = ask::handover_file(&trusted) else {
                return Ok(Answer::Took(taken));
            };
            let Ok(handover) = network.pair(host, &file, cancel)? else {
                return Ok(Answer::Took(taken));
            };
            if self.take(&handover, cancel)?.0.is_err() {
                return Ok(Answer::Took(taken));
            }
        }
    }

    /// Hands a list to [`Lists::accept`], never once a game has started; also gives the key the
    /// next list needs.
    fn take(
        &self,
        (list, signature): &Pair,
        cancel: &Cancel,
    ) -> Result<(Result<Accepted, Refused>, String), Cancelled> {
        let mut state = self.lock();
        if cancel.is_cancelled() {
            return Err(Cancelled);
        }
        // Written over a newer one that another window took, this list would be a step back.
        state.catch_up(&self.folder);
        let taken = state.lists.accept(list, signature);
        Ok((taken, state.lists.trusted_key().to_owned()))
    }

    fn verdict(
        state: &State,
        before: &List,
        answers: Vec<(String, Answer)>,
        now: SystemTime,
        maker: Option<CardMaker>,
    ) -> Checked {
        let current = state.lists.current();
        if current.serial != before.serial {
            return Self::news(state, before, maker);
        }
        let mut up_to_date = false;
        let mut refusals = Vec::new();
        let mut important = false;
        let mut unanswered = Vec::new();
        for (host, answer) in answers {
            match answer {
                Answer::Took(Ok(Accepted::New)) => return Self::news(state, before, maker),
                // A host that lags behind has nothing new; for the person nothing changed.
                Answer::Took(
                    Ok(Accepted::Unchanged)
                    | Err(Refused::Older { .. } | Refused::SameSerial { .. }),
                ) => up_to_date = true,
                Answer::Took(Err(why)) => {
                    if matches!(&why, Refused::NewerFormat { .. } | Refused::NotKept { .. }) {
                        important = true;
                    }
                    refusals.push(Refusal { host, why });
                }
                Answer::Unanswered(detail) => unanswered.push(Unanswered { host, detail }),
            }
        }
        if important {
            return Checked::Refused(refusals);
        }
        if up_to_date {
            return Checked::UpToDate { at: now };
        }
        if !refusals.is_empty() {
            return Checked::Refused(refusals);
        }
        Checked::NoAnswer {
            daily: state.daily,
            hosts: unanswered,
        }
    }

    fn news(state: &State, before: &List, maker: Option<CardMaker>) -> Checked {
        let current = state.lists.current();
        let had = |id: &String| before.fixes.iter().any(|fix| &fix.id == id);
        Checked::New(News {
            presets: current.presets != before.presets,
            fixes: current.fixes.iter().filter(|fix| !had(&fix.id)).count(),
            offers: state.versions.offers(current, maker),
        })
    }
}

/// What a check of the update thread asks with: whether the daily check is on and the hosts in
/// order.
#[cfg(test)]
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct StartInputs {
    pub(crate) daily: bool,
    /// The hosts a check asks, personal before the list's own.
    pub(crate) hosts: Vec<String>,
}

#[cfg(test)]
impl Updates {
    /// The daily switch and the hosts a check asks with, for the callers' tests.
    pub(crate) fn start_inputs(&self) -> StartInputs {
        let state = self.shared.lock();
        StartInputs {
            daily: state.daily,
            hosts: state.ask_hosts(),
        }
    }
}

fn valid_hosts(hosts: impl IntoIterator<Item = String>) -> Vec<String> {
    hosts
        .into_iter()
        .filter(|host| is_host_base(host.as_str()))
        .collect()
}

/// The key an update host is asked once under: its host name in lower case, since a server treats
/// the name in another letter case alike, and the rest as written. `https_host_base` takes a query
/// shape only with its fixed lower-case host and a folder base only ending in `/`, so the host
/// name is the only part whose case can tell two spellings of one address apart.
fn host_key(host: &str) -> String {
    let Some((scheme, rest)) = host.split_once("://") else {
        return host.to_owned();
    };
    let Some((authority, path)) = rest.split_once('/') else {
        return format!("{scheme}://{}", rest.to_ascii_lowercase());
    };
    let authority = authority.to_ascii_lowercase();
    format!("{scheme}://{authority}/{path}")
}

/// What one host gave.
#[derive(Debug)]
enum Answer {
    Took(Result<Accepted, Refused>),
    Unanswered(String),
}

impl Answer {
    /// Whether the host showed a signed list the launcher reads: the list in use, an older one or
    /// another with the same serial. A host that sent no answer, a bad signature, an unreadable or
    /// a newer-format list does not count.
    fn counts(&self) -> bool {
        matches!(self, Self::Took(Ok(Accepted::Unchanged)))
            || matches!(
                self,
                Self::Took(Err(Refused::Older { .. } | Refused::SameSerial { .. }))
            )
    }
}

#[cfg(test)]
#[path = "../../tests/unit/update/mod.rs"]
pub(crate) mod tests;
