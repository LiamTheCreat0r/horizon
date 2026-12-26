//! The game's command line, from the intent that started the activity.

use jni::objects::{JObject, JObjectArray, JString};
use jni::{JavaVM, jni_sig, jni_str};
use std::path::Path;
use winit::platform::android::activity::AndroidApp;

/// The [`crate::ARGUMENTS`] extra, or `None` when the intent has none (started from the home
/// screen).
pub fn from_intent(app: &AndroidApp) -> jni::errors::Result<Option<Vec<String>>> {
    // SAFETY: android-activity's pointer to the process's Java VM, valid for its life.
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) };
    vm.attach_current_thread(|env| -> jni::errors::Result<_> {
        // SAFETY: a global reference android-activity keeps while `app` lives; `JObject` doesn't
        // delete it when dropped.
        let activity = unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
        let intent = env
            .call_method(
                &activity,
                jni_str!("getIntent"),
                jni_sig!(() -> android.content.Intent),
                &[],
            )?
            .l()?;
        if intent.is_null() {
            return Ok(None);
        }
        let name = JString::from_str(env, crate::ARGUMENTS)?;
        let extra = env
            .call_method(
                &intent,
                jni_str!("getStringArrayExtra"),
                jni_sig!((JString) -> [JString]),
                &[(&name).into()],
            )?
            .l()?;
        if extra.is_null() {
            return Ok(None);
        }
        let extra = env.cast_local::<JObjectArray<JString>>(extra)?;
        let mut arguments = Vec::new();
        for index in 0..extra.len(env)? {
            let argument = extra.get_element(env, index)?;
            if !argument.is_null() {
                arguments.push(argument.try_to_string(env)?);
            }
        }
        Ok(Some(arguments))
    })
}

/// The command line without one in the intent: everything under the app's `files` folder.
pub fn defaults(files: &Path) -> Vec<String> {
    let path = |path: &Path| path.to_string_lossy().into_owned();
    vec![
        "--home".into(),
        path(files),
        "--game-dir".into(),
        path(files),
        "--resources".into(),
        path(&files.join("resources")),
    ]
}
