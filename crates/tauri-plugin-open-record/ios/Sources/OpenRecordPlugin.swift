import QuickLook
import SwiftRs
import Tauri
import UIKit

struct OpenArgs: Decodable {
  let path: String
}

struct DownloadArgs: Decodable {
  let path: String
  let name: String
}

// Shows a kept record in Quick Look, the iPhone's own viewer for documents,
// pictures and more; its Share button sends it to another app.
class OpenRecordPlugin: Plugin, QLPreviewControllerDataSource {
  private var shown: URL?

  @objc public func open(_ invoke: Invoke) throws {
    let args = try invoke.parseArgs(OpenArgs.self)
    let url = URL(fileURLWithPath: args.path)
    guard FileManager.default.isReadableFile(atPath: url.path) else {
      invoke.reject("That record isn't on this phone.")
      return
    }
    DispatchQueue.main.async {
      self.shown = url
      let preview = QLPreviewController()
      preview.dataSource = self
      self.manager.viewController?.present(preview, animated: true)
      invoke.resolve()
    }
  }

  // An iPhone has no Downloads folder of its own: "Save to Files" exports a
  // copy, under its own name, to the folder the person picks (Downloads,
  // iCloud Drive, On My iPhone).
  @objc public func download(_ invoke: Invoke) throws {
    let args = try invoke.parseArgs(DownloadArgs.self)
    let source = URL(fileURLWithPath: args.path)
    guard FileManager.default.isReadableFile(atPath: source.path) else {
      invoke.reject("That file isn't on this phone.")
      return
    }
    // Only a name: no folders, nothing hidden.
    var name = args.name.components(separatedBy: CharacterSet(charactersIn: "/\\:"))
      .joined(separator: "_")
      .trimmingCharacters(in: .whitespacesAndNewlines)
    while name.hasPrefix(".") { name.removeFirst() }
    if name.isEmpty { name = source.lastPathComponent }
    let folder = FileManager.default.temporaryDirectory
      .appendingPathComponent("download", isDirectory: true)
    let named = folder.appendingPathComponent(name)
    do {
      try? FileManager.default.removeItem(at: folder)
      try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
      try FileManager.default.copyItem(at: source, to: named)
    } catch {
      invoke.reject("The file couldn't be saved: \(error.localizedDescription)")
      return
    }
    DispatchQueue.main.async {
      let picker: UIDocumentPickerViewController
      if #available(iOS 14.0, *) {
        picker = UIDocumentPickerViewController(forExporting: [named], asCopy: true)
      } else {
        picker = UIDocumentPickerViewController(url: named, in: .exportToService)
      }
      guard let shown = self.manager.viewController else {
        invoke.reject("The phone's file saver isn't ready.")
        return
      }
      shown.present(picker, animated: true)
      invoke.resolve(["where": "files"])
    }
  }

  func numberOfPreviewItems(in controller: QLPreviewController) -> Int {
    shown == nil ? 0 : 1
  }

  func previewController(_ controller: QLPreviewController, previewItemAt index: Int)
    -> QLPreviewItem
  {
    (shown ?? URL(fileURLWithPath: "/")) as NSURL
  }
}

@_cdecl("init_plugin_open_record")
func initPlugin() -> Plugin {
  return OpenRecordPlugin()
}
