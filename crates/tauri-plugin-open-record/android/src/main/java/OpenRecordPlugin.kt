package dev.oxbot.openrecord

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.ContentValues
import android.content.Intent
import android.os.Build
import android.provider.MediaStore
import android.webkit.MimeTypeMap
import androidx.core.content.FileProvider
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.io.File

@InvokeArg
class OpenArgs {
    lateinit var path: String
}

@InvokeArg
class DownloadArgs {
    lateinit var path: String
    lateinit var name: String
}

// Opens a kept record in the phone's own app for its kind of file. A copy
// goes in the app's cache (the only folder shared), handed over read-only.
@TauriPlugin
class OpenRecordPlugin(private val activity: Activity) : Plugin(activity) {
    @Command
    fun open(invoke: Invoke) {
        try {
            val args = invoke.parseArgs(OpenArgs::class.java)
            val source = File(args.path)
            val folder = File(activity.cacheDir, "open-record")
            folder.deleteRecursively()
            folder.mkdirs()
            val shared = File(folder, source.name)
            source.copyTo(shared, overwrite = true)
            val uri = FileProvider.getUriForFile(activity, activity.packageName + ".records", shared)
            val ext = shared.extension.lowercase()
            val type = MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext) ?: "*/*"
            val view = Intent(Intent.ACTION_VIEW)
                .setDataAndType(uri, type)
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            activity.startActivity(Intent.createChooser(view, "Open with"))
            invoke.resolve()
        } catch (e: ActivityNotFoundException) {
            invoke.reject("No app on this phone opens this kind of file.")
        } catch (e: Exception) {
            invoke.reject(e.message ?: "The file couldn't be opened.")
        }
    }

    // Saves a copy in the phone's Downloads folder, under its own name and
    // kind (Android 10 and later: no storage permission needed). An older
    // phone gets the share sheet instead (Save to Drive, Files, another
    // app), as the app asks for no storage permission.
    @Command
    fun download(invoke: Invoke) {
        try {
            val args = invoke.parseArgs(DownloadArgs::class.java)
            val source = File(args.path)
            if (!source.isFile) {
                invoke.reject("That file isn't on this phone.")
                return
            }
            // Only a name: no folders, nothing hidden.
            val name = args.name.replace(Regex("[\\\\/:*?\"<>|\\u0000-\\u001f]"), "_").trim().trimStart('.')
                .ifEmpty { source.name }
            val ext = File(name).extension.lowercase()
            val type = MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext) ?: "application/octet-stream"
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                val resolver = activity.contentResolver
                val values = ContentValues().apply {
                    put(MediaStore.Downloads.DISPLAY_NAME, name)
                    put(MediaStore.Downloads.MIME_TYPE, type)
                    put(MediaStore.Downloads.IS_PENDING, 1)
                }
                val uri = resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values)
                    ?: throw Exception("The Downloads folder couldn't be written.")
                try {
                    val out = resolver.openOutputStream(uri)
                        ?: throw Exception("The Downloads folder couldn't be written.")
                    out.use { o -> source.inputStream().use { it.copyTo(o) } }
                    values.clear()
                    values.put(MediaStore.Downloads.IS_PENDING, 0)
                    resolver.update(uri, values, null, null)
                } catch (e: Exception) {
                    resolver.delete(uri, null, null)
                    throw e
                }
                invoke.resolve(JSObject().put("where", "downloads"))
            } else {
                val folder = File(activity.cacheDir, "open-record")
                folder.deleteRecursively()
                folder.mkdirs()
                val shared = File(folder, name)
                source.copyTo(shared, overwrite = true)
                val uri = FileProvider.getUriForFile(activity, activity.packageName + ".records", shared)
                val send = Intent(Intent.ACTION_SEND)
                    .setType(type)
                    .putExtra(Intent.EXTRA_STREAM, uri)
                    .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                activity.startActivity(Intent.createChooser(send, "Save $name"))
                invoke.resolve(JSObject().put("where", "shared"))
            }
        } catch (e: ActivityNotFoundException) {
            invoke.reject("No app on this phone can save this file.")
        } catch (e: Exception) {
            invoke.reject(e.message ?: "The file couldn't be saved.")
        }
    }
}
