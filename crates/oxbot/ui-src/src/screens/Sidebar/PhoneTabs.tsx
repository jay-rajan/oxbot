// A phone's (or tablet's) way around: the home screen of tiles (Dashboard,
// shown in the sidebar's place) is the first page, every bot and Home view
// opens from it, and each one's back arrow, or Back, returns to it. Back on
// the tiles leaves the app. Draws nothing itself; wider screens have the
// sidebar and none of this (shell.css).
import { useEffect, useRef } from "react";
import { useApp, useSel } from "../../app/context";
import { local } from "../../state/store";
import { useBackCloses } from "../../web/back";
import { usePhone } from "./SideButton";

export function PhoneTabs() {
  const { dispatch } = useApp();
  const sideOpen = useSel((s) => s.ui.sideOpen);
  const known = useSel((s) => !!s.ui.current || s.connection.status === "open");
  const phone = usePhone();

  // The app opens on the tiles, wherever it was left.
  const started = useRef(false);
  useEffect(() => {
    if (started.current || !phone || !known) return;
    started.current = true;
    if (!sideOpen) dispatch(local("ui/side", { open: true }));
  }, [phone, known, sideOpen, dispatch]);

  // Back from a bot or a Home view: the tiles.
  useBackCloses(phone && !sideOpen, () => dispatch(local("ui/side", { open: true })), "view");
  return null;
}
