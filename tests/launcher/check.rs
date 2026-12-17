//! The system check runs at every start and whenever the window comes back to the front, and the
//! first thing that stops the game stands beside Play (C1-d).

use sixstar::engine::hardware::{Maker, NamespaceRule, Problem, SOUND_PROGRAMS, Sandbox};
use sixstar::engine::state::Settings;
use sixstar::ui::Stage;

use crate::desk::Desk;
use crate::{FakeCheck, Home, Run};

fn checked(stage: &Stage) -> bool {
    *stage != Stage::Checking
}

fn pipewire_missing() -> Problem {
    Problem::MissingProgram {
        program: "pipewire",
        package: Some("pipewire"),
    }
}

#[test]
fn play_waits_for_the_first_check() {
    let home = Home::new("checking");
    let check = FakeCheck::default();
    let problems = std::sync::Arc::clone(&check.problems);
    // The check cannot answer while the test holds what it answers with.
    let held = problems.lock().expect("hold the check");
    let mut run = Run::start(&home, &check);
    assert_eq!(run.next().stage, Stage::Checking);
    drop(held);
    let screen = run.until("the check answered", |screen| checked(&screen.stage));
    assert_eq!(screen.stage, Stage::Ready);
}

#[test]
fn the_first_blocking_problem_stands_beside_play_and_advice_lets_play() {
    let home = Home::new("blocking");
    let check = FakeCheck::finding(vec![
        Problem::NoNtsync { old_kernel: false },
        Problem::NoGraphicsDriver {
            maker: Maker::Nvidia,
            installed: false,
            package: Some("nvidia-open-dkms"),
            headers: Some("linux-zen-headers".to_owned()),
        },
        pipewire_missing(),
    ]);
    let mut run = Run::start(&home, &check);
    let screen = run.until("the check answered", |screen| checked(&screen.stage));
    assert_eq!(
        screen.stage,
        Stage::Blocked(
            "Your NVIDIA card has no driver the game can use. Install the nvidia-open-dkms and \
             linux-zen-headers packages."
                .to_owned()
        )
    );

    // Only advice left: it shows, and Play stays usable.
    *check.problems.lock().expect("the problems") = vec![Problem::NoNtsync { old_kernel: true }];
    run.launcher.came_to_front();
    let screen = run.until("the second check answered", |screen| {
        matches!(screen.stage, Stage::Advised(_))
    });
    assert_eq!(
        screen.stage,
        Stage::Advised(
            "The game runs faster on Linux 6.14 or newer. Install your system's updates to get it."
                .to_owned()
        )
    );
}

/// Inside Flatpak Steam's sandbox its own sentence stands beside Play, and not the Wayland
/// session's or a missing program's, though the session and the sound programs are gone too.
#[test]
fn a_flatpak_sandbox_is_named_beside_play_before_what_the_sandbox_lacks() {
    let mut desk = Desk::new();
    desk.write(
        ".flatpak-info",
        "[Application]\nname=com.valvesoftware.Steam\n",
    );
    desk.computer.wayland_display = None;
    for program in SOUND_PROGRAMS {
        desk.remove(&format!("usr/bin/{program}"));
    }
    let problems = desk.problems();
    assert_eq!(problems, [Problem::FlatpakSandbox { steam: true }]);

    let home = Home::new("flatpak");
    let check = FakeCheck::finding(problems);
    let mut run = Run::start(&home, &check);
    let screen = run.until("the check answered", |screen| checked(&screen.stage));
    assert_eq!(
        screen.stage,
        Stage::Blocked(
            "Sixstar runs inside Flatpak Steam's sandbox, where it can't build its own: start \
             Sixstar outside Flatpak."
                .to_owned()
        )
    );
}

#[test]
fn a_problem_fixed_meanwhile_unblocks_play_when_the_window_comes_back() {
    let home = Home::new("front");
    let check = FakeCheck::finding(vec![pipewire_missing()]);
    let mut run = Run::start(&home, &check);
    let screen = run.until("the check answered", |screen| checked(&screen.stage));
    assert_eq!(
        screen.stage,
        Stage::Blocked("The game's sound needs pipewire. Install the pipewire package.".to_owned())
    );
    assert_eq!(check.asked().len(), 1);

    check.problems.lock().expect("the problems").clear();
    run.launcher.came_to_front();
    let screen = run.until("the check ran again", |screen| screen.stage == Stage::Ready);
    assert_eq!(screen.stage, Stage::Ready);
    assert_eq!(check.asked().len(), 2);
}

#[test]
fn with_the_sandbox_off_the_sandbox_is_not_asked_about() {
    let home = Home::new("sandbox-off");
    let mut settings = Settings::default();
    settings.sandbox_off = true;
    settings
        .save(&home.folders().config)
        .expect("turn the sandbox off");
    let check = FakeCheck::default();
    let mut run = Run::start(&home, &check);
    run.until("the check answered", |screen| checked(&screen.stage));
    let asked = check.asked();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].sandbox, Sandbox::Off, "{:?}", run.log);
    assert_eq!(check.trials(), 0, "the sandbox was tried");
}

#[test]
fn with_the_sandbox_on_it_is_tried_for_the_check() {
    let home = Home::new("sandbox-on");
    let check = FakeCheck::default();
    let mut run = Run::start(&home, &check);
    run.until("the check answered", |screen| checked(&screen.stage));
    let asked = check.asked();
    assert_eq!(asked[0].sandbox, Sandbox::Works);
    assert_eq!(asked[0].data_folder, home.folders().data);
    assert_eq!(check.trials(), 1);
}

#[test]
fn the_sandbox_fix_named_is_the_one_for_the_system() {
    let home = Home::new("namespaces");
    let check = FakeCheck::finding(vec![Problem::NamespacesForbidden {
        message: "bwrap: setting up uid map: Permission denied".to_owned(),
        rule: NamespaceRule::AppArmor,
    }]);
    let mut run = Run::start(&home, &check);
    let screen = run.until("the check answered", |screen| checked(&screen.stage));
    assert_eq!(
        screen.stage,
        Stage::Blocked(
            "Your system doesn't let Sixstar build its sandbox. Ubuntu allows it only for \
             programs named in AppArmor: the README's Ubuntu section shows the command and what \
             it costs."
                .to_owned()
        )
    );
}
