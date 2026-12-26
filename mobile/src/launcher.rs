//! What the launcher does. The screen reads a [`View`] each frame and calls an action; the work
//! runs on threads of its own.

use crate::account::{self, Endpoints, Refused, SignedIn};
use crate::files::{self, Folders, Pins, Progress, Stopped};
use crate::i18n::tr;
use crate::{store, Platform};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard};

/// What the screen shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    pub version: String,
    /// The signed-in player's name.
    pub player: Option<String>,
    pub sign_in: SignIn,
    pub game: Game,
    /// The last failure, until the player's next action.
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum SignIn {
    #[default]
    Idle,
    /// Asking Microsoft for a code.
    Starting,
    /// The player types `code` at `url`.
    Code { code: String, url: String },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Game {
    /// This build can't prepare the game: it has no facts archive.
    #[default]
    Unavailable,
    Missing,
    Installing(Progress),
    Ready,
    /// The owner check before the game starts.
    Starting,
}

struct State {
    view: View,
    account: Option<SignedIn>,
}

struct Inner {
    state: Mutex<State>,
    folders: Folders,
    pins: Pins,
    endpoints: Endpoints,
    client_id: Option<String>,
    platform: Box<dyn Platform>,
    cancel_sign_in: Mutex<Arc<AtomicBool>>,
    cancel_install: AtomicBool,
    /// Asks the screen for a new frame.
    repaint: Box<dyn Fn() + Send + Sync>,
}

#[derive(Clone)]
pub struct Launcher(Arc<Inner>);

impl Launcher {
    pub fn new(
        folders: Folders,
        platform: Box<dyn Platform>,
        repaint: Box<dyn Fn() + Send + Sync>,
    ) -> Self {
        Self::with(
            folders,
            Pins::built_in(),
            Endpoints::live(),
            account::client_id(),
            platform,
            repaint,
        )
    }

    pub fn with(
        folders: Folders,
        pins: Pins,
        endpoints: Endpoints,
        client_id: Option<String>,
        platform: Box<dyn Platform>,
        repaint: Box<dyn Fn() + Send + Sync>,
    ) -> Self {
        let account = store::load(&folders.data);
        let view = View {
            version: pins.version.clone(),
            player: account.as_ref().map(|a| a.name.clone()),
            game: at_rest(&folders, &pins),
            ..View::default()
        };
        Self(Arc::new(Inner {
            state: Mutex::new(State { view, account }),
            folders,
            pins,
            endpoints,
            client_id,
            platform,
            cancel_sign_in: Mutex::default(),
            cancel_install: AtomicBool::new(false),
            repaint,
        }))
    }

    pub fn view(&self) -> View {
        self.0.lock().view.clone()
    }

    pub fn sign_in(&self) {
        let Some(client_id) = self.0.client_id.clone() else {
            return self.0.change(|v| v.error = Some(account::not_configured()));
        };
        let cancel = Arc::new(AtomicBool::new(false));
        {
            let mut state = self.0.lock();
            if state.view.sign_in != SignIn::Idle {
                return;
            }
            state.view.sign_in = SignIn::Starting;
            state.view.error = None;
            *self
                .0
                .cancel_sign_in
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = cancel.clone();
        }
        self.spawn(move |inner| {
            let stopped = || cancel.load(Relaxed);
            let result = account::device_code(&inner.endpoints, &client_id).and_then(|code| {
                inner.change(|v| {
                    if !stopped() {
                        v.sign_in = SignIn::Code {
                            code: code.user_code.clone(),
                            url: code.verification_uri.clone(),
                        };
                    }
                });
                account::wait_for_sign_in(&inner.endpoints, &client_id, &code, &stopped)
            });
            // A cancelled sign-in has left the screen, and another may be under way.
            let mut state = inner.lock();
            if stopped() {
                return;
            }
            state.view.sign_in = SignIn::Idle;
            match result {
                Ok(Some(account)) => {
                    state.view.player = Some(account.name.clone());
                    state.view.error = store::save(&inner.folders.data, &account).err();
                    state.account = Some(account);
                }
                Ok(None) => {}
                Err(e) => state.view.error = Some(e),
            }
        });
    }

    pub fn cancel_sign_in(&self) {
        // Under the state's lock, so a sign-in finishing now is either kept whole or dropped.
        let mut state = self.0.lock();
        self.0
            .cancel_sign_in
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .store(true, Relaxed);
        state.view.sign_in = SignIn::Idle;
    }

    pub fn sign_out(&self) {
        let mut state = self.0.lock();
        if matches!(state.view.game, Game::Installing(_) | Game::Starting) {
            return;
        }
        state.view.error = store::delete(&self.0.folders.data).err();
        state.account = None;
        state.view.player = None;
    }

    pub fn open(&self, url: &str) {
        if let Err(e) = self.0.platform.open_url(url) {
            self.0.change(|v| v.error = Some(e));
        }
    }

    pub fn install(&self) {
        let Some(mut account) = self.begin(Game::Installing(Progress::default())) else {
            return;
        };
        self.0.cancel_install.store(false, Relaxed);
        self.spawn(move |inner| {
            let result = inner
                .owner(&mut account)
                .map_err(Stopped::Failed)
                .and_then(|_| {
                    files::install(&inner.folders, &inner.pins, &inner.cancel_install, &|p| {
                        inner.change(|v| v.game = Game::Installing(p));
                    })
                });
            inner.change(|v| {
                v.game = at_rest(&inner.folders, &inner.pins);
                if let Err(Stopped::Failed(e)) = result {
                    v.error = Some(e);
                }
            });
        });
    }

    pub fn cancel_install(&self) {
        self.0.cancel_install.store(true, Relaxed);
    }

    pub fn play(&self) {
        let Some(mut account) = self.begin(Game::Starting) else {
            return;
        };
        self.spawn(move |inner| {
            let started = inner
                .owner(&mut account)
                .and_then(|online| inner.start(&account, online));
            inner.change(|v| {
                v.game = at_rest(&inner.folders, &inner.pins);
                v.error = started.err();
            });
        });
    }

    /// Takes the game to `next` for the signed-in account, or None when something else runs or
    /// nobody is signed in.
    fn begin(&self, next: Game) -> Option<SignedIn> {
        let mut state = self.0.lock();
        let account = state.account.clone()?;
        if !matches!(state.view.game, Game::Missing | Game::Ready) {
            return None;
        }
        state.view.game = next;
        state.view.error = None;
        Some(account)
    }

    fn spawn(&self, work: impl FnOnce(&Inner) + Send + 'static) {
        let inner = self.0.clone();
        std::thread::spawn(move || {
            work(&inner);
            (inner.repaint)();
        });
    }
}

/// Where the game stands while nothing runs.
fn at_rest(folders: &Folders, pins: &Pins) -> Game {
    if files::ready(folders, pins) {
        Game::Ready
    } else if files::has_facts(folders, pins) {
        Game::Missing
    } else {
        Game::Unavailable
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn change(&self, change: impl FnOnce(&mut View)) {
        change(&mut self.lock().view);
        (self.repaint)();
    }

    /// The owner gate ([`account::may_play`]), keeping what it renewed.
    fn owner(&self, account: &mut SignedIn) -> Result<bool, String> {
        let answer = account::may_play(&self.endpoints, self.client_id.as_deref(), account);
        let mut state = self.lock();
        if let Err(Refused::SignInAgain(e)) = answer {
            state.account = None;
            state.view.player = None;
            store::delete(&self.folders.data)?;
            return Err(e);
        }
        state.view.player = Some(account.name.clone());
        state.account = Some(account.clone());
        let saved = store::save(&self.folders.data, account);
        match answer {
            Ok(online) => saved.map(|()| online),
            Err(Refused::Other(e) | Refused::SignInAgain(e)) => Err(e),
        }
    }

    fn start(&self, account: &SignedIn, online: bool) -> Result<(), String> {
        let (game, home) = (self.folders.game(), self.folders.home());
        for dir in [&game, &home] {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let path = |p: std::path::PathBuf| p.to_string_lossy().into_owned();
        let mut args = vec![
            "--resources".into(),
            path(self.folders.resources(&self.pins.version)),
            "--home".into(),
            path(home),
            "--game-dir".into(),
            path(game),
        ];
        if online {
            args.push("--session-file".into());
            args.push(path(account::write_session(
                &self.folders.sessions(),
                account,
            )?));
        } else {
            args.extend(["--name".into(), account.name.clone()]);
        }
        self.platform.start_game(&args)
    }
}

/// What a platform says when the app was built without the game in it.
pub fn no_game() -> String {
    tr("This build of the launcher doesn't have the game in it yet.")
}

#[cfg(test)]
mod tests;
