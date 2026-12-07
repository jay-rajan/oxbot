import AVFoundation
import Photos
import SwiftRs
import Tauri
import UIKit
import UserNotifications

// Push notifications on an iPhone: the permission and Apple's registration
// here. The Firebase token and taps come from the app's own piece
// (gen/apple/Sources/oxbot-desktop/Push.swift, built by Xcode with
// Firebase), by these notifications within the app:
//   OxbotPushToken (object: the token), OxbotPushTap (userInfo: bot, kind):
//     from the app's piece, as they happen;
//   OxbotPushAsk: from here, for the token and any tap from before;
//   OxbotPushTapTaken: from here, a tap was handed on;
//   OxbotPushSync: from the app's piece, a silent push asks for a catch-up;
//   OxbotPushSyncDone: from here, the catch-up is done.

let tokenNote = Notification.Name("OxbotPushToken")
let syncNote = Notification.Name("OxbotPushSync")
let syncDoneNote = Notification.Name("OxbotPushSyncDone")
let tapNote = Notification.Name("OxbotPushTap")
let askNote = Notification.Name("OxbotPushAsk")
let tapTakenNote = Notification.Name("OxbotPushTapTaken")

struct WatchArgs: Decodable {
  let handler: Channel
}

class PushPlugin: Plugin {
  private var token: String?
  private var waiting: [Invoke] = []
  private var watcher: Channel?
  private var pending: JsonObject?
  /// A sync push that came before anyone watched (the app was started for it).
  private var pendingSync = false

  override init() {
    super.init()
    let center = NotificationCenter.default
    // Heard on the posting thread; this plugin's own state is kept on the
    // main thread.
    center.addObserver(forName: tokenNote, object: nil, queue: nil) { [weak self] note in
      guard let token = note.object as? String, !token.isEmpty else { return }
      DispatchQueue.main.async { self?.gotToken(token) }
    }
    center.addObserver(forName: tapNote, object: nil, queue: nil) { [weak self] note in
      guard let bot = note.userInfo?["bot"] as? String else { return }
      let kind = note.userInfo?["kind"] as? String ?? ""
      center.post(name: tapTakenNote, object: nil)
      DispatchQueue.main.async { self?.send(["event": "tap", "bot": bot, "kind": kind]) }
    }
    center.addObserver(forName: syncNote, object: nil, queue: nil) { [weak self] _ in
      DispatchQueue.main.async { self?.send(["event": "sync"]) }
    }
    center.post(name: askNote, object: nil)
  }

  private func gotToken(_ token: String) {
    let changed = self.token != nil && self.token != token
    self.token = token
    let answered = waiting
    waiting = []
    for invoke in answered { invoke.resolve(["token": token]) }
    if changed { send(["event": "token", "token": token]) }
  }

  private func send(_ event: JsonObject) {
    if let watcher = watcher {
      watcher.send(event)
    } else if event["event"] as? String == "tap" {
      pending = event
    } else if event["event"] as? String == "sync" {
      pendingSync = true
    }
  }

  @objc public func watch(_ invoke: Invoke) throws {
    let args = try invoke.parseArgs(WatchArgs.self)
    DispatchQueue.main.async {
      self.watcher = args.handler
      if let tap = self.pending {
        args.handler.send(tap)
        self.pending = nil
      }
      if self.pendingSync {
        let sync: JsonObject = ["event": "sync"]
        args.handler.send(sync)
        self.pendingSync = false
      }
      invoke.resolve()
    }
  }

  private static func state(_ settings: UNNotificationSettings) -> String {
    switch settings.authorizationStatus {
    case .notDetermined: return "prompt"
    case .denied: return "denied"
    // Allowed (also quietly, or for an App Clip).
    default: return "granted"
    }
  }

  /// Allowed: registers with Apple, which Firebase turns into its token.
  private static func register(_ state: String) {
    if state == "granted" {
      DispatchQueue.main.async {
        NSLog("oxbot push: registering with Apple")
        UIApplication.shared.registerForRemoteNotifications()
      }
    }
  }

  @objc public func permission(_ invoke: Invoke) {
    UNUserNotificationCenter.current().getNotificationSettings { settings in
      invoke.resolve(["state": PushPlugin.state(settings)])
    }
  }

  @objc public func request(_ invoke: Invoke) {
    let center = UNUserNotificationCenter.current()
    center.requestAuthorization(options: [.alert, .sound, .badge]) { _, _ in
      center.getNotificationSettings { settings in
        let state = PushPlugin.state(settings)
        PushPlugin.register(state)
        invoke.resolve(["state": state])
      }
    }
  }

  @objc public func token(_ invoke: Invoke) {
    // Registered each time the app asks, as Apple asks (it's quick when
    // nothing changed); Firebase then gives its token, maybe a new one.
    UNUserNotificationCenter.current().getNotificationSettings { settings in
      PushPlugin.register(PushPlugin.state(settings))
    }
    DispatchQueue.main.async {
      if let token = self.token {
        invoke.resolve(["token": token])
        return
      }
      self.waiting.append(invoke)
      NotificationCenter.default.post(name: askNote, object: nil)
      // No token in time (no network, or no Firebase in this build).
      DispatchQueue.main.asyncAfter(deadline: .now() + 20) { [weak self] in
        guard let self = self, let at = self.waiting.firstIndex(where: { $0 === invoke }) else {
          return
        }
        self.waiting.remove(at: at)
        invoke.reject("No push token yet.")
      }
    }
  }

  @objc public func openSettings(_ invoke: Invoke) {
    DispatchQueue.main.async {
      var address = UIApplication.openSettingsURLString
      if #available(iOS 16, *) { address = UIApplication.openNotificationSettingsURLString }
      guard let url = URL(string: address) else {
        invoke.reject("The phone's settings couldn't be opened.")
        return
      }
      UIApplication.shared.open(url) { ok in
        if ok { invoke.resolve() } else { invoke.reject("The phone's settings couldn't be opened.") }
      }
    }
  }
}

// The camera and the photo library ("while using the app"), asked once in
// advance so scanning a code, taking a photo or attaching a picture just
// works. Each answers "granted", "denied" or "prompt" (not asked yet).
extension PushPlugin {
  static func cameraState() -> String {
    switch AVCaptureDevice.authorizationStatus(for: .video) {
    case .authorized: return "granted"
    case .notDetermined: return "prompt"
    default: return "denied"
    }
  }

  static func photosState() -> String {
    switch PHPhotoLibrary.authorizationStatus(for: .readWrite) {
    case .authorized, .limited: return "granted"
    case .notDetermined: return "prompt"
    default: return "denied"
    }
  }

  @objc public func media(_ invoke: Invoke) {
    invoke.resolve(["camera": PushPlugin.cameraState(), "photos": PushPlugin.photosState()])
  }

  /// Asks what hasn't been answered yet: the camera, then the photos.
  @objc public func askMedia(_ invoke: Invoke) {
    let photos = {
      if PushPlugin.photosState() != "prompt" {
        invoke.resolve(["camera": PushPlugin.cameraState(), "photos": PushPlugin.photosState()])
        return
      }
      PHPhotoLibrary.requestAuthorization(for: .readWrite) { _ in
        invoke.resolve(["camera": PushPlugin.cameraState(), "photos": PushPlugin.photosState()])
      }
    }
    if PushPlugin.cameraState() == "prompt" {
      AVCaptureDevice.requestAccess(for: .video) { _ in photos() }
    } else {
      photos()
    }
  }

  /// The catch-up for a sync push is done: the phone may put the app to sleep.
  @objc public func syncDone(_ invoke: Invoke) {
    NotificationCenter.default.post(name: syncDoneNote, object: nil)
    invoke.resolve()
  }

  /// The app's page in the phone's Settings (camera, photos, notifications).
  @objc public func openAppSettings(_ invoke: Invoke) {
    DispatchQueue.main.async {
      guard let url = URL(string: UIApplication.openSettingsURLString) else {
        invoke.reject("The phone's settings couldn't be opened.")
        return
      }
      UIApplication.shared.open(url) { ok in
        if ok { invoke.resolve() } else { invoke.reject("The phone's settings couldn't be opened.") }
      }
    }
  }
}

@_cdecl("init_plugin_push")
func initPlugin() -> Plugin {
  return PushPlugin()
}
