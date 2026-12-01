// The toast: every message looks the same, a bar across the bottom (the top
// while a dialog or cards are open), shown inside the open dialog (so it's
// above the dialog's backdrop), else on the page. Hides after 10 s, or 15 s
// for an error or what needs Premium (`wide`); a tap hides it sooner.
import { useEffect, useState } from "react";
import { createPortal } from "react-dom";
import { useApp, useSel } from "../../app/context";
import { local } from "../../state/store";
import "./toast.css";

export function Toast() {
  const { dispatch } = useApp();
  const toast = useSel((s) => s.ui.toast);
  const dialog = useSel((s) => s.ui.dialog);
  const [host, setHost] = useState<Element>(document.body);
  useEffect(() => {
    // After the dialog's own render: the topmost open one.
    const find = () => setHost([...document.querySelectorAll("dialog[open]")].pop() ?? document.body);
    find();
    const t = setTimeout(find, 0);
    return () => clearTimeout(t);
  }, [dialog, toast]);
  useEffect(() => {
    if (!toast) return;
    const t = setTimeout(() => dispatch(local("ui/hideToast", { n: toast.n })), toast.wide || toast.error ? 15000 : 10000);
    return () => clearTimeout(t);
  }, [toast, dispatch]);
  return createPortal(
    <div
      className={`toast${toast?.error ? " error" : ""}`}
      id="toast"
      role="status"
      aria-live="polite"
      hidden={!toast}
      onClick={toast ? () => dispatch(local("ui/hideToast", { n: toast.n })) : undefined}
    >
      {toast?.text}
    </div>,
    host,
  );
}
