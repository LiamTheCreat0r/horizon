//! What is the app's part on an iPhone. An iPhone's app can't start another program, so the game
//! comes in the app as a library (ios/rust/horizon-ios) and Play runs it in the launcher's own
//! process: it takes the screen over, and ending it ends the app. The launcher keeps a version
//! folder that stands for that game: a developer's own build, as on Android.
use crate::backend;
use crate::i18n::tr;
use objc2::{class, msg_send, runtime::AnyObject};
use std::ffi::{c_char, c_int, c_void, CString, OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use std::{fs, io};

const GAME: &str = "Frameworks/libhorizon_ios.dylib";
/// Beside the app's program: which game it is, written by the build.
const ABOUT: &str = "horizon-game.json";
/// The prepared Minecraft files in the launcher's folder, kept when the app brings a newer game.
const RESOURCES: &str = "resources";

static PLAYING: AtomicBool = AtomicBool::new(false);

/// Whether the game has the screen: the launcher under it draws nothing more.
pub fn playing() -> bool {
    PLAYING.load(Ordering::Relaxed)
}

/// Whether the app was started with `HORIZON_LAUNCHER_PLAY=1`, to press Play by itself: a
/// computer that tests the app can set it, and has no finger. True once.
pub fn plays_at_start() -> bool {
    static ASKED: AtomicBool = AtomicBool::new(false);
    std::env::var_os("HORIZON_LAUNCHER_PLAY").is_some_and(|v| v == "1")
        && !ASKED.swap(true, Ordering::Relaxed)
}

#[derive(serde::Deserialize)]
struct About {
    /// The commit it is built from.
    revision: String,
    /// A developer's app, which plays single-player worlds without an account.
    #[serde(default)]
    offline: bool,
}

fn app() -> Result<PathBuf, String> {
    let program = std::env::current_exe().map_err(|e| e.to_string())?;
    Ok(program.parent().unwrap_or(&program).to_owned())
}

/// Puts the app's game among the versions, and has the launcher play it. For the start, before
/// any other thread reads the environment. An app without a game is left as it is.
pub fn start() -> Result<(), String> {
    let app = app()?;
    if !app.join(GAME).is_file() {
        return Ok(());
    }
    let about = fs::read(app.join(ABOUT)).map_err(|e| format!("{ABOUT}: {e}"))?;
    let about: About = serde_json::from_slice(&about).map_err(|e| format!("{ABOUT}: {e}"))?;
    if about.offline {
        std::env::set_var(crate::developer_offline::ENV, "1");
    }
    let tag = version(&about.revision)?;
    let mut settings = backend::Settings::load();
    if settings.selected.as_deref() != Some(&tag) || settings.install_new_versions != Some(false) {
        settings.selected = Some(tag.clone());
        // Versions for other systems, whose programs don't run here.
        settings.install_new_versions = Some(false);
        settings.save()?;
    }
    // Those of the app's earlier games: none of them can be played any more.
    for old in backend::installed() {
        if old != tag && crate::developer_install::is_developer(&old) {
            let _ = fs::remove_dir_all(backend::version_dir(&old));
        }
    }
    Ok(())
}

/// The version folder of the app's game, made if there is none.
fn version(revision: &str) -> Result<String, String> {
    let tag = format!("developer-{revision}");
    let dir = backend::version_dir(&tag);
    if !dir.join(backend::COMPLETE).is_file() {
        let said = |e: io::Error| format!("{}: {e}", dir.display());
        // What a stopped attempt left.
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).map_err(said)?;
        let write = |name: &str, text: &str| fs::write(dir.join(name), text).map_err(said);
        write(
            "developer.json",
            &format!("{{\"revision\":\"{revision}\"}}"),
        )?;
        write(backend::CLIENT, "")?;
        let resources = backend::resources(&tag);
        let (parent, name) = resources
            .parent()
            .zip(resources.file_name())
            .ok_or("The version has no resources folder.")?;
        fs::create_dir_all(parent).map_err(said)?;
        fs::create_dir_all(backend::data_dir().join(RESOURCES).join(name)).map_err(said)?;
        // Relative, since an update of the app moves its folders: up from horizon-client, .local,
        // the version and versions.
        let shared = Path::new("../../../..").join(RESOURCES).join(name);
        symlink(shared, &resources).map_err(said)?;
        write(backend::COMPLETE, "")?;
    }
    Ok(tag)
}

/// The computed tables of the app's Minecraft version, beside the app's program. They came with
/// the app: nothing publishes them yet (docs/prepare-without-java.md).
fn facts(version: &str) -> Result<PathBuf, String> {
    let facts = app()?.join(format!("horizon-facts-{version}.zip"));
    facts.is_file().then_some(facts).ok_or_else(|| {
        tr("This app can't get the game ready on the phone: it was built without the prepared tables.")
            .into()
    })
}

/// Downloads the player's Minecraft files and prepares them for `tag`.
pub(crate) fn prepare(tag: &str, log: &dyn Fn(String), cancel: &AtomicBool) -> Result<(), String> {
    backend::set_prepare_step(backend::PrepareStep::Files);
    let lock = serde_json::from_str(include_str!("../../research-lock.json"));
    let pins = lock
        .ok()
        .and_then(|lock| crate::sources::Pins::read(&lock))
        .ok_or("research-lock.json doesn't pin the Minecraft files")?;
    // Before the download: without them it would be for nothing.
    let facts = facts(&pins.version)?;
    let minecraft = backend::data_dir().join("minecraft");
    let fetch = |url: &str| crate::downloads::install_metadata_with(url, cancel);
    // Only for an account that owns the game, a developer's app too.
    backend::download_owned(&pins, &minecraft, &fetch, cancel, log)?;
    if cancel.load(Ordering::Acquire) {
        return Err(backend::prepare_job::cancelled());
    }
    backend::set_prepare_step(backend::PrepareStep::Prepare);
    // Where the version's link points ([`version`]).
    let resources = backend::resources(tag);
    let name = resources
        .file_name()
        .ok_or("The version has no resources folder.")?;
    let out = backend::data_dir().join(RESOURCES).join(name);
    crate::phone_files::assemble(
        &crate::phone_files::Sources {
            facts: &facts,
            minecraft: &minecraft,
            version: &pins.version,
        },
        &out,
        log,
        &|| cancel.load(Ordering::Acquire),
    )?;
    // The prepared files hold all that the game reads: the downloads would only double the space.
    let _ = fs::remove_dir_all(&minecraft);
    Ok(())
}

/// It never returns.
type Run = unsafe extern "C" fn(c_int, *const *const c_char);

fn load() -> Result<Run, String> {
    let game = app()?.join(GAME);
    let path = CString::new(game.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
    // SAFETY: plain calls with NUL-terminated names; `horizon_ios_run` has this signature, and
    // the library is never unloaded.
    unsafe {
        let library = libc::dlopen(path.as_ptr(), libc::RTLD_NOW);
        let run = if library.is_null() {
            library
        } else {
            libc::dlsym(library, c"horizon_ios_run".as_ptr())
        };
        if run.is_null() {
            let why = libc::dlerror();
            return Err(if why.is_null() {
                format!("{} has no game in it.", game.display())
            } else {
                std::ffi::CStr::from_ptr(why).to_string_lossy().into_owned()
            });
        }
        Ok(std::mem::transmute::<*mut c_void, Run>(run))
    }
}

extern "C" {
    fn CFRunLoopGetMain() -> *mut c_void;
    fn CFRunLoopPerformBlock(run_loop: *mut c_void, mode: *const c_void, block: *mut c_void);
    fn CFRunLoopWakeUp(run_loop: *mut c_void);
    static kCFRunLoopDefaultMode: *const c_void;
}

/// Hands the screen to the game of `command`, started with `args`, instead of starting a process. It only returns when
/// the game can't be loaded: the start's thread then waits for the end of the app.
pub(crate) fn play(command: &Command, args: Vec<OsString>) -> io::Result<std::process::Child> {
    let run = load().map_err(io::Error::other)?;
    let args: Vec<CString> = args
        .iter()
        .map(|arg| CString::new(arg.as_bytes()))
        .collect::<Result<_, _>>()?;
    let environment: Vec<(OsString, Option<OsString>)> = command
        .get_envs()
        .map(|(name, value)| (name.to_owned(), value.map(OsStr::to_owned)))
        .collect();
    let folder = command.get_current_dir().map(Path::to_owned);
    let game = block2::RcBlock::new(move || {
        PLAYING.store(true, Ordering::Relaxed);
        if let Some(folder) = &folder {
            let _ = std::env::set_current_dir(folder);
        }
        for (name, value) in &environment {
            match value {
                Some(value) => std::env::set_var(name, value),
                None => std::env::remove_var(name),
            }
        }
        let pointers: Vec<_> = args.iter().map(|arg| arg.as_ptr()).collect();
        // SAFETY: on the main thread of the running app, once, with that many valid strings.
        unsafe { run(pointers.len() as c_int, pointers.as_ptr()) }
    });
    wait_until_in_front();
    on_main_loop(&game);
    loop {
        std::thread::park();
    }
}

/// Runs `block` on the main thread between the run loop's other work, not in a callout of UIKit's
/// or of the main queue: the game turns this loop itself from there on, and both must go on being
/// served.
fn on_main_loop(block: &block2::RcBlock<dyn Fn()>) {
    // SAFETY: the run loop copies the block.
    unsafe {
        let main = CFRunLoopGetMain();
        CFRunLoopPerformBlock(
            main,
            kCFRunLoopDefaultMode,
            block2::RcBlock::as_ptr(block).cast(),
        );
        CFRunLoopWakeUp(main);
    }
}

/// Waits until iOS has had the app in front for a moment. Loading keeps the main thread busy, and
/// a game that begins while the app is still being brought to the front (`plays_at_start`), or
/// behind another app, gets no touches, and iOS may refuse it the sound.
fn wait_until_in_front() {
    const LOOK_EVERY: Duration = Duration::from_millis(100);
    const LOOKS: u32 = 5;
    let mut in_front = 0;
    while in_front < LOOKS {
        let (tx, rx) = std::sync::mpsc::channel();
        on_main_loop(&block2::RcBlock::new(move || {
            // SAFETY: a `UIApplication` property with its documented type, read on the main thread.
            let state: isize = unsafe {
                let app: *mut AnyObject = msg_send![class!(UIApplication), sharedApplication];
                msg_send![app, applicationState]
            };
            // UIApplicationStateActive.
            let _ = tx.send(state == 0);
        }));
        in_front = if rx.recv() == Ok(true) {
            in_front + 1
        } else {
            0
        };
        std::thread::sleep(LOOK_EVERY);
    }
}
