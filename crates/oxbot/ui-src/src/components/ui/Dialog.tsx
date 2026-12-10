// A native <dialog>, opened as a modal while `open` is true. Escape (or the
// browser closing it) calls onClose. Children are drawn only while open (and
// while it animates away), so each opening starts from the current state.
// It rises in and, closing, slides or fades out before it's gone.
//
// Inside, a DialogForm (or DialogFrame) lays it out: a header with the
// title and a close button, a body that scrolls, and a footer that stays
// in view with the buttons.
import { type FormEvent, forwardRef, type PointerEvent as RPointerEvent, type ReactNode, useEffect, useRef, useState } from "react";
import { cx } from "./cx";
import { IconButton } from "./Button";
import { CloseIcon } from "./icons";
import { useBackCloses } from "../../web/back";
import "./dialog.css";

/** The longest a closing dialog waits for its way out to finish. */
const CLOSE_MAX_MS = 500;

export function Dialog({
  id,
  open,
  onClose,
  className,
  labelledBy,
  size = "md",
  children,
}: {
  id: string;
  open: boolean;
  onClose: () => void;
  className?: string;
  labelledBy?: string;
  /** sm 400, md 480, lg 640, xl 860; full fills a phone. */
  size?: "sm" | "md" | "lg" | "xl";
  children: ReactNode;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  const [closing, setClosing] = useState(false);
  // The phone's Back closes it, not the app.
  useBackCloses(open, onClose, `dialog:${id ?? ""}`);
  useEffect(() => {
    const d = ref.current;
    if (!d) return;
    if (open) {
      setClosing(false);
      if (!d.open) d.showModal();
      return;
    }
    if (!d.open) return;
    // Closing: its way out plays first (instant with reduced motion).
    setClosing(true);
    let done = false;
    const finish = () => {
      if (done) return;
      done = true;
      setClosing(false);
      d.close();
    };
    const ended = (ev: AnimationEvent) => {
      if (ev.target === d) finish();
    };
    d.addEventListener("animationend", ended);
    const timer = setTimeout(finish, CLOSE_MAX_MS);
    return () => {
      d.removeEventListener("animationend", ended);
      clearTimeout(timer);
    };
  }, [open]);
  useEffect(() => {
    const d = ref.current;
    if (!d) return;
    const closed = () => onClose();
    // Escape closes it the same animated way.
    const cancel = (ev: Event) => {
      ev.preventDefault();
      onClose();
    };
    d.addEventListener("close", closed);
    d.addEventListener("cancel", cancel);
    return () => {
      d.removeEventListener("close", closed);
      d.removeEventListener("cancel", cancel);
    };
  }, [onClose]);
  // On a phone it's a sheet: drag it down by its handle or header to close
  // it, as phones' own sheets do; let go early and it settles back.
  const drag = useRef<{ y: number; dy: number } | null>(null);
  const down = (ev: RPointerEvent<HTMLDialogElement>) => {
    const t = ev.target as HTMLElement;
    if (!matchMedia("(max-width: 600px)").matches || !t.closest(".dlg-grab, .dlg-head") || t.closest("button, a, input, textarea, select")) return;
    drag.current = { y: ev.clientY, dy: 0 };
    ev.currentTarget.setPointerCapture(ev.pointerId);
    ev.currentTarget.style.transition = "none";
  };
  const move = (ev: RPointerEvent<HTMLDialogElement>) => {
    if (!drag.current) return;
    drag.current.dy = Math.max(0, ev.clientY - drag.current.y);
    ev.currentTarget.style.transform = `translateY(${drag.current.dy}px)`;
  };
  const up = (ev: RPointerEvent<HTMLDialogElement>) => {
    const d = drag.current;
    if (!d) return;
    drag.current = null;
    const el = ev.currentTarget;
    el.style.transition = "";
    if (d.dy > Math.min(140, el.offsetHeight / 4)) {
      el.style.transform = "";
      onClose();
    } else {
      el.style.transform = "";
    }
  };
  return (
    <dialog
      id={id}
      ref={ref}
      className={cx("dlg", `dlg-${size}`, closing && "closing", className)}
      aria-labelledby={labelledBy}
      onPointerDown={down}
      onPointerMove={move}
      onPointerUp={up}
      onPointerCancel={up}
    >
      <div className="dlg-grab" aria-hidden="true" />
      {open || closing ? children : null}
    </dialog>
  );
}

type FrameProps = {
  title: ReactNode;
  titleId?: string;
  /** Shown as a ✕ in the header when given. */
  onClose?: () => void;
  closeId?: string;
  /** Extra things in the header, before the ✕. */
  headerExtra?: ReactNode;
  footer?: ReactNode;
  className?: string;
  bodyClassName?: string;
  children: ReactNode;
};

function Head({ title, titleId, onClose, closeId, headerExtra }: Pick<FrameProps, "title" | "titleId" | "onClose" | "closeId" | "headerExtra">) {
  return (
    <header className="dlg-head">
      <h2 id={titleId} className="dlg-title">
        {title}
      </h2>
      {headerExtra}
      {onClose ? (
        <IconButton label="Close" id={closeId} onClick={onClose} className="dlg-close">
          <CloseIcon />
        </IconButton>
      ) : null}
    </header>
  );
}

/** A dialog laid out as a form: Enter submits, the footer holds its buttons.
 *  Its ref is the <form> (e.g. to tell whether focus is inside it). */
export const DialogForm = forwardRef<
  HTMLFormElement,
  FrameProps & { id?: string; onSubmit: (ev: FormEvent<HTMLFormElement>) => void }
>(function DialogForm({ id, onSubmit, ...frame }, ref) {
  return (
    <form ref={ref} id={id} className={cx("dlg-frame", frame.className)} onSubmit={onSubmit}>
      <Head {...frame} />
      <div className={cx("dlg-body", frame.bodyClassName)}>{frame.children}</div>
      {frame.footer ? <footer className="dlg-foot">{frame.footer}</footer> : null}
    </form>
  );
});

/** A dialog that isn't a form (a report, Settings). */
export function DialogFrame({ id, ...frame }: FrameProps & { id?: string }) {
  return (
    <div id={id} className={cx("dlg-frame", frame.className)}>
      <Head {...frame} />
      <div className={cx("dlg-body", frame.bodyClassName)}>{frame.children}</div>
      {frame.footer ? <footer className="dlg-foot">{frame.footer}</footer> : null}
    </div>
  );
}
