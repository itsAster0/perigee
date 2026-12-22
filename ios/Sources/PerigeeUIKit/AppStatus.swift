#if canImport(UIKit)
import Foundation
import PerigeeAPI
import UIKit

/// Follows whether the app is on screen and which clock the user chose. Every `SurfaceHost` has
/// one, so view controllers need no observers of their own.
final class AppStatus {
    private(set) var appState: AppState
    private(set) var is24Hour: Bool
    var onChange: () -> Void = {}

    private let center: NotificationCenter
    private let readClock: () -> Bool
    private var observers: [NSObjectProtocol] = []

    init(
        appState: AppState,
        center: NotificationCenter = .default,
        readClock: @escaping () -> Bool = { AppStatus.uses24Hour(.current) }
    ) {
        self.appState = appState
        self.center = center
        self.readClock = readClock
        self.is24Hour = readClock()
        follow(UIApplication.didEnterBackgroundNotification) { $0.update(.background) }
        // The clock may have changed in Settings meanwhile.
        follow(UIApplication.didBecomeActiveNotification) { $0.update(.active) }
        follow(NSLocale.currentLocaleDidChangeNotification) { $0.update($0.appState) }
    }

    deinit {
        observers.forEach(center.removeObserver)
    }

    /// `j` stands for the hour as the user writes it. Only a 12-hour clock adds AM or PM.
    static func uses24Hour(_ locale: Locale) -> Bool {
        DateFormatter.dateFormat(fromTemplate: "j", options: 0, locale: locale)?.contains("a") == false
    }

    private func follow(_ name: Notification.Name, _ react: @escaping (AppStatus) -> Void) {
        observers.append(center.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
            if let self { react(self) }
        })
    }

    private func update(_ nextState: AppState) {
        let nextClock = readClock()
        guard nextState != appState || nextClock != is24Hour else { return }
        appState = nextState
        is24Hour = nextClock
        onChange()
    }
}
#endif
