use super::*;
use crate::testing::{folders, Server};
use crate::ui;
use egui_kittest::{kittest::Queryable as _, Harness};
use serde_json::{json, Value};
use std::path::Path;
use std::time::{Duration, Instant};

/// Records what the launcher asks of the system.
#[derive(Clone, Default)]
struct Phone {
    opened: Arc<Mutex<Vec<String>>>,
    started: Arc<Mutex<Vec<Vec<String>>>>,
}

impl Platform for Phone {
    fn open_url(&self, url: &str) -> Result<(), String> {
        self.opened.lock().unwrap().push(url.into());
        Ok(())
    }
    fn start_game(&self, args: &[String]) -> Result<(), String> {
        self.started.lock().unwrap().push(args.to_vec());
        Ok(())
    }
}

struct Setup {
    server: Server,
    pins: Pins,
    dir: tempfile::TempDir,
    phone: Phone,
}

impl Setup {
    fn new() -> Self {
        let server = Server::start();
        server.owner();
        let pins = server.game();
        Self {
            server,
            pins,
            dir: tempfile::tempdir().unwrap(),
            phone: Phone::default(),
        }
    }

    fn folders(&self) -> Folders {
        folders(self.dir.path())
    }

    fn launcher(&self) -> Launcher {
        Launcher::with(
            self.folders(),
            self.pins.clone(),
            self.server.endpoints(),
            Some("test-app".into()),
            Box::new(self.phone.clone()),
            Box::new(|| {}),
        )
    }

    /// A launcher where Alex signed in `age` seconds ago.
    fn signed_in(&self, owns: bool, age: u64) -> Launcher {
        store::save(&self.folders().data, &SignedIn::sample(owns, age)).unwrap();
        self.launcher()
    }

    fn started(&self) -> Vec<Vec<String>> {
        self.phone.started.lock().unwrap().clone()
    }
}

fn until(launcher: &Launcher, what: &str, done: impl Fn(&View) -> bool) -> View {
    let start = Instant::now();
    loop {
        let view = launcher.view();
        if done(&view) {
            return view;
        }
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "no {what}: {view:?}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn idle(view: &View) -> bool {
    !matches!(view.game, Game::Installing(_) | Game::Starting)
}

fn argument<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    let at = args.iter().position(|a| a == name)?;
    args.get(at + 1).map(String::as_str)
}

/// The whole way, by the buttons a player presses.
#[test]
fn a_player_signs_in_downloads_and_plays() {
    let setup = Setup::new();
    setup
        .server
        .first("/token", 400, json!({"error": "authorization_pending"}));
    let launcher = setup.launcher();
    let shown = launcher.clone();
    let mut screen = Harness::builder().with_size([390.0, 780.0]).build_ui_state(
        move |ui, drawn: &mut bool| {
            // Fonts are there from the frame after they are set.
            if std::mem::replace(drawn, true) {
                ui::show(ui, &shown, egui::Margin::ZERO);
            } else {
                ui::setup(ui.ctx());
            }
        },
        false,
    );
    let mut press = |label: &str| {
        screen.run_steps(3);
        screen.get_by_label(label).click();
        screen.run_steps(3);
    };

    press("Sign in with Microsoft");
    let view = until(&launcher, "code", |v| {
        matches!(v.sign_in, SignIn::Code { .. })
    });
    let SignIn::Code { code, .. } = view.sign_in else {
        unreachable!()
    };
    assert_eq!(code, "ABCD1234");
    press("Open the Microsoft page");
    assert_eq!(
        *setup.phone.opened.lock().unwrap(),
        ["https://www.microsoft.com/link"]
    );
    let view = until(&launcher, "account", |v| v.player.is_some());
    assert_eq!(view.player.as_deref(), Some("Alex"));
    assert_eq!(view.game, Game::Missing);

    press("Download");
    let view = until(&launcher, "files", idle);
    assert_eq!((view.game, view.error), (Game::Ready, None));
    let resources = setup.folders().resources("9.9");
    let read = |name: &str| std::fs::read_to_string(resources.join(name)).unwrap();
    assert_eq!(read("assets/minecraft/textures/stone.png"), "stone");
    assert_eq!(read("assets/minecraft/sounds/b.ogg"), "a sound");
    assert_eq!(read("facts.json"), "{}");

    press("Play");
    until(&launcher, "start", idle);
    let started = setup.started();
    assert_eq!(started.len(), 1);
    assert_eq!(
        argument(&started[0], "--resources").map(Path::new),
        Some(resources.as_path())
    );
    let session = argument(&started[0], "--session-file").unwrap();
    let session: Value = serde_json::from_slice(&std::fs::read(session).unwrap()).unwrap();
    assert_eq!(
        session,
        json!({"name": "Alex", "uuid": "00000001", "access_token": "mc-named",
               "user_type": "msa", "xuid": "42"})
    );
    assert!(
        !started[0].iter().any(|arg| arg.contains("mc-named")),
        "a token is on the command line"
    );
    // The next start of the app finds everything as it was left.
    let view = setup.launcher().view();
    assert_eq!(
        (view.player.as_deref(), view.game),
        (Some("Alex"), Game::Ready)
    );
}

#[test]
fn an_account_without_the_game_cannot_sign_in() {
    let setup = Setup::new();
    setup
        .server
        .json("/entitlements/mcstore", 200, json!({"items": []}));
    let launcher = setup.launcher();
    launcher.sign_in();
    let view = until(&launcher, "refusal", |v| v.error.is_some());
    assert_eq!(view.player, None);
    assert!(view.error.unwrap().contains("doesn't own"));
    assert_eq!(setup.launcher().view().player, None);
}

#[test]
fn an_app_mojang_has_not_approved_says_so() {
    let setup = Setup::new();
    setup
        .server
        .json("/authentication/login_with_xbox", 403, json!({}));
    let launcher = setup.launcher();
    launcher.sign_in();
    let view = until(&launcher, "refusal", |v| v.error.is_some());
    assert!(view.error.unwrap().contains("not approved"));
    assert!(setup.server.asked("/launcher/login").is_empty());
}

#[test]
fn a_cancelled_sign_in_signs_nobody_in() {
    let setup = Setup::new();
    let launcher = setup.launcher();
    launcher.sign_in();
    until(&launcher, "code", |v| {
        matches!(v.sign_in, SignIn::Code { .. })
    });
    launcher.cancel_sign_in();
    // Longer than the poll interval, after which the token would be there.
    std::thread::sleep(Duration::from_millis(1500));
    let view = launcher.view();
    assert_eq!((view.player, view.sign_in), (None, SignIn::Idle));
}

#[test]
fn an_account_that_stopped_owning_the_game_gets_no_files() {
    let setup = Setup::new();
    setup
        .server
        .json("/entitlements/mcstore", 200, json!({"items": []}));
    let launcher = setup.signed_in(true, 2 * 86_400);
    launcher.install();
    let view = until(&launcher, "refusal", idle);
    assert_eq!(view.game, Game::Missing);
    assert!(view.error.unwrap().contains("doesn't own"));
    assert!(setup.server.asked("/client.jar").is_empty());
}

#[test]
fn a_sign_in_microsoft_ended_asks_for_a_new_one() {
    let setup = Setup::new();
    setup
        .server
        .json("/token", 400, json!({"error": "invalid_grant"}));
    let launcher = setup.signed_in(true, 2 * 86_400);
    launcher.install();
    let view = until(&launcher, "refusal", idle);
    assert_eq!(view.player, None);
    assert!(view.error.unwrap().contains("Sign in again"));
}

#[test]
fn an_owner_without_a_network_plays_offline_and_others_do_not() {
    for owns in [true, false] {
        let mut setup = Setup::new();
        let launcher = setup.signed_in(true, 0);
        launcher.install();
        until(&launcher, "files", |v| v.game == Game::Ready);
        // From here on nothing answers.
        setup.server.url = "http://127.0.0.1:1".into();
        let launcher = setup.signed_in(owns, 2 * 86_400);
        launcher.play();
        let view = until(&launcher, "start", idle);
        let started = setup.started();
        if owns {
            assert_eq!(argument(&started[0], "--name"), Some("Alex"));
            assert_eq!(argument(&started[0], "--session-file"), None);
        } else {
            assert!(started.is_empty());
            assert!(view.error.is_some());
        }
    }
}

#[test]
fn a_damaged_download_is_refused_and_the_next_one_goes_on() {
    let setup = Setup::new();
    let index = setup.server.current("/index.json");
    setup.server.page("/index.json", 200, "damaged");
    let launcher = setup.signed_in(true, 0);
    launcher.install();
    let view = until(&launcher, "failure", idle);
    assert_eq!(view.game, Game::Missing);
    assert!(view.error.unwrap().contains("damaged"));

    setup.server.page("/index.json", 200, index);
    launcher.install();
    let view = until(&launcher, "files", idle);
    assert_eq!((view.game, view.error), (Game::Ready, None));
    assert_eq!(setup.server.asked("/client.jar").len(), 1);
}

#[test]
fn a_build_without_tables_offers_no_download() {
    let mut setup = Setup::new();
    let facts = setup.pins.facts.take();
    assert_eq!(setup.signed_in(true, 0).view().game, Game::Unavailable);
    // One the player copied in will do.
    assert!(facts.is_some());
    let shared = setup.folders().shared;
    std::fs::create_dir_all(&shared).unwrap();
    std::fs::write(shared.join("horizon-facts-9.9.zip"), "zip").unwrap();
    assert_eq!(setup.launcher().view().game, Game::Missing);
}

/// A finger rolls a few points as it presses, and rests longer than a mouse click.
#[test]
fn a_finger_presses_a_button_without_holding_still() {
    let setup = Setup::new();
    let launcher = setup.launcher();
    let shown = launcher.clone();
    let mut screen = Harness::builder().with_size([390.0, 780.0]).build_ui_state(
        move |ui, drawn: &mut bool| {
            if std::mem::replace(drawn, true) {
                ui::show(ui, &shown, egui::Margin::ZERO);
            } else {
                ui::setup(ui.ctx());
            }
        },
        false,
    );
    screen.run_steps(3);
    let at = screen
        .get_by_label("Sign in with Microsoft")
        .rect()
        .center();
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    screen.event(egui::Event::PointerMoved(at));
    screen.event(button(at, true));
    screen.step();
    let mut finger = at;
    // 1.2 s, rolling 10 points.
    for _ in 0..10 {
        finger.y += 1.0;
        screen.event(egui::Event::PointerMoved(finger));
        screen.run_steps(8);
    }
    screen.event(button(finger, false));
    screen.event(egui::Event::PointerGone);
    screen.run_steps(2);
    assert_ne!(launcher.view().sign_in, SignIn::Idle);
}
