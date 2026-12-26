//! The Builds page's "Request a build" row: which site a press opens, what the address carries,
//! that nothing waits for the question and that a failed browser says where to go. GitHub and the
//! browser are stand-ins of the test's own; no test asks GitHub or opens a browser.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(any(target_os = "linux", windows))]
use sixstar::engine::hardware::Maker;
use sixstar::engine::request::Site;
use sixstar::engine::state::FolderError;
#[cfg(any(target_os = "linux", windows))]
use sixstar::ui::Stage;
use sixstar::ui::{AskSite, Event, OpenBrowser, Platform};

use crate::{FakeCheck, Home, Run, Setup};

/// The system as a request names it.
fn system() -> &'static str {
    match Platform::THIS {
        Platform::Linux => "Linux",
        Platform::Windows => "Windows",
        Platform::MacOs => "macOS",
    }
}

/// `text` with each `%XX` pair read as a byte and the bytes read as UTF-8.
fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let hex = std::str::from_utf8(&bytes[at + 1..at + 3]).expect("hex digits");
            decoded.push(u8::from_str_radix(hex, 16).expect("a hex byte"));
            at += 3;
        } else {
            decoded.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(decoded).expect("UTF-8")
}

/// `address`'s query split at its `&`s and `=`s into decoded key and value pairs.
fn query(address: &str) -> Vec<(String, String)> {
    let (_, query) = address.split_once('?').expect("an address with a query");
    query
        .split('&')
        .map(|pair| {
            let (key, value) = pair.split_once('=').expect("a key and a value");
            (decode(key), decode(value))
        })
        .collect()
}

/// GitHub's answer and the browser: what GitHub says, how many times it was asked, and the
/// addresses the browser was handed.
#[derive(Clone)]
struct Stand {
    answer: Arc<Mutex<Option<u16>>>,
    opens: Arc<Mutex<Result<(), String>>>,
    asked: Arc<AtomicUsize>,
    addresses: Arc<Mutex<Vec<String>>>,
}

impl Stand {
    /// A stand-in that answers `answer` and opens the browser on every address.
    fn new(answer: Option<u16>) -> Self {
        Self {
            answer: Arc::new(Mutex::new(answer)),
            opens: Arc::new(Mutex::new(Ok(()))),
            asked: Arc::default(),
            addresses: Arc::default(),
        }
    }

    fn ask_site(&self) -> Arc<AskSite> {
        let stand = self.clone();
        Arc::new(move || {
            stand.asked.fetch_add(1, Ordering::SeqCst);
            *stand.answer.lock().expect("the answer")
        })
    }

    fn open_browser(&self) -> Arc<OpenBrowser> {
        let stand = self.clone();
        Arc::new(move |address: &str| {
            stand
                .addresses
                .lock()
                .expect("the addresses")
                .push(address.to_owned());
            stand.opens.lock().expect("whether a browser opens").clone()
        })
    }

    /// The setup that hands this stand-in to the launcher.
    fn setup(&self) -> Setup {
        Setup {
            ask_site: Some(self.ask_site()),
            open_browser: Some(self.open_browser()),
            ..Setup::default()
        }
    }

    fn set_answer(&self, answer: Option<u16>) {
        *self.answer.lock().expect("the answer") = answer;
    }

    fn refuse_browser(&self, why: &str) {
        *self.opens.lock().expect("whether a browser opens") = Err(why.to_owned());
    }

    fn allow_browser(&self) {
        *self.opens.lock().expect("whether a browser opens") = Ok(());
    }

    fn asked(&self) -> usize {
        self.asked.load(Ordering::SeqCst)
    }

    fn addresses(&self) -> Vec<String> {
        self.addresses.lock().expect("the addresses").clone()
    }
}

/// A launcher on `stand`'s outside things, its first screen shown and the system check answered.
fn started(home: &Home, stand: &Stand) -> Run {
    let mut run = Run::start_with(home, &FakeCheck::default(), stand.setup());
    run.until("the check answered", |screen| screen.check_answered);
    run
}

/// A question to GitHub that stays unanswered until the test lets it through: how many times it
/// was asked, and the gate.
#[derive(Clone, Default)]
struct Gate {
    asked: Arc<AtomicUsize>,
    open: Arc<(Mutex<bool>, Condvar)>,
}

impl Gate {
    fn wait(&self) -> Option<u16> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        let (lock, changed) = &*self.open;
        let mut open = lock.lock().expect("the gate");
        while !*open {
            open = changed.wait(open).expect("the gate");
        }
        Some(200)
    }

    fn release(&self) {
        let (lock, changed) = &*self.open;
        *lock.lock().expect("the gate") = true;
        changed.notify_all();
    }

    fn asked(&self) -> usize {
        self.asked.load(Ordering::SeqCst)
    }

    /// Waits for the stand-in GitHub to be asked at least once.
    fn wait_asked(&self) {
        let end = Instant::now() + Duration::from_secs(20);
        while self.asked() == 0 {
            assert!(Instant::now() < end, "GitHub was never asked");
            thread::sleep(Duration::from_millis(5));
        }
    }
}

/// A setup whose GitHub stands at `gate` and whose browser records the addresses it gets.
fn gated(gate: &Gate) -> (Setup, Arc<Mutex<Vec<String>>>) {
    let addresses: Arc<Mutex<Vec<String>>> = Arc::default();
    let opened = Arc::clone(&addresses);
    let waiting = gate.clone();
    let setup = Setup {
        ask_site: Some(Arc::new(move || waiting.wait())),
        open_browser: Some(Arc::new(move |address: &str| {
            opened
                .lock()
                .expect("the addresses")
                .push(address.to_owned());
            Ok(())
        })),
        ..Setup::default()
    };
    (setup, addresses)
}

/// G10: a press asks GitHub; 200, a redirect, 403, 429, 500 and no answer at all (a refused
/// connection and silence alike) open GitHub's form, and only 404, 410 and 451 open gtahub's.
#[test]
fn a_press_opens_github_unless_github_no_longer_has_the_repository() {
    for (answer, gtahub) in [
        (Some(200), false),
        (Some(302), false),
        (Some(403), false),
        (Some(429), false),
        (Some(500), false),
        (None, false),
        (Some(404), true),
        (Some(410), true),
        (Some(451), true),
    ] {
        let home = Home::new("request-site");
        let stand = Stand::new(answer);
        let mut run = started(&home, &stand);
        run.handle(Event::RequestBuild);
        let asking = run.until("asking", |screen| screen.request.asking);
        assert_eq!(asking.request.failed, None, "{answer:?}");
        let opened = run.until("opened", |screen| !screen.request.asking);
        assert_eq!(opened.request.failed, None, "{answer:?}");
        assert_eq!(stand.asked(), 1, "{answer:?}");
        let addresses = stand.addresses();
        assert_eq!(addresses.len(), 1, "{answer:?}");
        let expected = if gtahub {
            "https://git.gtahub.st/cloudy/sixstar/issues/new?title=Build%20request%3A%20&body="
        } else {
            "https://github.com/cld0x67/sixstar/issues/new?template=build-request.yml&system="
        };
        assert!(
            addresses[0].starts_with(expected),
            "{answer:?}: {}",
            addresses[0]
        );
    }
}

/// G10: the opened address carries the system and the card's model name, without its driver's
/// tag, encoded so that every character arrives whole, and nothing else of the computer.
#[cfg(any(target_os = "linux", windows))]
#[test]
fn a_press_names_only_the_system_and_the_card_encoded() {
    let driver_name = "AMD Radeon(TM) & \"X\" #1 ® (RADV NAVI31)";
    let model = "AMD Radeon(TM) & \"X\" #1 ®";
    for (answer, gtahub) in [(Some(200), false), (Some(404), true)] {
        let home = Home::new("request-card");
        let check = FakeCheck::default();
        *check.card.lock().expect("the card") =
            Some(crate::harness::card_named(Maker::Amd, driver_name));
        let stand = Stand::new(answer);
        let mut run = Run::start_with(&home, &check, stand.setup());
        run.until("the check answered", |screen| screen.check_answered);
        run.handle(Event::RequestBuild);
        let opened = run.until("opened", |screen| {
            !screen.request.asking && screen.request.failed.is_none()
        });
        assert!(!opened.request.asking);
        let addresses = stand.addresses();
        assert_eq!(addresses.len(), 1, "{answer:?}");
        let address = &addresses[0];
        let root = home.root.to_string_lossy().into_owned();
        for leaked in ["zebra", "stripes", "RADV", root.as_str()] {
            assert!(!address.contains(leaked), "{leaked}: {address}");
        }
        let pairs = query(address);
        if gtahub {
            let body = format!(
                "Link to the build or port:\n\nSystem: {}\nGraphics card: {model}\n\n\
                 Anything else?\n",
                system()
            );
            assert_eq!(
                pairs,
                [
                    ("title".to_owned(), "Build request: ".to_owned()),
                    ("body".to_owned(), body),
                ]
            );
        } else {
            assert_eq!(
                pairs,
                [
                    ("template".to_owned(), "build-request.yml".to_owned()),
                    ("system".to_owned(), system().to_owned()),
                    ("card".to_owned(), model.to_owned()),
                ]
            );
        }
    }
}

/// G10: a card that is not known leaves its parameter out of the address and its line out of the
/// body, as on macOS.
#[test]
fn a_request_without_a_known_card_leaves_the_card_out() {
    for (answer, gtahub) in [(Some(200), false), (Some(404), true)] {
        let home = Home::new("request-no-card");
        let stand = Stand::new(answer);
        let mut run = started(&home, &stand);
        run.handle(Event::RequestBuild);
        run.until("opened", |screen| {
            !screen.request.asking && screen.request.failed.is_none()
        });
        let addresses = stand.addresses();
        assert_eq!(addresses.len(), 1, "{answer:?}");
        let address = &addresses[0];
        assert!(!address.contains("card"), "{address}");
        let pairs = query(address);
        if gtahub {
            let body = format!(
                "Link to the build or port:\n\nSystem: {}\n\nAnything else?\n",
                system()
            );
            assert_eq!(
                pairs,
                [
                    ("title".to_owned(), "Build request: ".to_owned()),
                    ("body".to_owned(), body),
                ]
            );
        } else {
            assert_eq!(
                pairs,
                [
                    ("template".to_owned(), "build-request.yml".to_owned()),
                    ("system".to_owned(), system().to_owned()),
                ]
            );
        }
    }
}

/// G10: a second press while the question is out asks nothing more, and a closed window does not
/// wait for it.
#[test]
fn a_second_press_does_nothing_and_a_closed_window_does_not_wait() {
    let home = Home::new("request-double-press");
    let gate = Gate::default();
    let (setup, addresses) = gated(&gate);
    let mut run = Run::start_with(&home, &FakeCheck::default(), setup);
    run.until("the check answered", |screen| screen.check_answered);
    run.handle(Event::RequestBuild);
    run.until("asking", |screen| screen.request.asking);
    gate.wait_asked();
    run.handle(Event::RequestBuild);
    assert!(
        run.during(Duration::from_millis(100)).is_empty(),
        "a second press showed another screen"
    );
    assert_eq!(gate.asked(), 1, "a second press asked GitHub again");
    assert!(addresses.lock().expect("the addresses").is_empty());

    let asked = Instant::now();
    drop(run);
    let closing = asked.elapsed();
    assert!(closing < Duration::from_secs(5), "{closing:?}");
    gate.release();
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        if !addresses.lock().expect("the addresses").is_empty() {
            break;
        }
        assert!(
            Instant::now() < end,
            "the browser was never asked after the window closed"
        );
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(gate.asked(), 1);
    assert_eq!(addresses.lock().expect("the addresses").len(), 1);
}

/// G10: a Play pressed while the question is still out is answered without waiting for it.
#[cfg(any(target_os = "linux", windows))]
#[test]
fn play_does_not_wait_for_the_question() {
    let home = Home::new("request-play");
    let game = home.game_folder("my-game");
    let exe = home.exe("my-game/game.exe");
    let mut settings = home.settings();
    settings.game_folder = Some(game);
    settings.game_exe = Some(exe);
    settings
        .save(&home.folders().config)
        .expect("save the game's paths");
    let gate = Gate::default();
    let (setup, addresses) = gated(&gate);
    let mut run = Run::start_with(&home, &FakeCheck::default(), setup);
    run.until("ready", |screen| screen.stage == Stage::Ready);
    run.handle(Event::RequestBuild);
    run.until("asking", |screen| screen.request.asking);
    gate.wait_asked();
    run.handle(Event::Play);
    let played = run.until("Play answered", |screen| {
        matches!(
            screen.stage,
            Stage::Failed(_) | Stage::Blocked(_) | Stage::Getting(_)
        )
    });
    assert!(played.request.asking, "the question finished before Play");
    assert!(addresses.lock().expect("the addresses").is_empty());
    gate.release();
    let opened = run.until("opened", |screen| !screen.request.asking);
    assert_eq!(opened.request.failed, None);
    assert_eq!(addresses.lock().expect("the addresses").len(), 1);
    run.until("Play ended", |screen| {
        !matches!(screen.stage, Stage::Getting(_) | Stage::Running(_))
    });
}

/// G11: when no browser opens, the row names the site whose page was to open, and the next press
/// asks GitHub anew and clears the line.
#[test]
fn no_browser_opens_names_the_site_and_the_next_press_tries_again() {
    for (answer, site) in [(Some(200), Site::GitHub), (Some(404), Site::Gtahub)] {
        let home = Home::new("request-no-browser");
        let stand = Stand::new(answer);
        stand.refuse_browser("no browser here");
        let mut run = started(&home, &stand);
        run.handle(Event::RequestBuild);
        let opened = run.until("opened", |screen| !screen.request.asking);
        assert_eq!(opened.request.failed, Some(site), "{answer:?}");
        assert_eq!(stand.addresses().len(), 1);

        stand.allow_browser();
        stand.set_answer(Some(200));
        run.handle(Event::RequestBuild);
        let asking = run.until("asking again", |screen| screen.request.asking);
        assert_eq!(
            asking.request.failed, None,
            "the line goes at the next press"
        );
        let opened = run.until("opened again", |screen| !screen.request.asking);
        assert_eq!(opened.request.failed, None);
        let addresses = stand.addresses();
        assert_eq!(addresses.len(), 2);
        assert!(
            addresses[1].starts_with("https://github.com/cld0x67/sixstar/issues/new?"),
            "{}",
            addresses[1]
        );
    }
}

/// G10: the answer is asked anew at each press and kept nowhere: after 404 and then 200, the
/// second press opens GitHub's form.
#[test]
fn a_press_asks_github_anew_each_time() {
    let home = Home::new("request-again");
    let stand = Stand::new(Some(404));
    let mut run = started(&home, &stand);
    run.handle(Event::RequestBuild);
    run.until("gtahub opened", |screen| !screen.request.asking);
    stand.set_answer(Some(200));
    run.handle(Event::RequestBuild);
    let asking = run.until("asking again", |screen| screen.request.asking);
    assert_eq!(asking.request.failed, None);
    run.until("github opened", |screen| !screen.request.asking);
    assert_eq!(stand.asked(), 2);
    let addresses = stand.addresses();
    assert_eq!(addresses.len(), 2);
    assert!(addresses[0].starts_with("https://git.gtahub.st/cloudy/sixstar/issues/new?"));
    assert!(addresses[1].starts_with("https://github.com/cld0x67/sixstar/issues/new?"));
}

/// G10: the row works without a data folder.
#[test]
fn a_press_works_without_a_data_folder() {
    let home = Home::new("request-no-folders");
    let stand = Stand::new(Some(200));
    let setup = Setup {
        folders: Some(Err(FolderError::NoHome {
            folder: "config",
            variable: "HOME",
        })),
        ..stand.setup()
    };
    let mut run = Run::start_with(&home, &FakeCheck::default(), setup);
    run.until("the first screen", |_| true);
    run.handle(Event::RequestBuild);
    run.until("asking", |screen| screen.request.asking);
    let opened = run.until("opened", |screen| !screen.request.asking);
    assert_eq!(opened.request.failed, None);
    assert_eq!(stand.addresses().len(), 1);
}

/// G10: the row works while a game runs.
#[cfg(target_os = "linux")]
#[test]
fn a_press_works_while_a_game_runs() {
    let home = Home::new("request-game");
    crate::play::keep(&home, &crate::play::picked(&home));
    crate::play::say(&home, "stand-in.sh", "exec sleep 600");
    let stand = Stand::new(Some(200));
    let setup = Setup {
        ask_site: Some(stand.ask_site()),
        open_browser: Some(stand.open_browser()),
        ..crate::play::parts()
    };
    let mut run = Run::start_with(&home, &FakeCheck::default(), setup);
    crate::play::ready(&mut run);
    run.saves_read();
    run.handle(Event::Play);
    let playing = crate::play::running(&mut run, sixstar::ui::Phase::Starting);
    assert!(matches!(playing.stage, Stage::Running(_)));
    run.handle(Event::RequestBuild);
    let asking = run.until("asking", |screen| screen.request.asking);
    assert_eq!(asking.request.failed, None);
    let opened = run.until("opened", |screen| !screen.request.asking);
    assert_eq!(opened.request.failed, None);
    assert_eq!(stand.addresses().len(), 1);
    run.handle(Event::Stop);
    run.until("stopped", |screen| screen.stage == Stage::Stopped);
}
