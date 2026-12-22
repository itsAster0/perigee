import UserNotifications

/// Without a route, a press is stored as an `ActionEvent` and the app stays in the background.
public struct NoticeAction: Equatable, Sendable {
    public let id: String
    public let title: String
    public let route: String?
    public let params: [String: String]

    public init(id: String, title: String, route: String? = nil, params: [String: String] = [:]) {
        self.id = id
        self.title = title
        self.route = route
        self.params = params
    }
}

/// The parts of a notification that iOS can show. It has no progress, countdown or ongoing state.
public struct Notice: Equatable, Sendable {
    public var id: String
    public var title: String
    public var body: String
    public var atMs: Int64 = 0
    public var route = ""
    public var params: [String: String] = [:]
    public var bigText: String?
    public var lines: [String] = []
    public var subText: String?
    public var onlyAlertOnce = false
    public var actions: [NoticeAction] = []

    public init(id: String, title: String, body: String) {
        self.id = id
        self.title = title
        self.body = body
    }

    /// iOS shortens a long body until the user expands it.
    var text: String {
        ([bigText ?? body] + lines).filter { !$0.isEmpty }.joined(separator: "\n")
    }

    func content(token: String, quiet: Bool) -> UNMutableNotificationContent {
        let content = UNMutableNotificationContent()
        content.title = title
        content.subtitle = subText ?? ""
        content.body = text
        content.sound = quiet ? nil : .default
        if quiet { content.interruptionLevel = .passive }
        if !actions.isEmpty { content.categoryIdentifier = prefix + id }
        let buttons = actions.map { action -> [String: Any] in
            var button: [String: Any] = ["id": action.id, "params": action.params]
            button["route"] = action.route
            return button
        }
        content.userInfo = ["token": token, "route": route, "params": params, "actions": buttons]
        return content
    }

    /// Only a route button may bring the app to the foreground.
    var category: UNNotificationCategory {
        let buttons = actions.map {
            UNNotificationAction(identifier: prefix + $0.id, title: $0.title, options: $0.route == nil ? [] : [.foreground])
        }
        return UNNotificationCategory(identifier: prefix + id, actions: buttons, intentIdentifiers: [])
    }
}

/// What a response asks for, read only from the content that this app posted.
enum Press: Equatable {
    case open(route: String, params: [String: String])
    case event(ActionEvent)

    init?(action: String, id: String, info: [AnyHashable: Any], nowMs: Int64) {
        if action == UNNotificationDefaultActionIdentifier {
            guard let route = info["route"] as? String, !route.isEmpty,
                  let params = info["params"] as? [String: String] else { return nil }
            self = .open(route: route, params: params)
            return
        }
        guard action.hasPrefix(prefix), let buttons = info["actions"] as? [[String: Any]],
              let button = buttons.first(where: { $0["id"] as? String == String(action.dropFirst(prefix.count)) }),
              let name = button["id"] as? String, let params = button["params"] as? [String: String]
        else { return nil }
        if let route = button["route"] as? String {
            self = .open(route: route, params: params)
        } else {
            self = .event(ActionEvent(id: id, action: name, params: params, atMs: nowMs))
        }
    }
}
