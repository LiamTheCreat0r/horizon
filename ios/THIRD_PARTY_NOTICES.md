# Third-party code in the iOS layer

The repository's own notices are in `../THIRD_PARTY_NOTICES.md`; this file covers only what the
iOS port adds under `ios/`.

## The iOS port by Raymon82777

`ios/rust/horizon-ios`, the changes to `ios/rust/winit` and
`crates/horizon-client/src/game/interface/touch_input.rs` come from
[Raymon82777's iOS port of Horizon](https://github.com/Raymon82777/horizon/tree/ios-main), adapted to
the current game. It is a fork of Horizon under the same licence (`../LICENSE`).

## winit

`ios/rust/winit` is [winit](https://github.com/rust-windowing/winit) 0.30.13 by the winit
contributors, with an embedded iOS mode added for the iOS app (`ios/App`): when the host app
already runs `UIApplicationMain`, `EventLoop::run` replays the launch and keeps the main run loop
turning instead of starting one, and windows attach to the app's first `UIWindowScene`
(`src/platform_impl/ios/event_loop.rs`, `window.rs`). `ActiveEventLoop::exit`, which winit ignores
on iOS, ends the loop and the process (`app_state.rs`). Its bundled
changelogs and examples are left out. It is licensed under Apache-2.0
(`LICENSE` in that folder).
