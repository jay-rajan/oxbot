// Push notifications, the app's own part: Firebase (built by Xcode from its
// Swift package, with its privacy manifests) turns Apple's registration into
// a Firebase push token, and taps on notifications are heard here from the
// moment the app starts. The plugin (crates/tauri-plugin-push/ios) asks the
// phone's permission and hands both on to the app, by these notifications
// within the app:
//   OxbotPushToken (object: the token), OxbotPushTap (userInfo: bot, kind):
//     from here, as they happen;
//   OxbotPushAsk: from the plugin, for the token and any tap from before;
//   OxbotPushTapTaken: from the plugin, a tap was handed on;
//   OxbotPushSync: from here, a silent push asks for a catch-up (the app
//     has ~30 s in the background); OxbotPushSyncDone: from the plugin, done.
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
private let syncNote = Notification.Name("OxbotPushSync")
private let syncDoneNote = Notification.Name("OxbotPushSyncDone")
/// How long a catch-up may take before the phone is told it's done anyway
/// (Apple allows about 30 s).
private let syncLongest: TimeInterval = 25

final class OxbotPush: NSObject, UNUserNotificationCenterDelegate, MessagingDelegate {
  static let shared = OxbotPush()
  private var token: String?
  /// A tap the plugin hasn't taken yet (the one that opened the app).
  private var pendingTap: [String: String]?
  /// What to tell the phone when the catch-up is done (main thread only).
  private var syncFinish: ((UIBackgroundFetchResult) -> Void)?
  /// A sync push the plugin hasn't taken yet (the app was started for it).
  private var pendingSync = false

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
    center.addObserver(forName: syncDoneNote, object: nil, queue: nil) { _ in
      DispatchQueue.main.async { self.syncFinished() }
    }
  }

  /// A silent push (`kind: sync`): the plugin catches up, then says done.
  fileprivate func syncPushed(_ finish: @escaping (UIBackgroundFetchResult) -> Void) {
    DispatchQueue.main.async {
      self.syncFinish?(.noData)
      self.syncFinish = finish
      self.pendingSync = true
      NotificationCenter.default.post(name: syncNote, object: nil)
      DispatchQueue.main.asyncAfter(deadline: .now() + syncLongest) { self.syncFinished() }
    }
  }

  private func syncFinished() {
    pendingSync = false
    let finish = syncFinish
    syncFinish = nil
    finish?(.newData)
  }

  private func launched() {
    // Taps are heard from the start, even with no push service.
    UNUserNotificationCenter.current().delegate = self
    guard Bundle.main.path(forResource: "GoogleService-Info", ofType: "plist") != nil else {
      NSLog("oxbot: no GoogleService-Info.plist in this build: no push notifications")
      return
    }
    FirebaseApp.configure()
    Messaging.messaging().delegate = self
    // Apple's registration is handed to Firebase here, not left to its app
    // delegate proxy, which doesn't always reach Tauri's app delegate.
    hearRegistration()
    NSLog("oxbot push: Firebase started")
  }

  /// Adds Apple's two registration answers to the app delegate's class
  /// (Tauri's own has neither): the device token goes to Firebase, which
  /// then gives its token (`didReceiveRegistrationToken`).
  private func hearRegistration() {
    guard let delegate = UIApplication.shared.delegate else {
      NSLog("oxbot push: no app delegate")
      return
    }
    let cls: AnyClass = type(of: delegate)
    let registered: @convention(block) (AnyObject, UIApplication, Data) -> Void = { _, _, token in
      NSLog("oxbot push: Apple gave a device token")
      Messaging.messaging().apnsToken = token
    }
    let failed: @convention(block) (AnyObject, UIApplication, NSError) -> Void = { _, _, error in
      NSLog("oxbot push: Apple refused to register: %@", error.localizedDescription)
    }
    // A silent push: kind "sync" asks for a catch-up; anything else is done.
    let pushed: @convention(block) (
      AnyObject, UIApplication, NSDictionary, @escaping (UIBackgroundFetchResult) -> Void
    ) -> Void = { _, _, info, finish in
      if info["kind"] as? String == "sync" {
        NSLog("oxbot push: a sync push: catching up")
        OxbotPush.shared.syncPushed(finish)
      } else {
        finish(.noData)
      }
    }
    let pairs: [(Selector, Any, String)] = [
      (#selector(UIApplicationDelegate.application(_:didReceiveRemoteNotification:fetchCompletionHandler:)), pushed, "v@:@@@?"),
      (#selector(UIApplicationDelegate.application(_:didRegisterForRemoteNotificationsWithDeviceToken:)), registered, "v@:@@"),
      (#selector(UIApplicationDelegate.application(_:didFailToRegisterForRemoteNotificationsWithError:)), failed, "v@:@@"),
    ]
    for (selector, block, types) in pairs {
      let imp = imp_implementationWithBlock(block)
      if !class_addMethod(cls, selector, imp, types) {
        // Already there (Firebase's proxy): replaced, so ours runs.
        class_replaceMethod(cls, selector, imp, types)
      }
    }
  }

  /// The token and any waiting tap, again (the plugin asked).
  private func tell() {
    if let token = token {
      NotificationCenter.default.post(name: tokenNote, object: token)
    }
    if let tap = pendingTap {
      NotificationCenter.default.post(name: tapNote, object: nil, userInfo: tap)
    }
    if pendingSync {
      pendingSync = false
      NotificationCenter.default.post(name: syncNote, object: nil)
    }
  }

  func messaging(_ messaging: Messaging, didReceiveRegistrationToken fcmToken: String?) {
    guard let fcmToken = fcmToken, !fcmToken.isEmpty else { return }
    NSLog("oxbot push: Firebase gave its token")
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
