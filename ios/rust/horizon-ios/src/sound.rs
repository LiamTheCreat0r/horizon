//! The phone's audio session: how iOS treats the game's sound.

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool};
use objc2::{class, msg_send};
use objc2_foundation::NSString;

#[link(name = "AVFAudio", kind = "framework")]
unsafe extern "C" {
    static AVAudioSessionCategoryPlayback: Option<&'static NSString>;
}

/// Plays the game's sound in Silent Mode too. iOS mutes it there unless the app asks for the
/// playback category, before its first sound.
pub fn play_in_silent_mode() {
    // SAFETY: the constant is set by the system framework that defines it, and the calls have
    // the documented argument and return types. A null error pointer asks for no details.
    let set = unsafe {
        let Some(playback) = AVAudioSessionCategoryPlayback else {
            return;
        };
        let session: Retained<AnyObject> = msg_send![class!(AVAudioSession), sharedInstance];
        let set: Bool = msg_send![
            &*session,
            setCategory: playback,
            error: std::ptr::null_mut::<*mut AnyObject>(),
        ];
        set.as_bool()
    };
    if !set {
        eprintln!("Horizon: iOS refused the playback sound category; Silent Mode mutes the game");
    }
}
