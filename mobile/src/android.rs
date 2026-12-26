//! Android's entry point and what only Android can do. The launcher is a NativeActivity; the game
//! is another activity of the same app, in a process of its own, so both read the same private
//! folders and the game's end never takes the launcher with it (mobile/README.md).

use crate::files::Folders;
use crate::launcher::{no_game, Launcher};
use crate::{i18n, ui, Platform};
use egui::Margin;
use jni::objects::{JObject, JValue};
use jni::{JNIEnv, JavaVM};
use winit::platform::android::activity::AndroidApp;

/// The game's activity, and the string-array extra that holds its command line.
const GAME_ACTIVITY: &str = "dev.horizon.GameActivity";
const GAME_ARGS: &str = "dev.horizon.ARGS";

struct Android(AndroidApp);

impl Android {
    /// Calls Java with the launcher's activity. A Java exception is cleared and becomes an error.
    fn java(
        &self,
        call: impl FnOnce(&mut JNIEnv, &JObject) -> jni::errors::Result<()>,
    ) -> Result<(), String> {
        // SAFETY: both pointers are the running app's own, and valid as long as it is.
        let (vm, activity) = unsafe {
            (
                JavaVM::from_raw(self.0.vm_as_ptr().cast()),
                JObject::from_raw(self.0.activity_as_ptr().cast()),
            )
        };
        let vm = vm.map_err(|e| e.to_string())?;
        let mut env = vm.attach_current_thread().map_err(|e| e.to_string())?;
        let result = call(&mut env, &activity);
        if result.is_err() {
            let _ = env.exception_clear();
        }
        result.map_err(|e| e.to_string())
    }
}

fn start(env: &mut JNIEnv, activity: &JObject, intent: &JObject) -> jni::errors::Result<()> {
    env.call_method(
        activity,
        "startActivity",
        "(Landroid/content/Intent;)V",
        &[JValue::Object(intent)],
    )?;
    Ok(())
}

impl Platform for Android {
    fn open_url(&self, url: &str) -> Result<(), String> {
        self.java(|env, activity| {
            let url = env.new_string(url)?;
            let uri = env.call_static_method(
                "android/net/Uri",
                "parse",
                "(Ljava/lang/String;)Landroid/net/Uri;",
                &[JValue::Object(&url)],
            )?;
            let view = env.new_string("android.intent.action.VIEW")?;
            let intent = env.new_object(
                "android/content/Intent",
                "(Ljava/lang/String;Landroid/net/Uri;)V",
                &[JValue::Object(&view), JValue::Object(&uri.l()?)],
            )?;
            start(env, activity, &intent)
        })
    }

    fn start_game(&self, args: &[String]) -> Result<(), String> {
        self.java(|env, activity| {
            let intent = env.new_object("android/content/Intent", "()V", &[])?;
            let class = env.new_string(GAME_ACTIVITY)?;
            env.call_method(
                &intent,
                "setClassName",
                "(Landroid/content/Context;Ljava/lang/String;)Landroid/content/Intent;",
                &[JValue::Object(activity), JValue::Object(&class)],
            )?;
            let list =
                env.new_object_array(args.len() as i32, "java/lang/String", JObject::null())?;
            for (i, arg) in args.iter().enumerate() {
                let arg = env.new_string(arg)?;
                env.set_object_array_element(&list, i as i32, &arg)?;
                env.delete_local_ref(arg)?;
            }
            let extra = env.new_string(GAME_ARGS)?;
            env.call_method(
                &intent,
                "putExtra",
                "(Ljava/lang/String;[Ljava/lang/String;)Landroid/content/Intent;",
                &[JValue::Object(&extra), JValue::Object(&list)],
            )?;
            start(env, activity, &intent)
        })
        // The one thing that fails here: no such activity in this app.
        .map_err(|_| no_game())
    }
}

struct App {
    launcher: Launcher,
    android: AndroidApp,
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        ui::show(ui, &self.launcher, insets(&self.android, ui.ctx()));
    }
}

/// What the status bar, the navigation bar and a camera cut-out cover, in points.
fn insets(android: &AndroidApp, ctx: &egui::Context) -> Margin {
    let content = android.content_rect();
    let Some(window) = android.native_window() else {
        return Margin::ZERO;
    };
    let points = |pixels: i32| {
        (pixels.max(0) as f32 / ctx.pixels_per_point())
            .ceil()
            .min(127.0) as i8
    };
    if content.right <= content.left || content.bottom <= content.top {
        return Margin::ZERO;
    }
    Margin {
        left: points(content.left),
        top: points(content.top),
        right: points(window.width() - content.right),
        bottom: points(window.height() - content.bottom),
    }
}

#[no_mangle]
fn android_main(android: AndroidApp) {
    let Some(data) = android.internal_data_path() else {
        return;
    };
    let config = android.config();
    i18n::set_locale(&config.language().unwrap_or_default());
    let folders = Folders {
        shared: android
            .external_data_path()
            .unwrap_or_else(|| data.join("shared")),
        data,
    };
    let options = eframe::NativeOptions {
        android_app: Some(android.clone()),
        ..Default::default()
    };
    let result = eframe::run_native(
        "Horizon",
        options,
        Box::new(move |cc| {
            ui::setup(&cc.egui_ctx);
            let ctx = cc.egui_ctx.clone();
            let launcher = Launcher::new(
                folders,
                Box::new(Android(android.clone())),
                Box::new(move || ctx.request_repaint()),
            );
            Ok(Box::new(App { launcher, android }))
        }),
    );
    if let Err(e) = result {
        eprintln!("Horizon: the launcher's window failed: {e}");
    }
}
