//! The chat page as one file, its script and stylesheet inside: what the
//! phone app shows. The app carries its own copy (built with it), so it
//! opens at once, asleep home computer or not; the home computer serves the
//! same page to apps made before that.

/// `html` with its `app.js` script and `app.css` link replaced by their
/// contents. A `</script` inside the script is escaped so it can't end it.
/// Right after `<head>` comes the page's own policy ([`csp`]), before
/// anything it covers.
#[must_use]
pub fn inline(html: &str, js: &str, css: &str) -> String {
    let script = js.replace("</script", "<\\/script");
    let style = css.replace("</style", "<\\/style");
    let policy = csp(&script, &style);
    let mut page = String::with_capacity(html.len() + js.len() + css.len() + policy.len());
    for line in html.split_inclusive('\n') {
        let t = line.trim();
        if t.starts_with("<head") {
            page.push_str(line);
            page.push_str("<meta http-equiv=\"Content-Security-Policy\" content=\"");
            page.push_str(&policy);
            page.push_str("\">\n");
        } else if t.starts_with("<script") && t.contains("app.js") {
            page.push_str("<script type=\"module\">");
            page.push_str(&script);
            page.push_str("</script>\n");
        } else if t.starts_with("<link") && t.contains("app.css") {
            page.push_str("<style>");
            page.push_str(&style);
            page.push_str("</style>\n");
        } else {
            page.push_str(line);
        }
    }
    page
}

/// The policy of the page the phone app shows (in a `<meta>`: it isn't
/// fetched by address, so no header reaches it): exactly the inlined
/// `script` and `style` (by their hashes) and the reports' stylesheet,
/// pictures from the page itself, and connections only to the phone app's
/// own bridge (Tauri's `ipc:`, `http://ipc.localhost` on Android).
#[must_use]
pub fn csp(script: &str, style: &str) -> String {
    format!(
        "default-src 'none'; script-src {script}; style-src {style} {report}; \
         img-src 'self' data: blob:; connect-src 'self' ipc: http://ipc.localhost; \
         frame-src 'none'; form-action 'none'; object-src 'none'; base-uri 'none'",
        script = hash(script),
        style = hash(style),
        report = hash(oxbot_protocol::REPORT_STYLE),
    )
}

/// `'sha256-…'` of `text`, as a CSP source.
#[must_use]
pub fn hash(text: &str) -> String {
    let digest = ring::digest::digest(&ring::digest::SHA256, text.as_bytes());
    format!("'sha256-{}'", base64(digest.as_ref()))
}

/// Standard base64 with padding, for CSP hashes.
fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, &b)| n | u32::from(b) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(ABC[(n >> (18 - 6 * i) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn base64_matches_the_standard_examples() {
        assert_eq!(super::base64(b""), "");
        assert_eq!(super::base64(b"f"), "Zg==");
        assert_eq!(super::base64(b"fo"), "Zm8=");
        assert_eq!(super::base64(b"foo"), "Zm9v");
        assert_eq!(super::base64(b"foobar"), "Zm9vYmFy");
    }
}
