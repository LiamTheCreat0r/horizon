//! The game as an Android app's native library. `android.app.NativeActivity` loads it and
//! android-activity (through winit) calls [`android_main`] on a thread of its own, which starts the
//! game the way `horizon-client`'s `main` does.
//!
//! The activity's intent carries the game's command line in the string array extra
//! [`ARGUMENTS`]. Without one, `--home` and `--game-dir` are the app's own external files folder
//! (`Android/data/<package>/files`) and `--resources` is `resources` in it.
#![cfg(target_os = "android")]

mod activity;
mod arguments;

use std::sync::OnceLock;
use winit::platform::android::activity::AndroidApp;

/// The intent's string array extra with the game's arguments, without a program name.
pub const ARGUMENTS: &str = "dev.horizon.ARGS";

/// Sizes the stack of the thread android-activity runs the game on. It starts that thread with
/// the standard library's default size, 2 MiB, and has no setting for it; the library's own
/// default is this variable's, read once when the first thread starts. The loader runs this before
/// any code of the library, so before that thread.
extern "C" fn reserve_game_stack() {
    let bytes = horizon_guest_stack::GUEST_STACK_BYTES + horizon_guest_stack::HOST_HEADROOM;
    if let Ok(bytes) = std::ffi::CString::new(bytes.to_string()) {
        // SAFETY: both are NUL-terminated and setenv copies them; bionic locks its environment.
        unsafe { libc::setenv(c"RUST_MIN_STACK".as_ptr(), bytes.as_ptr(), 1) };
    }
}
#[used]
#[unsafe(link_section = ".init_array")]
static RESERVE_GAME_STACK: extern "C" fn() = reserve_game_stack;

/// Ends the process as its thread's thread-locals go, before those that were there earlier.
///
/// `exit` destroys the calling thread's, and android-activity calls [`android_main`] from inside a
/// JNI attachment: undoing that one, with its frames still on the stack, panics and aborts. This
/// covers the game's own calls of `exit` too.
struct EndProcess;
impl Drop for EndProcess {
    fn drop(&mut self) {
        horizon_client::logging::flush();
        // SAFETY: no preconditions. Android reads no exit code of an app.
        unsafe { libc::_exit(0) }
    }
}
thread_local! {
    static END_PROCESS: EndProcess = const { EndProcess };
}

/// The activity the process's one game runs in.
static RUNNING: OnceLock<AndroidApp> = OnceLock::new();

/// NativeActivity's entry point. Ending it ends the process: the game's state is set up once per
/// process, so a second activity needs a new one.
#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    END_PROCESS.with(|_| {});
    if RUNNING.set(app.clone()).is_err()
        && let Some(first) = RUNNING.get()
    {
        // Android's main thread waits for this activity too, so the first one hears no more from
        // it: end its game here. Android then starts the shown activity in a new process.
        activity::close(first);
    }
    if let Err(error) = start(app) {
        // android-activity sends stderr to logcat.
        eprintln!("Horizon: {error}");
    }
    std::process::exit(0)
}

fn start(app: AndroidApp) -> Result<(), Box<dyn std::error::Error>> {
    let files = app
        .external_data_path()
        .or_else(|| app.internal_data_path())
        .ok_or("the app has no files folder")?;
    std::fs::create_dir_all(&files)?;
    // The game's relative paths resolve here; an app starts in `/`, which it can't write.
    std::env::set_current_dir(&files)?;
    if let Some(internal) = app.internal_data_path() {
        // Bionic's temporary folder is the shell's, closed to apps.
        let temporary = internal.join("tmp");
        std::fs::create_dir_all(&temporary)?;
        if let Ok(path) = std::ffi::CString::new(temporary.into_os_string().into_encoded_bytes()) {
            // SAFETY: as in `reserve_game_stack`; no game thread runs yet.
            unsafe { libc::setenv(c"TMPDIR".as_ptr(), path.as_ptr(), 1) };
        }
    }
    let arguments = arguments::from_intent(&app)?.unwrap_or_else(|| arguments::defaults(&files));
    horizon_client::entry::set_args(arguments);
    horizon_client::entry::set_android_app(app.clone());
    activity::watch(app)?;
    // As horizon-game's `main`, without its compile child, which Android can't start.
    horizon_game::give_menu_look();
    horizon_mod_host::register_platform();
    let startup = horizon_client::entry::prepare();
    horizon_mod_host::main_with(Vec::new(), &[], &[], startup);
    Ok(())
}
