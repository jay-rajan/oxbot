// The + at the start of a message box (a bot's chat, and the bar at the foot
// of its page): on a phone a small menu, Camera, Photos or Files; on a
// computer the file picker. Files come from the device itself. On an
// iPhone, Files opens the Files browser straight away (its own "Photo
// Library / Take Photo / Choose File" sheet would repeat our menu).
import { type ChangeEvent, useEffect, useRef, useState } from "react";
import { useApp } from "../../app/context";
import { IconButton } from "../../components/ui";
import { deviceBridge, type MediaPermission } from "../../web/address";

/** Documents (not photos: Photos has those). Naming them is what makes an
 *  iPhone go straight to its Files browser. */
const DOCUMENTS =
  ".pdf,.doc,.docx,.xls,.xlsx,.csv,.ppt,.pptx,.txt,.rtf,.md,.json,.xml,.html,.pages,.numbers,.key,.zip,.ics,.vcf,.eml,.odt,.ods,.odp,.epub,application/pdf,text/plain";

export function Attach(props: {
  id: string;
  label?: string;
  disabled?: boolean;
  /** Not shown for now (the microphone's Cancel is in its place). */
  hidden?: boolean;
  /** Says why not (a toast) and returns true when files can't be added now. */
  blocked?: () => boolean;
  /** The files picked. */
  onFiles: (files: FileList | null) => void;
}) {
  const { id, label = "Attach files", disabled, hidden, blocked, onFiles } = props;
  const touch = typeof matchMedia === "function" && matchMedia("(hover: none)").matches;
  const [menu, setMenu] = useState(false);
  const spot = useRef<HTMLSpanElement>(null);
  const files = useRef<HTMLInputElement>(null);
  const photos = useRef<HTMLInputElement>(null);
  const camera = useRef<HTMLInputElement>(null);
  const app = useApp();
  // Where the camera stands, read as the menu opens: the camera's picker
  // must open within the tap itself, so it can't wait to ask then.
  const [cameraState, setCameraState] = useState<MediaPermission | null>(null);
  useEffect(() => {
    if (!menu) return;
    deviceBridge(window)
      ?.media?.state()
      .then((m) => setCameraState(m.camera))
      .catch(() => {});
  }, [menu]);
  useEffect(() => {
    if (!menu) return;
    const away = (ev: PointerEvent) => {
      if (!spot.current?.contains(ev.target as Node)) setMenu(false);
    };
    document.addEventListener("pointerdown", away);
    return () => document.removeEventListener("pointerdown", away);
  }, [menu]);
  const picked = (ev: ChangeEvent<HTMLInputElement>) => {
    onFiles(ev.currentTarget.files);
    ev.currentTarget.value = "";
  };
  const pick = (input: HTMLInputElement | null) => {
    setMenu(false);
    if (input === camera.current && cameraState === "denied") {
      app.toast("The camera is off for Oxbot. Turn it on in the phone's Settings → Oxbot.", true);
      deviceBridge(window)?.media?.openSettings().catch(() => {});
      return;
    }
    input?.click();
  };
  return (
    <span className="attach-spot" ref={spot} hidden={hidden}>
      <IconButton
        className="icon-btn"
        id={id}
        label={label}
        title={touch ? label : `${label} (you can also drop or paste them)`}
        disabled={disabled}
        aria-haspopup={touch ? "menu" : undefined}
        aria-expanded={touch ? menu : undefined}
        onClick={() => {
          if (blocked?.()) return;
          if (touch) setMenu((o) => !o);
          else files.current?.click();
        }}
      >
        <svg viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round"><path d="M12 5v14M5 12h14" /></svg>
      </IconButton>
      {/* Visually hidden, not `hidden`: iOS opens no picker for an input that isn't laid out. */}
      <input type="file" className="file-input" multiple tabIndex={-1} aria-hidden="true" ref={files} {...(touch ? { accept: DOCUMENTS } : {})} onChange={picked} />
      <input type="file" className="file-input" accept="image/*,video/*" multiple tabIndex={-1} aria-hidden="true" ref={photos} onChange={picked} />
      <input type="file" className="file-input" accept="image/*" capture="environment" tabIndex={-1} aria-hidden="true" ref={camera} onChange={picked} />
      {menu ? (
        <div className="menu-pop attach-menu" role="menu">
          <button type="button" className="menu-item" role="menuitem" onClick={() => pick(camera.current)}>
            Camera
          </button>
          <button type="button" className="menu-item" role="menuitem" onClick={() => pick(photos.current)}>
            Photos
          </button>
          <button type="button" className="menu-item" role="menuitem" onClick={() => pick(files.current)}>
            Files
          </button>
        </div>
      ) : null}
    </span>
  );
}
