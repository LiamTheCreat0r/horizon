import UIKit

/// The app around the launcher (mobile/src/ios.rs): a view with a Metal layer, the player's finger,
/// links, and the start of the game. Everything the player sees is drawn by the Rust library.
@main
final class AppDelegate: UIResponder, UIApplicationDelegate {
    func application(
        _: UIApplication, configurationForConnecting session: UISceneSession,
        options _: UIScene.ConnectionOptions
    ) -> UISceneConfiguration {
        let configuration = UISceneConfiguration(name: nil, sessionRole: session.role)
        configuration.delegateClass = SceneDelegate.self
        return configuration
    }
}

final class SceneDelegate: UIResponder, UIWindowSceneDelegate {
    var window: UIWindow?

    func scene(_ scene: UIScene, willConnectTo _: UISceneSession, options _: UIScene.ConnectionOptions) {
        guard let scene = scene as? UIWindowScene else { return }
        let window = UIWindow(windowScene: scene)
        let controller = UIViewController()
        controller.view = LauncherView(frame: scene.screen.bounds)
        window.rootViewController = controller
        window.makeKeyAndVisible()
        self.window = window
    }
}

/// The game, when the app has it: ios/rust/horizon-ios in the game's repository.
private enum Game {
    typealias Run = @convention(c) (Int32, UnsafePointer<UnsafePointer<CChar>?>?) -> Never

    static func load() -> Run? {
        guard let frameworks = Bundle.main.privateFrameworksPath,
            let library = dlopen(frameworks + "/libhorizon_ios.dylib", RTLD_NOW),
            let run = dlsym(library, "horizon_ios_run")
        else { return nil }
        return unsafeBitCast(run, to: Run.self)
    }

    static func start(_ run: @escaping Run, _ arguments: [String]) {
        LauncherView.current?.stop()
        FileManager.default.changeCurrentDirectoryPath(LauncherView.documents.path)
        // Outside UIKit's own callout: the game turns the main run loop itself and never returns.
        CFRunLoopPerformBlock(CFRunLoopGetMain(), CFRunLoopMode.defaultMode.rawValue) {
            let pointers = arguments.map { UnsafePointer(strdup($0)) }
            pointers.withUnsafeBufferPointer { run(Int32($0.count), $0.baseAddress) }
        }
        CFRunLoopWakeUp(CFRunLoopGetMain())
    }
}

final class LauncherView: UIView {
    static weak var current: LauncherView?
    static let documents = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0]

    private var launcher: OpaquePointer?
    private var link: CADisplayLink?
    private var finger: UITouch?

    override class var layerClass: AnyClass { CAMetalLayer.self }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        guard window != nil, launcher == nil, link == nil else { return }
        Self.current = self
        launcher = horizon_mobile_new(
            Unmanaged.passUnretained(layer).toOpaque(), Self.data().path, Self.documents.path,
            Locale.preferredLanguages.first ?? "en",
            { url in
                guard let url, let url = URL(string: String(cString: url)) else { return }
                DispatchQueue.main.async { UIApplication.shared.open(url) }
            },
            { count, arguments in
                guard let run = Game.load() else { return false }
                let arguments = (0..<Int(count)).compactMap { arguments?[$0].map { String(cString: $0) } }
                DispatchQueue.main.async { Game.start(run, arguments) }
                return true
            })
        link = CADisplayLink(target: self, selector: #selector(refresh))
        link?.add(to: .main, forMode: .common)
    }

    /// The app's private folder. The game's files can be downloaded again, so no backup holds them.
    private static func data() -> URL {
        var folder = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("horizon", isDirectory: true)
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try? folder.setResourceValues(values)
        return folder
    }

    /// Leaves the screen and the main run loop to the game.
    func stop() {
        link?.invalidate()
        if let launcher { horizon_mobile_free(launcher) }
        launcher = nil
    }

    @objc private func refresh() {
        guard let launcher, let window else { return }
        let scale = window.screen.nativeScale
        contentScaleFactor = scale
        horizon_mobile_frame(
            launcher,
            HorizonScreen(
                width: Float(bounds.width), height: Float(bounds.height), scale: Float(scale),
                left: Float(safeAreaInsets.left), top: Float(safeAreaInsets.top),
                right: Float(safeAreaInsets.right), bottom: Float(safeAreaInsets.bottom),
                dark: traitCollection.userInterfaceStyle == .dark))
    }

    /// One finger drives the launcher; the others are ignored.
    private func send(_ touches: Set<UITouch>, _ phase: Int32) {
        if finger == nil, phase == 0 { finger = touches.first }
        guard let launcher, let finger, touches.contains(finger) else { return }
        let point = finger.location(in: self)
        horizon_mobile_touch(launcher, phase, Float(point.x), Float(point.y))
        if phase >= 2 { self.finger = nil }
    }

    override func touchesBegan(_ touches: Set<UITouch>, with _: UIEvent?) { send(touches, 0) }
    override func touchesMoved(_ touches: Set<UITouch>, with _: UIEvent?) { send(touches, 1) }
    override func touchesEnded(_ touches: Set<UITouch>, with _: UIEvent?) { send(touches, 2) }
    override func touchesCancelled(_ touches: Set<UITouch>, with _: UIEvent?) { send(touches, 3) }
}
