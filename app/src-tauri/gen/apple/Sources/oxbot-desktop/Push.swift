// Push notifications, the app's own part: Firebase (built by Xcode from its
// Swift package, with its privacy manifests) turns Apple's registration into
// a Firebase push token, and taps on notifications are heard here from the
// moment the app starts. The plugin (crates/tauri-plugin-push/ios) asks the
// phone's permission and hands both on to the app, by these notifications
// within the app:
//   OxbotPushToken (object: the token), OxbotPushTap (userInfo: bot, kind):
//     from here, as they happen;
//   OxbotPushAsk: from the plugin, for the token and any tap from before;
//   OxbotPushTapTaken: from the plugin, a tap was handed on.
//
// Firebase needs GoogleService-Info.plist in the app, copied in by the build
// scripts (scripts/ios-cloud-build.sh); without it there are no pushes and
// nothing else changes.

import FirebaseCore
import FirebaseMessaging
import UIKit
import UserNotifications

private let tokenNote = Notification.Name("OxbotPushToken")
private let tapNote = Notification.Name("OxbotPushTap")
private let askNote = Notification.Name("OxbotPushAsk")
private let tapTakenNote = Notification.Name("OxbotPushTapTaken")

final class OxbotPush: NSObject, UNUserNotificationCenterDelegate, MessagingDelegate {
  static let shared = OxbotPush()
  private var token: String?
  /// A tap the plugin hasn't taken yet (the one that opened the app).
  private var pendingTap: [String: String]?

  /// Before the app starts: everything else once it has launched.
  func start() {
    let center = NotificationCenter.default
    center.addObserver(
      forName: UIApplication.didFinishLaunchingNotification, object: nil, queue: nil
    ) { _ in self.launched() }
    center.addObserver(forName: askNote, object: nil, queue: nil) { _ in self.tell() }
    center.addObserver(forName: tapTakenNote, object: nil, queue: nil) { _ in
      self.pendingTap = nil
    }
  }

  private func launched() {
    // Taps are heard from the start, even with no push service.
    UNUserNotificationCenter.current().delegate = self
    guard Bundle.main.path(forResource: "GoogleService-Info", ofType: "plist") != nil else {
      NSLog("oxbot: no GoogleService-Info.plist in this build: no push notifications")
      return
    }
    FirebaseApp.configure()
    // Firebase hears Apple's registration itself (its app delegate proxy).
    Messaging.messaging().delegate = self
  }

  /// The token and any waiting tap, again (the plugin asked).
  private func tell() {
    if let token = token {
      NotificationCenter.default.post(name: tokenNote, object: token)
    }
    if let tap = pendingTap {
      NotificationCenter.default.post(name: tapNote, object: nil, userInfo: tap)
    }
  }

  func messaging(_ messaging: Messaging, didReceiveRegistrationToken fcmToken: String?) {
    guard let fcmToken = fcmToken, !fcmToken.isEmpty else { return }
    token = fcmToken
    NotificationCenter.default.post(name: tokenNote, object: fcmToken)
  }

  // A push while the app is open: shown as it would be with the app closed.
  func userNotificationCenter(
    _ center: UNUserNotificationCenter, willPresent notification: UNNotification,
    withCompletionHandler completionHandler: @escaping (UNNotificationPresentationOptions) -> Void
  ) {
    completionHandler([.banner, .list, .sound])
  }

  // A tap: the plugin opens the bot's chat.
  func userNotificationCenter(
    _ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse,
    withCompletionHandler completionHandler: @escaping () -> Void
  ) {
    let info = response.notification.request.content.userInfo
    if let bot = info["bot"] as? String {
      let tap = ["bot": bot, "kind": info["kind"] as? String ?? ""]
      pendingTap = tap
      NotificationCenter.default.post(name: tapNote, object: nil, userInfo: tap)
    }
    completionHandler()
  }
}

/// Called from main.mm before the app starts.
@_cdecl("oxbot_push_start")
public func oxbotPushStart() {
  OxbotPush.shared.start()
}
