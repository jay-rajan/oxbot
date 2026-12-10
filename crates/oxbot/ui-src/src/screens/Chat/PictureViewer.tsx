// A picture full screen, to look at closely: pinch or double-tap to zoom,
// drag to move. ✕ or the phone's Back closes it.
import { useRef, useState } from "react";
import { vars } from "../../components/ui";
import { useBackCloses } from "../../web/back";
import { FLAT, panFrom, pinchFrom, toggleAt, type View } from "../Cards/zoom";

/** Two taps this close together are a double tap, in ms. */
const DOUBLE_MS = 280;

export function PictureViewer({
  src,
  alt,
  onClose,
  note,
  action,
}: {
  src: string;
  alt: string;
  onClose: () => void;
  /** A line under it in place of the zoom hint ("Getting the full photo…"). */
  note?: string | undefined;
  /** A button under it, e.g. Save or share. */
  action?: { label: string; onClick: () => void } | undefined;
}) {
  useBackCloses(true, onClose, "picture");
  const [view, setView] = useState<View>(FLAT);
  const [ratio, setRatio] = useState(0);
  const viewRef = useRef(view);
  viewRef.current = view;
  const box = useRef<HTMLDivElement>(null);
  const fingers = useRef(new Map<number, { x: number; y: number }>());
  const pinch = useRef<{ start: View; from: number; fx: number; fy: number } | null>(null);
  const drag = useRef<{ x: number; y: number; start: View } | null>(null);
  const lastTap = useRef(0);

  const rect = () => box.current?.getBoundingClientRect();
  const spread = () => {
    const [a = { x: 0, y: 0 }, b = a] = [...fingers.current.values()];
    const r = rect();
    return { d: Math.hypot(a.x - b.x, a.y - b.y), mx: (a.x + b.x) / 2 - (r?.left ?? 0), my: (a.y + b.y) / 2 - (r?.top ?? 0), w: r?.width ?? 1, h: r?.height ?? 1 };
  };
  const down = (e: React.PointerEvent<HTMLDivElement>) => {
    e.currentTarget.setPointerCapture(e.pointerId);
    fingers.current.set(e.pointerId, { x: e.clientX, y: e.clientY });
    if (fingers.current.size === 2) {
      drag.current = null;
      const g = spread();
      pinch.current = { start: viewRef.current, from: g.d, fx: g.mx, fy: g.my };
      return;
    }
    drag.current = { x: e.clientX, y: e.clientY, start: viewRef.current };
  };
  const move = (e: React.PointerEvent<HTMLDivElement>) => {
    if (!fingers.current.has(e.pointerId)) return;
    fingers.current.set(e.pointerId, { x: e.clientX, y: e.clientY });
    const r = rect();
    if (!r) return;
    const pn = pinch.current;
    if (pn && fingers.current.size === 2) {
      const g = spread();
      setView(pinchFrom(pn.start, pn.from, pn.fx, pn.fy, g.d, g.mx, g.my, g.w, g.h));
      return;
    }
    const d = drag.current;
    if (d && d.start.s > 1) setView(panFrom(d.start, e.clientX - d.x, e.clientY - d.y, r.width, r.height));
  };
  const up = (e: React.PointerEvent<HTMLDivElement>) => {
    fingers.current.delete(e.pointerId);
    if (pinch.current) {
      if (fingers.current.size < 2) pinch.current = null;
      drag.current = null;
      return;
    }
    const d = drag.current;
    drag.current = null;
    const r = rect();
    if (!d || !r || Math.hypot(e.clientX - d.x, e.clientY - d.y) > 8) return;
    const now = Date.now();
    if (now - lastTap.current < DOUBLE_MS) {
      lastTap.current = 0;
      setView(toggleAt(viewRef.current, e.clientX - r.left, e.clientY - r.top, r.width, r.height));
    } else lastTap.current = now;
  };

  return (
    <div className="picture-viewer" role="dialog" aria-modal="true" aria-label={alt}>
      <button type="button" className="picture-close" aria-label="Close" onClick={onClose}>
        ✕
      </button>
      <div
        ref={box}
        className="picture-box"
        style={ratio ? vars({ ratio }) : undefined}
        onPointerDown={down}
        onPointerMove={move}
        onPointerUp={up}
        onPointerCancel={(e) => {
          fingers.current.delete(e.pointerId);
          pinch.current = null;
          drag.current = null;
        }}
      >
        <img
          src={src}
          alt={alt}
          draggable={false}
          onLoad={(e) => setRatio(e.currentTarget.naturalWidth / Math.max(1, e.currentTarget.naturalHeight))}
          style={vars({ zx: `${view.x}px`, zy: `${view.y}px`, zs: view.s })}
        />
      </div>
      <div className="picture-foot">
        <p className="picture-hint">{note ?? (view.s > 1 ? "Drag to move · double-tap to zoom out" : "Pinch or double-tap to zoom")}</p>
        {action ? (
          <button type="button" className="picture-action" onClick={action.onClick}>
            {action.label}
          </button>
        ) : null}
      </div>
    </div>
  );
}
