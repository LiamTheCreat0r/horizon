# The mobile launcher

The launcher for phones and tablets: sign in with Microsoft, get the game's files, play. One Rust
codebase draws the same screens on Android and iOS.

| Part | Where |
|---|---|
| What it does: sign-in and the owner gate, downloads, preparing without Java | `src/account.rs`, `src/files.rs`, `src/launcher.rs` |
| The screens, with the design system's type and colours | `src/ui.rs` |
| Android: the activity, links, the start of the game | `src/android.rs`, `android/` |
| iOS: a C interface and the small UIKit app around it | `src/ios.rs`, `ios/` |

## Build and try

```sh
cd mobile
cargo test                                             # stand-in servers, nothing from Mojang
cargo run --bin horizon-mobile-preview -- DATA_FOLDER  # the screens in a window on a computer
android/build.sh                                       # target/android/horizon-mobile.apk
ios/build.sh                                           # target/ios-sim/HorizonMobile.app (on a Mac)
```

A build needs two things to be useful, both given when it is built:

- **`HORIZON_MSA_CLIENT_ID`**: the builder's own Microsoft app, approved by Mojang
  ([docs/microsoft-account.md](../docs/microsoft-account.md)). Horizon's own ID is not for forks
  ([docs/forking.md](../docs/forking.md#microsoft-sign-in-in-a-fork)). There is no other sign-in.
- **`HORIZON_FACTS_URL` and `HORIZON_FACTS_SHA256`**: the version's facts archive, which stands in
  for Java ([docs/prepare-without-java.md](../docs/prepare-without-java.md)). To try the app
  without publishing one, copy `horizon-facts-<version>.zip` into its files: the app's Documents on
  iOS, `Android/data/dev.horizon.mobile/files` on Android.

## Which versions

One build plays one Minecraft version, the one `research-lock.json` pins. The game is compiled
code, and Android and iOS don't let an app download new code to run, so a new version comes with an
update of the app.

## Starting the game

The launcher passes the desktop game's command line (`--resources`, `--home`, `--game-dir`,
`--session-file`, or `--name` when the owner plays without a network). The session is a file the
game reads once and deletes.

- **Android:** an explicit intent to the activity `dev.horizon.GameActivity` of the same app, with
  the arguments in the string-array extra `dev.horizon.ARGS`. `GAME=…/libhorizon_android.so
  android/build.sh` puts the game in the app, in a process of its own. It is in the same app because
  Android keeps other apps out of the launcher's files.
- **iOS:** `horizon_ios_run` of `Frameworks/libhorizon_ios.dylib`, in the launcher's process: iOS
  has no second one. The launcher frees its screen first.

Without the game in the app, Play says so.
