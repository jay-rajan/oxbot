package dev.oxbot.gate

import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import android.webkit.WebView
import androidx.activity.OnBackPressedCallback
import androidx.activity.enableEdgeToEdge

class MainActivity : TauriActivity() {
  // Back is the page's first: it closes what's open (a dialog, the list of
  // bots, a bot back to that list) and says whether it did. Only when nothing
  // was open does Back leave the app. The WebView's own history can't do this:
  // it skips steps the page added without a tap (a list opened by Back itself).
  override val handleBackNavigation: Boolean = false
  private var web: WebView? = null

  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
    askForLocalNetwork()
  }

  override fun onWebViewCreate(webView: WebView) {
    web = webView
    onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
      override fun handleOnBackPressed() {
        val view = web
        if (view == null) {
          leave()
          return
        }
        view.evaluateJavascript("(window.oxbotBack ? window.oxbotBack() : false)") { handled ->
          if (handled != "true") leave()
        }
      }

      private fun leave() {
        isEnabled = false
        onBackPressedDispatcher.onBackPressed()
        isEnabled = true
      }
    })
  }

  // oxbot only ever talks to the home computer on home Wi-Fi. From Android 17 that
  // needs the "local network" permission, asked for once.
  private fun askForLocalNetwork() {
    if (Build.VERSION.SDK_INT < 37) return
    val permission = "android.permission.ACCESS_LOCAL_NETWORK"
    if (checkSelfPermission(permission) != PackageManager.PERMISSION_GRANTED) {
      requestPermissions(arrayOf(permission), 7879)
    }
  }
}
