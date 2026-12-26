//! What the activity knows and winit doesn't pass on: that it is being destroyed, and how much of
//! the window the on-screen keyboard covers.

use jni::objects::JObject;
use jni::{JavaVM, jni_sig, jni_str};
use std::sync::Once;
use std::time::{Duration, Instant};
use winit::platform::android::activity::AndroidApp;

/// How often the activity is asked.
const EVERY: Duration = Duration::from_millis(200);
/// How long the closing save may take once the activity is gone.
const CLOSING: Duration = Duration::from_secs(30);

/// Watches the activity on a thread of its own, for as long as the process runs.
pub fn watch(app: AndroidApp) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("horizon-activity".into())
        .spawn(move || {
            loop {
                match ask(&app) {
                    Ok(State::Destroyed) => close(&app),
                    Ok(State::Shown { keyboard }) => {
                        horizon_client::entry::set_keyboard_height(keyboard);
                    }
                    Err(error) => {
                        eprintln!("Horizon: the activity can't be asked: {error}");
                        return;
                    }
                }
                std::thread::sleep(EVERY);
            }
        })
        .map(drop)
}

/// Android's main thread waits in `onDestroy` until [`crate::android_main`] returns, and winit
/// doesn't end the event loop for it. Asks the game to quit as `SIGTERM` does, with its closing
/// save, and keeps the event loop, asleep without a window, turning until it has.
pub fn close(app: &AndroidApp) -> ! {
    static ASKED: Once = Once::new();
    let since = Instant::now();
    // SAFETY: raise has no preconditions. The game counts the signal (`catch_stop_signals`);
    // before it does, the signal ends the process, which has nothing to save yet.
    // Once: a second one ends the process without the save.
    ASKED.call_once(|| unsafe {
        libc::raise(libc::SIGTERM);
    });
    while since.elapsed() < CLOSING {
        app.create_waker().wake();
        std::thread::sleep(Duration::from_millis(10));
    }
    eprintln!("Horizon: the closing save didn't finish");
    std::process::exit(1)
}

enum State {
    Destroyed,
    Shown { keyboard: u32 },
}

fn ask(app: &AndroidApp) -> jni::errors::Result<State> {
    // SAFETY: android-activity's pointer to the process's Java VM, valid for its life.
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) };
    vm.attach_current_thread(|env| -> jni::errors::Result<_> {
        // SAFETY: a global reference android-activity keeps while `app` lives; `JObject` doesn't
        // delete it when dropped.
        let activity = unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
        if env
            .call_method(
                &activity,
                jni_str!("isDestroyed"),
                jni_sig!(() -> jboolean),
                &[],
            )?
            .z()?
        {
            return Ok(State::Destroyed);
        }
        let window = env
            .call_method(
                &activity,
                jni_str!("getWindow"),
                jni_sig!(() -> android.view.Window),
                &[],
            )?
            .l()?;
        // `peekDecorView` makes no view, unlike `getDecorView`, so any thread may call it.
        let view = env
            .call_method(
                &window,
                jni_str!("peekDecorView"),
                jni_sig!(() -> android.view.View),
                &[],
            )?
            .l()?;
        if view.is_null() {
            return Ok(State::Shown { keyboard: 0 });
        }
        let height = env
            .call_method(&view, jni_str!("getHeight"), jni_sig!(() -> jint), &[])?
            .i()?;
        let visible =
            env.new_object(jni_str!("android/graphics/Rect"), jni_sig!(() -> void), &[])?;
        env.call_method(
            &view,
            jni_str!("getWindowVisibleDisplayFrame"),
            jni_sig!((android.graphics.Rect) -> void),
            &[(&visible).into()],
        )?;
        let bottom = env
            .get_field(&visible, jni_str!("bottom"), jni_sig!(jint))?
            .i()?;
        // Less than this is a navigation bar.
        let covered = u32::try_from(height - bottom).unwrap_or(0);
        let keyboard = if covered > height.unsigned_abs() / 6 {
            covered
        } else {
            0
        };
        Ok(State::Shown { keyboard })
    })
}
