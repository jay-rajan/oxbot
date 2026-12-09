// "Updating…": a small pill at the top of the screen while new things come
// from the home (a phone that missed some, waking it). Everything already on
// the phone stays on screen and usable underneath; nothing changing, no pill.
import { useSel } from "../app/context";
import { usePhone } from "../screens/Sidebar/SideButton";
import "./updating.css";

export function Updating() {
  // A phone's tiles say it under their header instead (Dashboard).
  const sideOpen = useSel((s) => s.ui.sideOpen);
  const phone = usePhone();
  const tiles = sideOpen && phone;
  const updating = useSel((s) => s.connection.updating) && !tiles;
  return (
    <div className={updating ? "updating-pill on" : "updating-pill"} id="updatingPill" role="status" aria-live="polite">
      {updating ? "Updating…" : ""}
    </div>
  );
}
