//! What the game's window is connected through, and what the launcher learns about it.

use std::collections::BTreeSet;
use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use sixstar::engine::sandbox::{NotRestricted, Sandbox, WindowConnection};

use crate::compositor::{Answer, Compositor, Kwin};
use crate::fixture::{self, Fixture, Launcher, wait_until};
use crate::probe::{self, NESTED_QUESTIONS};

/// What the small compositor of the tests offers on its plain connection.
const PLAIN: &str = "ext_data_control_manager_v1 wl_compositor wp_security_context_manager_v1";

fn session_folder() -> PathBuf {
    format!("/run/user/{}", rustix::process::getuid().as_raw()).into()
}

/// Asks for the sockets of the session and for what the one the game gets offers.
fn questions() -> [String; 2] {
    let session = session_folder();
    [
        format!("list {}", session.display()),
        format!("offers {}", session.join("wayland-0").display()),
    ]
}

/// Runs a description to its end: what the launcher is told, then what the probe answers.
fn run(fixture: &Fixture, sandbox: &Sandbox) -> (WindowConnection, String) {
    let running = fixture.start(sandbox).unwrap();
    let window = running.window().clone();
    wait_until("the program ends", || running.try_wait().is_some());
    (window, fixture.answers())
}

/// A program that opens no window, as the one that makes the prefix, gets no socket of the session
/// and no name of one, also while the session is open.
#[test]
fn without_a_socket_the_program_gets_none_and_no_name_of_one() {
    let fixture = Fixture::new();
    fixture.open_session();
    let session = session_folder();
    let mut sandbox = fixture.sandbox(&[
        format!("list {}", session.display()),
        format!("unix {}", session.join("wayland-0").display()),
    ]);
    sandbox.wayland = None;
    let running = fixture.start(&sandbox).unwrap();
    assert_eq!(*running.window(), WindowConnection::None);
    wait_until("the program ends", || running.try_wait().is_some());
    assert_eq!(
        fixture.answers(),
        format!(
            "list {0} = \nunix {0}/wayland-0 = No such file or directory",
            session.display()
        )
    );
    let environment = fixture.inside(&["environment".to_owned()]);
    assert!(
        environment.contains("WAYLAND_DISPLAY=wayland-0"),
        "{environment}"
    );
    let mut without = fixture.sandbox(&["environment".to_owned()]);
    without.wayland = None;
    let environment = probe::answers(&fixture::text(fixture.run(&without)));
    assert!(!environment.contains("WAYLAND_DISPLAY"), "{environment}");
}

/// One socket is there, and it offers `offers`.
fn one_socket(offers: &str) -> String {
    let [sockets, offered] = questions();
    format!("{sockets} = wayland-0\n{offered} = {offers}")
}

#[test]
fn desktop_gives_the_game_one_connection_that_types_records_and_copies_nothing() {
    let fixture = Fixture::new();
    let _kwin = Kwin::start(&fixture);
    let (window, answers) = run(&fixture, &fixture.sandbox(&questions()));
    assert_eq!(window, WindowConnection::Restricted);
    let offered = answers
        .strip_prefix(&one_socket(""))
        .unwrap_or_else(|| panic!("{answers}"));
    let inside: BTreeSet<_> = offered.split(' ').map(ToOwned::to_owned).collect();
    let outside = BTreeSet::from_iter(probe::offers(&fixture.path("run/wayland-7")).unwrap());

    let missing: Vec<_> = outside.difference(&inside).map(String::as_str).collect();
    for dangerous in [
        "ext_data_control_manager_v1",
        "org_kde_kwin_fake_input",
        "wp_security_context_manager_v1",
        "zkde_screencast_unstable_v1",
    ] {
        assert!(missing.contains(&dangerous), "{dangerous}: {missing:?}");
    }
    for needed in [
        "wl_compositor",
        "wl_seat",
        "xdg_wm_base",
        "zwp_pointer_constraints_v1",
        "zwp_relative_pointer_manager_v1",
    ] {
        assert!(inside.contains(needed), "{needed}: {missing:?}");
    }
}

#[test]
fn game_gets_the_restricted_connection_and_not_the_plain_one_beside_it() {
    let fixture = Fixture::new();
    let _compositor = Compositor::start(&fixture, Answer::Restricts);
    assert_eq!(
        run(&fixture, &fixture.sandbox(&questions())),
        (WindowConnection::Restricted, one_socket("wl_compositor"))
    );
    let outside = fixture.outside(&[format!(
        "offers {}",
        fixture.path("run/wayland-7").display()
    )]);
    assert!(outside.ends_with(&format!(" = {PLAIN}")), "{outside}");
}

#[test]
fn desktop_without_a_restricted_connection_gives_the_plain_one_and_the_launcher_knows() {
    let cases = [
        (
            Answer::NotOffered,
            NotRestricted::NotOffered,
            "ext_data_control_manager_v1 wl_compositor",
        ),
        (
            Answer::Refuses,
            // The protocol's number for `invalid_metadata`, and the fourth object of the connection.
            NotRestricted::Refused {
                message: "Protocol error 3 on object wp_security_context_v1@4".to_owned(),
            },
            PLAIN,
        ),
        (
            Answer::RestrictsNothing,
            NotRestricted::StillOffers("ext_data_control_manager_v1".to_owned()),
            PLAIN,
        ),
        (Answer::NeverServes, NotRestricted::NoAnswer, PLAIN),
    ];
    for (answer, why, offers) in cases {
        let fixture = Fixture::new();
        let compositor = Compositor::start(&fixture, answer);
        assert_eq!(
            run(&fixture, &fixture.sandbox(&questions())),
            (WindowConnection::Plain(why), one_socket(offers)),
            "{answer:?}"
        );
        wait_until("a connection that nobody uses is closed", || {
            !compositor.has_restricted_connection()
        });
    }
}

/// A desktop whose restricted connection still offers one of these gives the game the plain one, and
/// the launcher says which interface it was.
#[test]
fn restricted_connection_that_still_types_records_or_copies_is_not_used() {
    let dangerous = [
        "ext_data_control_manager_v1",
        "ext_image_copy_capture_manager_v1",
        "hyprland_input_capture_manager_v1",
        "hyprland_toplevel_export_manager_v1",
        "org_kde_kwin_fake_input",
        "org_kde_kwin_remote_access_manager",
        "wp_security_context_manager_v1",
        "xx_input_method_manager_v2",
        "zkde_screencast_unstable_v1",
        "zwlr_data_control_manager_v1",
        "zwlr_export_dmabuf_manager_v1",
        "zwlr_screencopy_manager_v1",
        "zwlr_virtual_pointer_manager_v1",
        "zwp_input_method_manager_v2",
        "zwp_input_method_v1",
        "zwp_virtual_keyboard_manager_v1",
    ];
    let verdicts = dangerous.map(|interface| {
        let fixture = Fixture::new();
        let compositor = Compositor::start(&fixture, Answer::AlsoOffers(interface));
        let verdict = run(&fixture, &fixture.sandbox(&questions()));
        wait_until("a connection that nobody uses is closed", || {
            !compositor.has_restricted_connection()
        });
        (interface, verdict)
    });
    let expected = dangerous.map(|interface| {
        let why = NotRestricted::StillOffers(interface.to_owned());
        (interface, (WindowConnection::Plain(why), one_socket(PLAIN)))
    });
    assert_eq!(verdicts, expected);
}

/// The desktop falls silent in the middle, or never was one.
#[test]
fn start_never_waits_long_for_the_desktop() {
    let silent = Fixture::new();
    let _compositor = Compositor::start(&silent, Answer::FallsSilent);
    let start = Instant::now();
    let running = silent.start(&silent.sandbox(&[])).unwrap();
    assert!(start.elapsed() < Duration::from_secs(15));
    assert_eq!(
        *running.window(),
        WindowConnection::Plain(NotRestricted::NoAnswer)
    );

    let other = Fixture::new();
    other.open_session();
    let running = other.start(&other.sandbox(&[])).unwrap();
    assert!(
        matches!(
            running.window(),
            WindowConnection::Plain(NotRestricted::Refused { .. })
        ),
        "{:?}",
        running.window()
    );
}

#[test]
fn session_folder_that_takes_no_files_leaves_the_plain_connection() {
    let fixture = Fixture::new();
    let _compositor = Compositor::start(&fixture, Answer::Restricts);
    let folder = fixture.path("run");
    fs::set_permissions(&folder, Permissions::from_mode(0o500)).unwrap();
    let (window, answers) = run(&fixture, &fixture.sandbox(&questions()));
    fs::set_permissions(&folder, Permissions::from_mode(0o700)).unwrap();
    assert!(
        matches!(
            &window,
            WindowConnection::Plain(NotRestricted::Refused { message })
                if message.starts_with("Permission denied")
        ),
        "{window:?}"
    );
    assert_eq!(answers, one_socket(PLAIN));
}

/// The connection is there for as long as the sandbox and leaves nothing in the session's folder,
/// however either of the two ends.
#[test]
fn restricted_connection_ends_with_the_sandbox() {
    let fixture = Fixture::new();
    let compositor = Compositor::start(&fixture, Answer::Restricts);
    let stays = ["namespace".to_owned(), "stay".to_owned()];
    let speaks = || fixture.answers().contains("namespace");
    let closes = || {
        wait_until("the connection closes", || {
            !compositor.has_restricted_connection()
        });
        assert_eq!(fixture::names(fixture.path("run")), ["wayland-7"]);
    };

    let running = fixture.start(&fixture.sandbox(&stays)).unwrap();
    wait_until("the probe stays", speaks);
    assert!(compositor.has_restricted_connection());
    assert_eq!(fixture::names(fixture.path("run")), ["wayland-7"]);
    running.stop().unwrap();
    wait_until("the sandbox ends", || running.try_wait().is_some());
    closes();

    fs::remove_file(fixture.path("output")).unwrap();
    let mut launcher = Launcher(fixture.launcher(&[], &stays).spawn().unwrap());
    wait_until("the probe stays", speaks);
    assert!(compositor.has_restricted_connection());
    launcher.0.kill().unwrap();
    launcher.0.wait().unwrap();
    closes();

    // A file where the sandbox makes `HOME`, so its setup fails after the connection was made.
    fs::remove_dir(fixture.game().join("home")).unwrap();
    fs::write(fixture.game().join("home"), "").unwrap();
    fixture.start(&fixture.sandbox(&stays)).unwrap_err();
    closes();
}

#[test]
fn container_inside_the_sandbox_has_the_restricted_connection() {
    let fixture = Fixture::new();
    let _compositor = Compositor::start(&fixture, Answer::Restricts);
    let game = fixture.game();
    let mut sandbox = fixture.sandbox(&[format!("container {}", game.display())]);
    sandbox
        .environment
        .push((NESTED_QUESTIONS.into(), questions().join("\n").into()));
    assert_eq!(
        run(&fixture, &sandbox),
        (
            WindowConnection::Restricted,
            format!(
                "container {} = {}",
                game.display(),
                one_socket("wl_compositor").replace('\n', ", ")
            )
        )
    );
}
