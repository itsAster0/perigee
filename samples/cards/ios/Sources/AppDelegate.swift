import PerigeeAPI
import PerigeeUIKit
import UIKit

@main
final class AppDelegate: UIResponder, UIApplicationDelegate {
    let eventDispatcher = BackgroundEventDispatcher(label: "dev.perigee.cards.native-events")
    private(set) var nativeHost: UIKitNativeHost?

    func application(
        _ application: UIApplication,
        didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]? = nil
    ) -> Bool {
        ensureNativeHost()?.applicationDidFinishLaunching()
        return true
    }

    func application(
        _ application: UIApplication,
        configurationForConnecting connectingSceneSession: UISceneSession,
        options: UIScene.ConnectionOptions
    ) -> UISceneConfiguration {
        _ = ensureNativeHost()
        let config = UISceneConfiguration(name: "Default Configuration", sessionRole: connectingSceneSession.role)
        config.delegateClass = SceneDelegate.self
        return config
    }

    func applicationDidReceiveMemoryWarning(_ application: UIApplication) {
        nativeHost?.applicationDidReceiveMemoryWarning()
    }

    func applicationWillTerminate(_ application: UIApplication) {
        nativeHost?.applicationWillTerminate()
        eventDispatcher.close()
    }

    @discardableResult
    func ensureNativeHost() -> UIKitNativeHost? {
        if let nativeHost { return nativeHost }
        guard let integration = try? NativeIntegrationHost.create(
            platform: "ios",
            dispatcher: eventDispatcher
        ) else {
            return nil
        }
        let host = UIKitNativeHost(host: integration)
        self.nativeHost = host
        return host
    }
}

final class SceneDelegate: UIResponder, UIWindowSceneDelegate {
    var window: UIWindow?
    private weak var windowScene: UIWindowScene?
    private weak var cardsVC: CardsViewController?

    private var nativeHost: UIKitNativeHost? {
        (UIApplication.shared.delegate as? AppDelegate)?.ensureNativeHost()
    }

    func scene(
        _ scene: UIScene,
        willConnectTo session: UISceneSession,
        options connectionOptions: UIScene.ConnectionOptions
    ) {
        guard let windowScene = scene as? UIWindowScene else { return }
        self.windowScene = windowScene
        let window = UIWindow(windowScene: windowScene)
        let vc = makeCardsViewController()
        if let saved = session.stateRestorationActivity { vc.restoreSceneActivity(saved) }
        self.cardsVC = vc
        window.rootViewController = UINavigationController(rootViewController: vc)
        window.makeKeyAndVisible()
        self.window = window

        #if DEBUG
        for context in connectionOptions.urlContexts {
            vc.handleCommandURL(context.url)
        }
        #endif
    }

    func stateRestorationActivity(for scene: UIScene) -> NSUserActivity? {
        cardsVC?.sceneActivity()
    }

    func sceneDidBecomeActive(_ scene: UIScene) {
        nativeHost?.sceneDidActivate(scene)
        cardsVC?.handleSceneDidBecomeActive()
    }

    func sceneWillResignActive(_ scene: UIScene) {
        cardsVC?.handleSceneWillResignActive()
    }

    func sceneWillEnterForeground(_ scene: UIScene) {
        cardsVC?.handleSceneWillEnterForeground()
    }

    func sceneDidEnterBackground(_ scene: UIScene) {
        nativeHost?.sceneDidEnterBackground(scene)
        cardsVC?.handleSceneDidEnterBackground()
    }

    func sceneDidDisconnect(_ scene: UIScene) {
        nativeHost?.sceneDidDisconnect(scene)
        cardsVC?.handleSceneDidDisconnect()
    }

    func scene(_ scene: UIScene, openURLContexts URLContexts: Set<UIOpenURLContext>) {
        #if DEBUG
        for context in URLContexts {
            cardsVC?.handleCommandURL(context.url)
        }
        #endif
    }

    private func makeCardsViewController() -> CardsViewController {
        CardsViewController(nativeHost: nativeHost) { [weak self] in
            self?.handleCardsExit()
        }
    }

    private func handleCardsExit() {
        cardsVC = nil
        if UIApplication.shared.supportsMultipleScenes, let session = windowScene?.session {
            UIApplication.shared.requestSceneSessionDestruction(session, options: nil) { [weak self] _ in
                Task { @MainActor [weak self] in
                    self?.showExitedScreen()
                }
            }
            return
        }
        showExitedScreen()
    }

    private func showExitedScreen() {
        let exited = CardsExitedViewController { [weak self] in
            self?.reopenCards()
        }
        window?.rootViewController = UINavigationController(rootViewController: exited)
    }

    private func reopenCards() {
        let vc = makeCardsViewController()
        self.cardsVC = vc
        window?.rootViewController = UINavigationController(rootViewController: vc)
    }
}
