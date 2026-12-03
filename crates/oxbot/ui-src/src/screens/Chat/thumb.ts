// A small picture of a photo being sent: shown on its chip while it's
// written about, and kept with the message so the chat shows it.
/** The longest picture the home keeps (oxbot_protocol::MAX_THUMB). */
const MAX_THUMB = 60_000;

/** A JPEG data address of `file` at most `side` pixels across, or null if
 *  it isn't a picture this device can draw (a HEIC on some phones). */
export async function makeThumb(file: Blob, side = 360): Promise<string | null> {
  if (!file.type.startsWith("image/") || typeof createImageBitmap !== "function") return null;
  try {
    const img = await createImageBitmap(file);
    for (const [px, q] of [[side, 0.72], [side, 0.55], [240, 0.5]] as const) {
      const k = Math.min(1, px / Math.max(img.width, img.height));
      const canvas = document.createElement("canvas");
      canvas.width = Math.max(1, Math.round(img.width * k));
      canvas.height = Math.max(1, Math.round(img.height * k));
      canvas.getContext("2d")?.drawImage(img, 0, 0, canvas.width, canvas.height);
      const data = canvas.toDataURL("image/jpeg", q);
      if (data.startsWith("data:image/jpeg;base64,") && data.length <= MAX_THUMB) {
        img.close();
        return data;
      }
    }
    img.close();
  } catch {
    // not a picture it can read
  }
  return null;
}
