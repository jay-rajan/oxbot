// A small picture of a photo being sent: shown on its chip while it's
// written about, and kept with the message so the chat shows it.
/** The longest picture the home keeps (oxbot_protocol::MAX_THUMB). */
const MAX_THUMB = 60_000;

/** A photo by its type, or by its name when the phone gives no type (an
 *  iPhone's HEIC often comes untyped). */
export function looksLikePhoto(file: Blob): boolean {
  if (file.type.startsWith("image/")) return true;
  const name = (file as File).name ?? "";
  return !file.type && /\.(heic|heif|jpe?g|png|webp|gif|avif)$/i.test(name);
}

/** The picture drawn from `file`: as a bitmap where the device can, else as
 *  an image element (an iPhone shows a HEIC there but can't make it a
 *  bitmap). Null if neither can. */
async function picture(file: Blob): Promise<{ src: CanvasImageSource; width: number; height: number; done: () => void } | null> {
  if (typeof createImageBitmap === "function") {
    try {
      const bmp = await createImageBitmap(file);
      return { src: bmp, width: bmp.width, height: bmp.height, done: () => bmp.close() };
    } catch {
      // Not as a bitmap: try an image element.
    }
  }
  if (typeof Image !== "function" || typeof URL?.createObjectURL !== "function") return null;
  const url = URL.createObjectURL(file);
  try {
    const img = new Image();
    img.src = url;
    await img.decode();
    if (!img.naturalWidth || !img.naturalHeight) {
      URL.revokeObjectURL(url);
      return null;
    }
    return { src: img, width: img.naturalWidth, height: img.naturalHeight, done: () => URL.revokeObjectURL(url) };
  } catch {
    URL.revokeObjectURL(url);
    return null;
  }
}

/** A JPEG data address of `file` at most `side` pixels across, or null if
 *  it isn't a picture this device can draw. */
export async function makeThumb(file: Blob, side = 360): Promise<string | null> {
  if (!looksLikePhoto(file)) return null;
  const pic = await picture(file);
  if (!pic) return null;
  try {
    for (const [px, q] of [[side, 0.72], [side, 0.55], [240, 0.5]] as const) {
      const k = Math.min(1, px / Math.max(pic.width, pic.height));
      const canvas = document.createElement("canvas");
      canvas.width = Math.max(1, Math.round(pic.width * k));
      canvas.height = Math.max(1, Math.round(pic.height * k));
      canvas.getContext("2d")?.drawImage(pic.src, 0, 0, canvas.width, canvas.height);
      const data = canvas.toDataURL("image/jpeg", q);
      if (data.startsWith("data:image/jpeg;base64,") && data.length <= MAX_THUMB) return data;
    }
  } catch {
    // not a picture it can draw
  } finally {
    pic.done();
  }
  return null;
}
