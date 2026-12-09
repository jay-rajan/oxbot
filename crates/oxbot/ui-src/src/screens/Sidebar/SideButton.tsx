// The button at the top left of every view. On a phone (or tablet) it goes
// back to the home screen of tiles; on a wider screen it shows or hides the
// sidebar, as before.
import { useEffect, useState } from "react";
import { useApp, useSel } from "../../app/context";
import { IconButton, MenuIcon } from "../../components/ui";
import { local } from "../../state/store";

const PHONE = "(max-width: 1024px)";

export function usePhone(): boolean {
  const [phone, setPhone] = useState(() => !!globalThis.matchMedia?.(PHONE).matches);
  useEffect(() => {
    const m = globalThis.matchMedia?.(PHONE);
    if (!m) return;
    const on = () => setPhone(m.matches);
    m.addEventListener?.("change", on);
    return () => m.removeEventListener?.("change", on);
  }, []);
  return phone;
}

export function SideButton({ className, id }: { className: string; id?: string }) {
  const { dispatch } = useApp();
  const sideOpen = useSel((s) => s.ui.sideOpen);
  const phone = usePhone();
  // A phone: every view's top left goes back to the home screen of tiles
  // (Settings is your initial there).
  if (phone) {
    return (
      <IconButton className={`${className} to-bots`} id={id} label="Home" onClick={() => dispatch(local("ui/side", { open: true }))}>
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
          <path d="M15 5l-7 7 7 7" />
        </svg>
      </IconButton>
    );
  }
  return (
    <IconButton className={className} id={id} label="Show bots" onClick={() => dispatch(local("ui/side", { open: !sideOpen }))}>
      <MenuIcon />
    </IconButton>
  );
}

/** A name's first letter, as written (an emoji or accent kept whole). */
export function initial(name: string): string {
  const first = [...name.trim()][0] ?? "";
  return first.toLocaleUpperCase();
}

export function GearIcon() {
  return (
    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinejoin="round" aria-hidden="true">
      <path d="M10.3 3h3.4l.5 2.4a7 7 0 0 1 1.9 1.1l2.3-.8 1.7 2.9-1.8 1.6a7 7 0 0 1 0 2.2l1.8 1.6-1.7 2.9-2.3-.8a7 7 0 0 1-1.9 1.1l-.5 2.4h-3.4l-.5-2.4a7 7 0 0 1-1.9-1.1l-2.3.8-1.7-2.9 1.8-1.6a7 7 0 0 1 0-2.2L3.9 8.6l1.7-2.9 2.3.8a7 7 0 0 1 1.9-1.1z" />
      <circle cx="12" cy="12" r="2.8" />
    </svg>
  );
}
