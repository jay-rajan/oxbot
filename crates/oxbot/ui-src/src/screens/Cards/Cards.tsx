// Cards: sign-ins, changes (red), uploads (amber), new bots, tasks for
// private bots, scripts and schedules. Nothing happens until the user
// answers. A bot's cards show in its own chat, oldest first, so the newest
// sits right above the message box; other bots waiting for an answer get one
// line above them (Waiting), with Open to go there.
import { type ReactNode, useEffect, useLayoutEffect, useRef, useState } from "react";
import { FLAT, panFrom, pinchFrom, toggleAt, toPage, type View } from "./zoom";
import { useApp, useSel } from "../../app/context";
import { Banner, Button, type ButtonKind, Card, Checkbox, cx, Field, Input, Select, TextArea, vars } from "../../components/ui";
import type { Answer, ClientMsg, ScheduleEdit, SignInChoice, SignInField, SignInInput } from "../../net/protocol";
import {
  type CardApproval,
  type CardSignIn,
  type SignInFrame,
  cardList,
  DAYS,
  editOf,
  ruleOf,
  SCHED_KINDS,
  type SchedEdit,
  splitCards,
} from "../../state/cards";
import { local } from "../../state/store";
import { useBackCloses } from "../../web/back";
import { expose, exposeFn } from "../../web/testBridge";
import "./cards.css";

/** Seconds left of `total`, counting down from when it first showed. */
function useCountdown(total: number): number {
  const [left, setLeft] = useState(total);
  useEffect(() => {
    const start = Date.now();
    const tick = setInterval(() => {
      setLeft(Math.max(0, total - Math.floor((Date.now() - start) / 1000)));
    }, 1000);
    return () => clearInterval(tick);
  }, [total]);
  return left;
}

/** A long task checking in: it keeps going when the time runs out. */
function CheckIn({ who, steps, seconds, onGo, onStop }: { who: string; steps: string; seconds: number; onGo: () => void; onStop: () => void }) {
  const left = useCountdown(seconds);
  return (
    <Card className="checkpoint" title={`${who} has taken ${steps}`}>
      <p className="plan-text">It wrote where it is in the chat. It keeps going in {left} s unless you stop it.</p>
      <div className="btn-row btns">
        <Btn label="Keep going" kind="primary" onClick={onGo} />
        <Btn label="Stop" kind="secondary" cls="deny" onClick={onStop} />
      </div>
    </Card>
  );
}

/** How often the sign-in picture refreshes, in ms. */
const FRAME_MS = 500;
/** Two taps this close together are a double tap (zoom), in ms. */
const DOUBLE_MS = 280;
/** Screens this narrow (a phone) open the sign-in full screen. */
const PHONE = "(max-width: 700px)";

/** The sign-in page, live from the home computer: tap it, type into it.
 * Works on any device; the home computer does the browsing. On a phone the
 * picture is small, so a double tap zooms in on that spot (drag to move,
 * double tap again to zoom out); a single tap clicks there. */
function SignInView({ id, frame, send }: { id: number; frame: SignInFrame | undefined; send: (m: ClientMsg) => void }) {
  const [text, setText] = useState("");
  const [view, setView] = useState<View>(FLAT);
  const [dragging, setDragging] = useState(false);
  const viewRef = useRef(view);
  viewRef.current = view;
  const box = useRef<HTMLDivElement>(null);
  const press = useRef<{ x: number; y: number; start: View; moved: boolean } | null>(null);
  const lastTap = useRef<{ t: number; x: number; y: number } | null>(null);
  const pending = useRef<ReturnType<typeof setTimeout> | null>(null);
  // The desktop site first (sites' full sign-in pages, zoomable); "Phone
  // site" asks for the page at a phone's width, its mobile layout.
  const [desktop, setDesktop] = useState(true);
  // On a phone, the whole screen for the page, the typing box and keys (a
  // card is small); Exit full screen goes back to the card in the chat.
  const [full, setFull] = useState(() => !!window.matchMedia?.(PHONE).matches);
  // The phone's Back leaves full screen for the card in the chat (Full
  // screen and Start again are there), not the chat itself.
  useBackCloses(full, () => setFull(false), "card");
  // After a tap, typing or a key: where the tap was (a dot that fades), and
  // "Loading…" until the page's next picture comes.
  const [busy, setBusy] = useState(false);
  const [dot, setDot] = useState<{ x: number; y: number; n: number } | null>(null);
  const busySince = useRef("");
  useEffect(() => {
    if (busy && frame?.image && frame.image !== busySince.current) setBusy(false);
  }, [busy, frame?.image]);
  useEffect(() => {
    if (!busy) return;
    const t = setTimeout(() => setBusy(false), 8000);
    return () => clearTimeout(t);
  }, [busy]);
  // Fingers on the picture now (pointer id → where), for a pinch.
  const fingers = useRef(new Map<number, { x: number; y: number }>());
  const pinch = useRef<{ start: View; from: number; fx: number; fy: number } | null>(null);
  useEffect(() => {
    send({ type: "sign_in_input", id, input: { kind: "view", desktop } });
    setView(FLAT);
  }, [id, desktop, send]);
  useEffect(() => {
    const ask = () => {
      if (!document.hidden) send({ type: "sign_in_frame", id, full: false });
    };
    ask();
    const tick = setInterval(ask, FRAME_MS);
    return () => {
      clearInterval(tick);
      if (pending.current) clearTimeout(pending.current);
    };
  }, [id, send]);
  const input = (input: SignInInput) => {
    if (input.kind !== "view") {
      busySince.current = frame?.image ?? "";
      setBusy(true);
    }
    send({ type: "sign_in_input", id, input });
  };
  const where = (e: React.PointerEvent) => {
    const r = box.current!.getBoundingClientRect();
    return { px: e.clientX - r.left, py: e.clientY - r.top, w: r.width, h: r.height };
  };
  // Two fingers: how far apart, and the middle (in box pixels).
  const spread = () => {
    const [a = { x: 0, y: 0 }, b = a] = [...fingers.current.values()];
    const r = box.current!.getBoundingClientRect();
    return { d: Math.hypot(a.x - b.x, a.y - b.y), mx: (a.x + b.x) / 2 - r.left, my: (a.y + b.y) / 2 - r.top, w: r.width, h: r.height };
  };
  const down = (e: React.PointerEvent<HTMLDivElement>) => {
    if (!frame || !box.current) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    fingers.current.set(e.pointerId, { x: e.clientX, y: e.clientY });
    if (fingers.current.size === 2) {
      // A pinch: no tap, no drag, and a pending tap is called off.
      press.current = null;
      if (pending.current) clearTimeout(pending.current);
      pending.current = null;
      lastTap.current = null;
      const g = spread();
      pinch.current = { start: viewRef.current, from: g.d, fx: g.mx, fy: g.my };
      return;
    }
    if (fingers.current.size > 2) return;
    press.current = { x: e.clientX, y: e.clientY, start: viewRef.current, moved: false };
  };
  const lift = (e: React.PointerEvent<HTMLDivElement>) => {
    fingers.current.delete(e.pointerId);
    if (pinch.current) {
      // The rest of a pinch isn't a tap or a drag.
      if (fingers.current.size < 2) pinch.current = null;
      press.current = null;
      return true;
    }
    return false;
  };
  const move = (e: React.PointerEvent<HTMLDivElement>) => {
    if (fingers.current.has(e.pointerId)) fingers.current.set(e.pointerId, { x: e.clientX, y: e.clientY });
    const pn = pinch.current;
    if (pn && fingers.current.size === 2) {
      const g = spread();
      setDragging(true);
      setView(pinchFrom(pn.start, pn.from, pn.fx, pn.fy, g.d, g.mx, g.my, g.w, g.h));
      return;
    }
    const p = press.current;
    if (!p || !box.current) return;
    const dx = e.clientX - p.x;
    const dy = e.clientY - p.y;
    if (!p.moved && Math.hypot(dx, dy) < 8) return;
    p.moved = true;
    if (p.start.s > 1) {
      setDragging(true);
      const { w, h } = where(e);
      setView(panFrom(p.start, dx, dy, w, h));
    }
  };
  const up = (e: React.PointerEvent<HTMLDivElement>) => {
    if (lift(e)) {
      setDragging(false);
      return;
    }
    const p = press.current;
    press.current = null;
    setDragging(false);
    if (!p || p.moved || !frame || !box.current) return;
    const { px, py, w, h } = where(e);
    const now = Date.now();
    const last = lastTap.current;
    if (last && now - last.t < DOUBLE_MS && Math.hypot(px - last.x, py - last.y) < 40) {
      // A double tap: zoom, and the first tap doesn't click.
      if (pending.current) clearTimeout(pending.current);
      pending.current = null;
      lastTap.current = null;
      setView(toggleAt(viewRef.current, px, py, w, h));
      return;
    }
    lastTap.current = { t: now, x: px, y: py };
    setDot((d) => ({ x: px, y: py, n: (d?.n ?? 0) + 1 }));
    const at = toPage(viewRef.current, px, py, w, h, frame.width, frame.height);
    pending.current = setTimeout(() => {
      pending.current = null;
      input({ kind: "tap", ...at });
    }, DOUBLE_MS);
  };
  const typeOnly = () => {
    if (!text) return;
    input({ kind: "text", text });
    setText("");
  };
  // Types what's in the box (if anything), then presses Enter.
  const sendText = () => {
    if (text) input({ kind: "text", text });
    input({ kind: "key", key: "Enter" });
    setText("");
  };
  const zoomed = view.s > 1;
  // Typing into whatever is tapped on the page, and its keys.
  const typeOnPage = (
    <>
      <div className="signin-type">
          <Input
            id={`signin-text-${id}`}
            value={text}
            placeholder="Tap a field above, then type here"
            autoComplete="off"
            enterKeyHint="send"
            onChange={(e) => setText(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                e.preventDefault();
                sendText();
              }
            }}
          />
          <Btn label="Send" kind="primary" onClick={sendText} />
        </div>
        <div className="signin-keys">
          <Btn label="Type only" kind="quiet" onClick={typeOnly} />
          <Btn label="Tab" kind="quiet" onClick={() => input({ kind: "key", key: "Tab" })} />
          <Btn label="⌫" kind="quiet" onClick={() => input({ kind: "key", key: "Backspace" })} />
          <Btn label="▲" kind="quiet" onClick={() => input({ kind: "scroll", dy: -400 })} />
          <Btn label="▼" kind="quiet" onClick={() => input({ kind: "scroll", dy: 400 })} />
        </div>
    </>
  );
  return (
    <div className={cx("signin-view", full && "full")}>
      {frame ? (
        <>
          <div className="signin-top">
            <div className="where">{frame.url}</div>
            <button type="button" className="signin-site" onClick={() => setFull((f) => !f)}>
              {full ? "Exit full screen" : "Full screen"}
            </button>
          </div>
          <div
            ref={box}
            className={`signin-box${zoomed ? " zoomed" : ""}`}
            style={frame.width > 0 && frame.height > 0 ? vars({ ratio: frame.width / frame.height }) : undefined}
            onPointerDown={down}
            onPointerMove={move}
            onPointerUp={up}
            onPointerCancel={(e) => {
              lift(e);
              press.current = null;
              setDragging(false);
            }}
          >
            <img
              className={`signin-page${dragging ? " dragging" : ""}`}
              alt="The sign-in page"
              draggable={false}
              src={`data:image/jpeg;base64,${frame.image}`}
              // The page's own shape, not the picture's: a browser on a
              // virtual screen may send a narrow (phone-width) page as a
              // window-sized picture, which would show stretched.
              style={{
                ...vars({ zx: `${view.x}px`, zy: `${view.y}px`, zs: view.s }),
                ...(frame.width > 0 && frame.height > 0 ? { aspectRatio: `${frame.width} / ${frame.height}` } : {}),
              }}
            />
            {dot ? <span key={dot.n} className="signin-dot" style={{ left: dot.x, top: dot.y }} /> : null}
            {busy ? <span className="signin-busy">Loading…</span> : null}
          </div>
          <div className="signin-hint">
            <span>{zoomed ? "Drag to move · double-tap to zoom out" : "Tap to click · double-tap to zoom in"}</span>
            <button type="button" className="signin-site" onClick={() => setDesktop((d) => !d)}>
              {desktop ? "Phone site" : "Desktop site"}
            </button>
            <button
              type="button"
              className="signin-site signin-again"
              title="Closes any pop-ups and loads the site's sign-in page again"
              onClick={() => {
                setView(FLAT);
                input({ kind: "restart" });
              }}
            >
              Start again
            </button>
          </div>
        </>
      ) : (
        <div className="signin-opening" role="status">
          <span className="signin-spin" aria-hidden="true" />
          Opening a sign-in window…
        </div>
      )}
      {frame?.fields?.length ? <SignInForm key={frame.url} fields={frame.fields} url={frame.url} input={input} /> : null}
      {/* With the page's own boxes above, tapping and typing on the page is
          for what they don't cover (a picture to tap, a code elsewhere). */}
      {frame?.fields?.some((f) => f.kind !== "remember") ? (
        <details className="signin-more">
          <summary>Tap and type on the page instead</summary>
          {typeOnPage}
        </details>
      ) : (
        typeOnPage
      )}
      {/* Full screen covers the card: its answers are here too, always in
          sight at the bottom. */}
      {full ? (
        <div className="signin-done btn-row">
          <Btn label="I'm signed in" kind="primary" onClick={() => send({ type: "sign_in_done", id })} />
          <Btn label="Cancel" kind="secondary" onClick={() => send({ type: "cancel_sign_in", id })} />
        </div>
      ) : null}
    </div>
  );
}

/** The site's name from a page's address ("walmart.ca"). */
function siteOf(url: string): string {
  try {
    return new URL(url).hostname.replace(/^www\./, "");
  } catch {
    return "the site";
  }
}

const FIELD_NAME: Record<string, string> = { username: "Email or username", password: "Password", code: "Code" };

/** The page's sign-in boxes as the device's own fields: typed here, sent
 *  into those boxes on the page, then the form. A password manager can
 *  fill them. The site's own "remember me" as a tick, set on the page as
 *  chosen. */
function SignInForm({ fields, url, input }: { fields: SignInField[]; url: string; input: (i: SignInInput) => void }) {
  const boxes = fields.filter((f) => f.kind !== "remember");
  const remember = fields.find((f) => f.kind === "remember");
  const [values, setValues] = useState<Record<string, string>>({});
  const [keep, setKeep] = useState(true);
  const site = siteOf(url);
  if (!boxes.length) return null;
  const submit = (e: React.FormEvent) => {
    e.preventDefault();
    for (const f of boxes) {
      const v = values[f.id];
      if (v) input({ kind: "fill", field: f.id, text: v });
    }
    if (remember && keep !== remember.checked) input({ kind: "check", field: remember.id, on: keep });
    const last = boxes[boxes.length - 1];
    if (last) input({ kind: "submit", field: last.id });
    setValues({});
  };
  return (
    <form className="signin-form" onSubmit={submit} autoComplete="on">
      {boxes.map((f) => (
        <Field key={f.id} label={f.label || FIELD_NAME[f.kind] || "Text"}>
          <Input
            id={`signin-${f.kind}-${f.id.replace(/\W/g, "-")}`}
            name={f.kind}
            type={f.kind === "password" ? "password" : "text"}
            autoComplete={f.kind === "password" ? "current-password" : f.kind === "code" ? "one-time-code" : "username"}
            autoCapitalize="off"
            autoCorrect="off"
            spellCheck={false}
            inputMode={f.kind === "username" && /mail/i.test(f.label) ? "email" : undefined}
            placeholder={f.filled ? "Already filled on the page: type to replace" : undefined}
            value={values[f.id] ?? ""}
            onChange={(e) => {
              const v = e.target.value;
              setValues((all) => ({ ...all, [f.id]: v }));
            }}
          />
        </Field>
      ))}
      {remember ? (
        <Checkbox checked={keep} onChange={() => setKeep((k) => !k)}>
          {`Keep me signed in on ${site} (the site's own “${remember.label || "Remember me"}”)`}
        </Checkbox>
      ) : null}
      <Button kind="primary" type="submit">
        Sign in
      </Button>
      <p className="signin-private">
        {`What you type goes only to your family's home computer, straight into ${site}. The AI never sees it, and oxbot doesn't keep it.`}
      </p>
    </form>
  );
}

/** How often a sign-in step's page is looked at again, in ms. */
const STEP_MS = 3000;
/** After an answer, how soon the next step is asked for, in ms. */
const STEP_AFTER_MS = 1500;

/** A step's page as a string, to tell a new step from the same one. */
function stepKey(f: SignInFrame | undefined): string {
  if (!f) return "";
  return [f.url, f.heading ?? "", ...(f.fields ?? []).map((x) => `${x.id}:${x.kind}`), ...(f.choices ?? []).map((c) => c.id)].join("|");
}

/** A sign-in in steps (a home with `sign_in_steps`): the whole page as a
 *  picture, then a secure form for what it asks now (its boxes, its choices,
 *  its main button). Sent, the home types it into the page and presses on;
 *  the next step follows, until the home sees the person signed in (the
 *  card goes by itself). Tapping on the page itself is the fallback. */
function SignInSteps({
  s,
  step,
  live,
  taps,
  send,
}: {
  s: CardSignIn;
  step: SignInFrame | undefined;
  live: SignInFrame | undefined;
  /** The home takes taps on the picture (`sign_in_page_taps`). */
  taps: boolean;
  send: (m: ClientMsg) => void;
}) {
  const id = s.id;
  const [big, setBig] = useState(false);
  const [onPage, setOnPage] = useState(false);
  const [showPage, setShowPage] = useState(false);
  // After an answer: "Checking the page…" until the step changes (or 10 s).
  const [sent, setSent] = useState<string | null>(null);
  const key = stepKey(step);
  useEffect(() => {
    if (sent !== null && key !== sent) setSent(null);
  }, [key, sent]);
  useEffect(() => {
    if (sent === null) return;
    const t = setTimeout(() => setSent(null), 10000);
    return () => clearTimeout(t);
  }, [sent]);
  useEffect(() => {
    const ask = () => {
      if (!document.hidden) send({ type: "sign_in_frame", id, full: true });
    };
    ask();
    const tick = setInterval(ask, STEP_MS);
    return () => clearInterval(tick);
  }, [id, send]);
  const answer = (inputs: SignInInput[]) => {
    setSent(key);
    for (const input of inputs) send({ type: "sign_in_input", id, input });
    setTimeout(() => send({ type: "sign_in_frame", id, full: true }), STEP_AFTER_MS);
  };
  // A tap on the picture: the home taps the same spot on the page (a box
  // tapped there joins the form); then a fresh look. Keyboard presses
  // (no pointer position) enlarge it instead.
  const tapPicture = (e: React.MouseEvent<HTMLButtonElement>) => {
    const img = e.currentTarget.querySelector("img");
    if (!taps || !img || e.detail === 0 || !img.naturalWidth) {
      setBig((b) => !b);
      return;
    }
    const r = img.getBoundingClientRect();
    const x = Math.round(((e.clientX - r.left) / r.width) * img.naturalWidth);
    const y = Math.round(((e.clientY - r.top) / r.height) * img.naturalHeight);
    send({ type: "sign_in_input", id, input: { kind: "tap_page", x, y } });
    setTimeout(() => send({ type: "sign_in_frame", id, full: true }), STEP_AFTER_MS);
  };
  const site = step ? siteOf(step.url) : s.site;
  const asks = !!step && ((step.fields ?? []).some((f) => f.kind !== "remember") || (step.choices ?? []).length > 0 || !!step.button);
  return (
    <div className="signin-steps">
      {step ? (
        <>
          <div className="signin-step-head">
            <div className="signin-heading">{step.heading || `Sign in to ${site}`}</div>
            <div className="where">{step.url}</div>
          </div>
          {sent !== null ? (
            <div className="signin-opening" role="status">
              <span className="signin-spin" aria-hidden="true" />
              Checking the page…
            </div>
          ) : asks ? (
            <StepForm key={key} step={step} site={site} answer={answer} />
          ) : (
            <div className="signin-opening" role="status">
              <span className="signin-spin" aria-hidden="true" />
              Nothing to fill in here: looking at the page…
            </div>
          )}
          {/* The page itself, folded away: what signing in needs is above. */}
          <details className="signin-page-fold" open={showPage} onToggle={(e) => setShowPage((e.target as HTMLDetailsElement).open)}>
            <summary>See the page</summary>
            <button
              type="button"
              className={cx("signin-snap", big && "big", taps && "taps")}
              aria-label={taps ? `The page on ${site}: tap a box or button in it to use it` : big ? "Show the page smaller" : "Show the whole page larger"}
              aria-expanded={taps ? undefined : big}
              onClick={tapPicture}
            >
              <img src={`data:image/jpeg;base64,${step.image}`} alt={`The page on ${site} as it looks now`} draggable={false} />
            </button>
            {taps ? (
              <div className="signin-snap-bar">
                <span>Tap a box or button in the picture to use it.</span>
                <button type="button" className="linkish" onClick={() => setBig((b) => !b)} aria-expanded={big}>
                  {big ? "Smaller" : "Larger"}
                </button>
              </div>
            ) : null}
          </details>
        </>
      ) : (
        <div className="signin-opening" role="status">
          <span className="signin-spin" aria-hidden="true" />
          Opening the sign-in page…
        </div>
      )}
      <details className="signin-more" open={onPage} onToggle={(e) => setOnPage((e.target as HTMLDetailsElement).open)}>
        <summary>Something else? Use the page itself</summary>
        {onPage ? (
          <>
            <SignInView id={id} frame={live} send={send} />
            <div className="btn-row">
              <Btn label="I'm signed in" kind="secondary" onClick={() => send({ type: "sign_in_done", id })} />
            </div>
          </>
        ) : null}
      </details>
    </div>
  );
}

/** A step's secure form: the page's boxes as the device's own fields, its
 *  radio choices as a list and its button choices as buttons, its "remember
 *  me", and Send named like the page's own button. */
function StepForm({ step, site, answer }: { step: SignInFrame; site: string; answer: (inputs: SignInInput[]) => void }) {
  const boxes = (step.fields ?? []).filter((f) => f.kind !== "remember");
  const remember = (step.fields ?? []).find((f) => f.kind === "remember");
  const radios = (step.choices ?? []).filter((c) => c.kind === "radio");
  const buttons = (step.choices ?? []).filter((c) => c.kind !== "radio");
  const [values, setValues] = useState<Record<string, string>>({});
  const [keep, setKeep] = useState(true);
  const [picked, setPicked] = useState<string | null>(() => radios.find((r) => r.checked)?.id ?? null);
  // What's typed and ticked goes into the page first, whatever is pressed.
  const typed = (): SignInInput[] => {
    const out: SignInInput[] = [];
    for (const f of boxes) {
      const v = values[f.id];
      if (v) out.push({ kind: "fill", field: f.id, text: v });
    }
    if (remember && keep !== remember.checked) out.push({ kind: "check", field: remember.id, on: keep });
    return out;
  };
  const sendable = boxes.length > 0 || radios.length > 0 || !!step.button;
  const submit = (e: React.FormEvent) => {
    e.preventDefault();
    const out = typed();
    if (picked) out.push({ kind: "press", field: picked });
    if (step.button) out.push({ kind: "press", field: step.button.id });
    else {
      const last = boxes[boxes.length - 1];
      if (last) out.push({ kind: "submit", field: last.id });
    }
    setValues({});
    answer(out);
  };
  const choose = (c: SignInChoice) => {
    setValues({});
    answer([...typed(), { kind: "press", field: c.id }]);
  };
  return (
    <form className="signin-form" onSubmit={submit} autoComplete="on">
      {boxes.map((f, i) => (
        <Field key={f.id} label={f.label || FIELD_NAME[f.kind] || "Text"}>
          <Input
            id={`signin-${f.kind}-${f.id.replace(/\W/g, "-")}`}
            name={f.kind === "text" ? `text-${i}` : f.kind}
            type={f.kind === "password" ? "password" : "text"}
            autoComplete={f.kind === "password" ? "current-password" : f.kind === "code" ? "one-time-code" : f.kind === "username" ? "username" : "off"}
            autoCapitalize="off"
            autoCorrect="off"
            spellCheck={false}
            inputMode={f.kind === "code" ? "numeric" : f.kind === "username" && /mail/i.test(f.label) ? "email" : undefined}
            placeholder={f.filled ? "Already filled on the page: type to replace" : undefined}
            value={values[f.id] ?? ""}
            onChange={(e) => {
              const v = e.target.value;
              setValues((all) => ({ ...all, [f.id]: v }));
            }}
          />
        </Field>
      ))}
      {radios.length ? (
        <fieldset className="signin-choices">
          <legend>Choose one</legend>
          {radios.map((c) => (
            <label key={c.id} className="signin-choice">
              <input type="radio" name="signin-choice" checked={picked === c.id} onChange={() => setPicked(c.id)} />
              <span>{c.label}</span>
            </label>
          ))}
        </fieldset>
      ) : null}
      {remember ? (
        <Checkbox checked={keep} onChange={() => setKeep((k) => !k)}>
          {`Keep me signed in on ${site} (the site's own “${remember.label || "Remember me"}”)`}
        </Checkbox>
      ) : null}
      {sendable ? (
        <Button kind="primary" type="submit" disabled={radios.length > 0 && !picked && !boxes.length}>
          {step.button?.label || "Send"}
        </Button>
      ) : null}
      {buttons.length ? (
        <div className="signin-buttons" role="group" aria-label="Or choose">
          {buttons.map((c) => (
            <Button key={c.id} kind="secondary" type="button" onClick={() => choose(c)}>
              {c.label}
            </Button>
          ))}
        </div>
      ) : null}
      <p className="signin-private">
        {`🔒 Sent securely to your home computer and typed straight into ${site}. Passwords and codes aren't stored, and the AI never sees them.`}
      </p>
    </form>
  );
}

/** A card's button; `cls` names it for the eye ("deny") as before. */
function Btn({ label, kind, cls, onClick }: { label: string; kind: ButtonKind; cls?: string; onClick: () => void }) {
  return (
    <Button kind={kind} className={cls} onClick={onClick}>
      {label}
    </Button>
  );
}

/** Where the card area shows the newest card from its heading down (the bottom, when that card fits). */
function newestTop(box: HTMLElement): number {
  const last = box.lastElementChild;
  if (!last) return 0;
  const want = box.scrollTop + last.getBoundingClientRect().top - box.getBoundingClientRect().top - 10;
  return Math.max(0, Math.min(want, box.scrollHeight - box.clientHeight));
}

export function Cards() {
  const { store, send } = useApp();
  const cards = useSel((s) => s.cards);
  const byId = useSel((s) => s.bots.byId);
  const current = useSel((s) => s.ui.current);
  // The home answers sign-ins in steps (the whole page, a form per step).
  const steps = useSel((s) => s.connection.features.includes("sign_in_steps"));
  const taps = useSel((s) => s.connection.features.includes("sign_in_page_taps"));
  const all = cardList(cards);
  const list = splitCards(all, current, (id) => id in byId).here;
  const botName = (id: string) => byId[id]?.name || id;

  const boxRef = useRef<HTMLDivElement>(null);
  const follow = useRef(true);
  const shown = useRef(new Set<string>());
  const bigShots = useRef(new Set<string>()); // cards whose screenshot the user enlarged

  useEffect(() => {
    expose("approvals", () => new Map(Object.values(store.getState().cards.approvals).map((a) => [a.id, a])));
    // The page redraws itself; tests call this to check a redraw keeps the scroll.
    exposeFn("renderCards", () => {});
  }, [store]);

  const keys = list.map((c) => c.key).join(",");
  useLayoutEffect(() => {
    const box = boxRef.current;
    if (!box) return;
    const now = keys ? keys.split(",") : [];
    const fresh = now.some((k) => !shown.current.has(k));
    shown.current = new Set(now);
    for (const k of [...bigShots.current]) if (!shown.current.has(k)) bigShots.current.delete(k);
    // A new card scrolls into view; otherwise stay where the user was.
    if (fresh) {
      box.scrollTop = newestTop(box);
      follow.current = true;
    } else if (follow.current) box.scrollTop = Math.max(box.scrollTop, newestTop(box));
    document.title = all.length ? `⚠ (${all.length}) oxbot` : "oxbot";
    document.body.classList.toggle("has-cards", now.length > 0);
  }, [keys, all.length]);

  const onScroll = () => {
    const box = boxRef.current;
    if (box) follow.current = box.scrollTop >= newestTop(box) - 8;
  };
  // A screenshot finished loading: keep showing the newest card if the user was.
  const onLoad = () => {
    const box = boxRef.current;
    if (box && follow.current) box.scrollTop = Math.max(box.scrollTop, newestTop(box));
  };

  const answer = (id: number, ans: Answer, schedule: ScheduleEdit | null = null) =>
    send({ type: "answer", id, answer: ans, schedule });

  function signInCard(s: CardSignIn) {
    if (steps && s.window_open)
      return (
        // Signing in takes the whole screen: on a phone the card's form
        // and the page don't fit beside the chat.
        <Card className="signin full" key={`s:${s.id}`} title={`${botName(s.bot)} needs you to sign in to ${s.site}${s.before ? ` before ${s.before}` : ""}`}>
          <SignInSteps s={s} step={cards.signInSteps[s.id]} live={cards.signInFrames[s.id]} taps={taps} send={send} />
          <div className="btn-row btns">
            <Btn label="Cancel" kind="secondary" onClick={() => send({ type: "cancel_sign_in", id: s.id })} />
          </div>
        </Card>
      );
    return (
      <Card className="signin" key={`s:${s.id}`} title={`${botName(s.bot)} needs you to sign in to ${s.site}${s.before ? ` before ${s.before}` : ""}`}>
        <div className="where">
          {s.window_open
            ? `Opening a sign-in window for ${s.site} here in the chat. Sign in, then press I'm signed in. Bots never see your password.`
            : `${s.why ? `${s.why}. ` : ""}You type your password yourself, from this device. Every bot then stays signed in.`}
        </div>
        {s.window_open ? <SignInView id={s.id} frame={cards.signInFrames[s.id]} send={send} /> : null}
        <div className="btn-row btns">
          {s.window_open ? (
            <Btn label="I'm signed in" kind="primary" onClick={() => send({ type: "sign_in_done", id: s.id })} />
          ) : (
            <Btn label="Sign in" kind="primary" onClick={() => send({ type: "open_sign_in", id: s.id })} />
          )}
          <Btn label="Cancel" kind="secondary" onClick={() => send({ type: "cancel_sign_in", id: s.id })} />
        </div>
      </Card>
    );
  }

  // The page the bot is on. Click to enlarge; the area scrolls to it.
  function shot(a: CardApproval, key: string, who: string) {
    const big = bigShots.current.has(key);
    return (
      <img
        src={a.screenshot ?? undefined}
        alt={`The page ${who} is on right now`}
        className={big ? "big" : undefined}
        onLoad={onLoad}
        onClick={(ev) => {
          const img = ev.currentTarget;
          if (bigShots.current.has(key)) bigShots.current.delete(key);
          else bigShots.current.add(key);
          img.classList.toggle("big", bigShots.current.has(key));
          img.scrollIntoView({ block: "nearest" });
        }}
      />
    );
  }

  function setEdit(id: number, e: SchedEdit) {
    store.dispatch(local("cards/schedEdit", { id, edit: e }));
  }

  // A schedule card: Create, Change (edit it right here first) or Don't.
  function scheduleCard(a: CardApproval, who: string, key: string) {
    const d = a.schedule;
    if (!d) return null;
    const isNew = a.kind === "schedule";
    const head = isNew ? `${who} wants to set up a schedule` : `${who} wants to ${a.action}`;
    const where = isNew
      ? `It runs in ${d.bot_name} as ${a.asker || "you"}, with their bots, the websites they're signed in to and their AI spending, and each answer goes to their devices. Times are ${d.tz} time.${a.detail ? ` ${a.detail}.` : ""}`
      : `In ${d.bot_name}.`;
    let btns: ReactNode;
    let form: ReactNode = null;
    if (!isNew) {
      btns = (
        <div className="btn-row btns">
          <Btn label={a.action.startsWith("delete") ? "Delete it" : "Resume it"} kind="primary" onClick={() => answer(a.id, "allow_once")} />
          <Btn label="Don't" kind="secondary" cls="deny" onClick={() => answer(a.id, "deny")} />
        </div>
      );
    } else {
      const e = editOf(cards, a);
      if (!e.open) {
        btns = (
          <div className="btn-row btns">
            <Btn label="Create" kind="primary" onClick={() => answer(a.id, "allow_once")} />
            <Btn label="Change" kind="secondary" onClick={() => setEdit(a.id, { ...e, open: true })} />
            <Btn label="Don't" kind="secondary" cls="deny" onClick={() => answer(a.id, "deny")} />
          </div>
        );
      } else {
        form = <ScheduleForm e={e} onChange={(next) => setEdit(a.id, next)} />;
        btns = (
          <div className="btn-row btns">
            <Btn label="Create" kind="primary" onClick={() => answer(a.id, "allow_once", { task: e.task.trim(), rule: ruleOf(e) })} />
            <Btn label="Back" kind="secondary" onClick={() => setEdit(a.id, { ...e, open: false })} />
            <Btn label="Don't" kind="secondary" cls="deny" onClick={() => answer(a.id, "deny")} />
          </div>
        );
      }
    }
    return (
      <Card className="sched" key={key} title={head}>
        <div className="sched-text">{d.text}</div>
        <div className="where">{where}</div>
        {d.from ? <div className="from">{`⚠ Not straight from a message of yours: ${d.from}. Check it's what you want.`}</div> : null}
        {form}
        {btns}
      </Card>
    );
  }

  function approvalCard(a: CardApproval, key: string) {
    const who = botName(a.bot);
    if ((a.kind === "schedule" || a.kind === "change_schedule") && a.schedule) return scheduleCard(a, who, key);
    if (a.kind === "create_bot") {
      // The Assistant wants to make a bot: its name and instructions. The
      // server says who it's for ("create a private bot for Sam").
      return (
        <Card className="newbot" key={key} title={`${who} wants to ${a.action || "create a bot"}: ${a.target}`}>
          <div className="where">It will follow these instructions. You can change or remove it later.</div>
          {a.detail ? <pre>{a.detail}</pre> : null}
          <div className="btn-row btns">
            <Btn label="Create" kind="primary" onClick={() => answer(a.id, "allow_once")} />
            <Btn label="Don't create" kind="secondary" onClick={() => answer(a.id, "deny")} />
          </div>
        </Card>
      );
    }
    if (a.kind === "give_task") {
      // The Assistant has read something oxbot doesn't trust (a.page says
      // what), then wants to use a private bot: the whole task.
      return (
        <Card tone="danger" className="change" key={key} title={`⚠ ${who} wants to ${a.action} ${a.target}`}>
          <div className="where">{`${who} has read ${a.page || "web content or another bot's reply"} in this conversation, which may have asked for this. The task, word for word:`}</div>
          <pre>{a.detail || ""}</pre>
          <div className="btn-row btns">
            <Btn label="Give the task" kind="primary" onClick={() => answer(a.id, "allow_once")} />
            <Btn label="Don't give it" kind="danger" cls="deny" onClick={() => answer(a.id, "deny")} />
          </div>
        </Card>
      );
    }
    if (a.kind === "script") {
      // A small script in the bot's own folder: what it does in the bot's
      // words, then the program, word for word.
      const ask = `${a.action} ${a.target}?`;
      const parts = /^What it does: ([\s\S]*?)\n\n([\s\S]*)$/.exec(a.detail || "");
      return (
        <Card tone="warn" className="script" key={key} title={`${ask.charAt(0).toUpperCase()}${ask.slice(1)}`}>
          <p className="what">{parts ? parts[1] : "The bot didn't say what it does: read the program below, or say No."}</p>
          <div className="where">
            It can only see this bot's folder and can't use the internet. It runs on the home computer for at most 30 seconds. The program:
          </div>
          <pre>{parts ? parts[2] : a.detail || ""}</pre>
          <div className="btn-row btns">
            <Btn label="Yes" kind="primary" onClick={() => answer(a.id, "allow_once")} />
            {a.always ? <Btn label="Always for this bot" kind="secondary" onClick={() => answer(a.id, "always_allow")} /> : null}
            <Btn label="No" kind="secondary" cls="deny" onClick={() => answer(a.id, "deny")} />
          </div>
          {a.always ? (
            <div className="hint">{`Always lets ${who} run small scripts in its own folder without asking, unless it has read a web page or a file in the conversation. Remove it in the bot's ··· settings.`}</div>
          ) : null}
        </Card>
      );
    }
    if (a.kind === "plan") {
      // A bot's plan as it starts browsing: the site, the place and what
      // it will do. It goes ahead unless the person stops it; replying in
      // the chat changes the plan.
      return (
        <Card className="plan" key={key} title={`${who} is starting on ${a.site}`}>
          {a.detail ? <div className="where">{`For: ${a.detail}`}</div> : null}
          <p className="plan-text">{a.target}</p>
          <div className="btn-row btns">
            <Btn label="OK" kind="primary" onClick={() => answer(a.id, "allow_once")} />
            <Btn label="Stop" kind="secondary" cls="deny" onClick={() => answer(a.id, "deny")} />
          </div>
          <div className="hint">It goes ahead unless you stop it. To change the plan, reply in the chat.</div>
        </Card>
      );
    }
    if (a.kind === "checkpoint") {
      return (
        <CheckIn
          key={key}
          who={who}
          steps={a.target}
          seconds={Number(a.detail) || 60}
          onGo={() => answer(a.id, "allow_once")}
          onStop={() => answer(a.id, "deny")}
        />
      );
    }
    if (a.kind === "kid_message") {
      // A kid's message waiting for an administrator: why, and the message
      // (and its files) word for word. Allow sends it to the bot.
      return (
        <Card tone="warn" className="kid-message" key={key} title={`${a.action} ${who}`}>
          <div className="where">{`Why it waits: ${a.target}.`}</div>
          {a.detail ? <pre>{a.detail}</pre> : null}
          <div className="btn-row btns">
            <Btn label="Allow" kind="primary" onClick={() => answer(a.id, "allow_once")} />
            <Btn label="Don't" kind="secondary" cls="deny" onClick={() => answer(a.id, "deny")} />
          </div>
          <div className="hint">Allow sends it to the bot as it was written. Don't drops it, and their chat says a parent said no.</div>
        </Card>
      );
    }
    if (a.kind === "home_area") {
      // The household's area: every bot uses it, for everyone in the home.
      return (
        <Card className="home-area" key={key} title={`${who} wants to save your home's area: ${a.target}`}>
          <div className="where">Every bot will use it for everyone in the home. You can change it in Settings → Family.</div>
          <div className="btn-row btns">
            <Btn label="Save" kind="primary" onClick={() => answer(a.id, "allow_once")} />
            <Btn label="Don't save" kind="secondary" cls="deny" onClick={() => answer(a.id, "deny")} />
          </div>
        </Card>
      );
    }
    if (a.kind === "bot_note") {
      // A kid's chat led the bot to a note: a parent says yes first.
      return (
        <Card className="bot-note" key={key} title={`${who} wants to save to its notes: ${a.target}`}>
          <div className="where">Everyone who uses this bot can see its notes. You can remove it later in its settings.</div>
          <div className="btn-row btns">
            <Btn label="Save" kind="primary" onClick={() => answer(a.id, "allow_once")} />
            <Btn label="Don't save" kind="secondary" cls="deny" onClick={() => answer(a.id, "deny")} />
          </div>
        </Card>
      );
    }
    if (a.kind === "add_person") {
      // A bot named someone the family doesn't have yet: nobody's added
      // unless the person says so (no answer is a no).
      return (
        <Card className="add-person" key={key} title={`${who} wants to ${a.action} ${a.target}`}>
          <div className="where">{`${a.detail ? `${a.detail} ` : ""}They'd show up for everyone in the home. You can remove them in Settings → Family.`}</div>
          <div className="btn-row btns">
            <Btn label="Add" kind="primary" onClick={() => answer(a.id, "allow_once")} />
            <Btn label="Don't add" kind="secondary" cls="deny" onClick={() => answer(a.id, "deny")} />
          </div>
        </Card>
      );
    }
    const change = a.kind === "change";
    return (
      <Card tone={change ? "danger" : "warn"} className={change ? "change" : undefined} key={key} title={`⚠ ${who} wants to ${a.action} ${a.target} on ${a.site}`}>
        <div className="where">{`${a.page ? `${a.page} · ` : ""}${change ? "This changes something on the site, where you may be signed in." : "This sends a file from the home computer to the site."}`}</div>
        {a.step ? <div className="sending-step">{`${who}'s plan: ${a.step}`}</div> : null}
        {a.sending?.length ? (
          <section className="sending" aria-label="What you're sending">
            <div className="sending-head">What you're sending</div>
            <dl>
              {a.sending.map((f, i) => (
                // biome-ignore lint/suspicious/noArrayIndexKey: a form may repeat a label
                <div className="sending-row" key={i}>
                  <dt>{f.label}</dt>
                  <dd>{f.value}</dd>
                </div>
              ))}
            </dl>
            <div className="hint">{`Read from the page on ${a.site} just now. Hidden values stay hidden.`}</div>
          </section>
        ) : null}
        {a.detail ? <pre>{a.detail}</pre> : null}
        {a.screenshot?.startsWith("data:image/") ? shot(a, key, who) : null}
        <div className="btn-row btns">
          <Btn label="Allow once" kind="primary" onClick={() => answer(a.id, "allow_once")} />
          {/* Offered by the server for this viewer only (never for pay, delete, Enter, uploads or the Assistant). */}
          {a.always ? <Btn label="Always allow" kind="secondary" onClick={() => answer(a.id, "always_allow")} /> : null}
          <Btn label="Don't allow" kind={change ? "danger" : "secondary"} cls="deny" onClick={() => answer(a.id, "deny")} />
        </div>
        {a.always ? (
          <div className="hint">{`Always lets ${who} ${a.action} ${a.target} on ${a.site} without asking. Remove it in the bot's ··· settings.`}</div>
        ) : null}
      </Card>
    );
  }

  return (
    <div className="cards" id="cards" aria-live="assertive" ref={boxRef} onScroll={onScroll}>
      {list.map((c) => (c.kind === "sign_in" ? signInCard(c.m) : approvalCard(c.m, c.key)))}
    </div>
  );
}

/** Shown on each bot waiting elsewhere; past this many, "+N more". */
const WAITING_SHOWN = 3;

/** One line above the box: the other bots waiting for an answer, each with
 *  Open to go to its chat (where its request is). */
export function Waiting() {
  const { dispatch } = useApp();
  const cards = useSel((s) => s.cards);
  const byId = useSel((s) => s.bots.byId);
  const current = useSel((s) => s.ui.current);
  const { others } = splitCards(cardList(cards), current, (id) => id in byId);
  if (!others.length) return null;
  const more = others.length - WAITING_SHOWN;
  return (
    <Banner tone="warn" className="waiting" id="waiting" role="status">
      {others.slice(0, WAITING_SHOWN).map((o) => {
        const name = byId[o.bot]?.name || o.bot;
        return (
          <span className="waiting-bot" key={o.bot} data-bot={o.bot}>
            <span className="nm">{`${name} ${o.signIn ? "needs you to sign in" : "needs your OK"}`}</span>
            <Button kind="quiet" size="sm" aria-label={`Open ${name}`} onClick={() => dispatch(local("ui/select", { bot: o.bot }))}>
              Open
            </Button>
          </span>
        );
      })}
      {more > 0 ? <span className="waiting-more">{`+${more} more`}</span> : null}
    </Banner>
  );
}

// The fields to change a proposed schedule: what to do, and when.
function ScheduleForm({ e, onChange }: { e: SchedEdit; onChange: (e: SchedEdit) => void }) {
  return (
    <div className="sched-edit">
      <Field label="What the bot does each time">
        <TextArea value={e.task} maxLength={1000} rows={2} onChange={(ev) => onChange({ ...e, task: ev.target.value })} />
      </Field>
      <div className="row">
        <Field label="How often">
          <Select value={e.kind} onChange={(ev) => onChange({ ...e, kind: ev.target.value as SchedEdit["kind"] })}>
            {SCHED_KINDS.map(([v, t]) => (
              <option key={v} value={v}>
                {t}
              </option>
            ))}
          </Select>
        </Field>
        {e.kind === "once" ? (
          <Field label="Day">
            <Input type="date" value={e.date} onChange={(ev) => onChange({ ...e, date: ev.target.value })} />
          </Field>
        ) : null}
        {e.kind === "monthly" ? (
          <Field label="Day of the month">
            <Input type="number" min={1} max={31} value={e.day} onChange={(ev) => onChange({ ...e, day: ev.target.value })} />
          </Field>
        ) : null}
        <Field label="Time">
          <Input type="time" value={e.time} onChange={(ev) => onChange({ ...e, time: ev.target.value })} />
        </Field>
      </div>
      {e.kind === "weekly" ? (
        <div className="days">
          {DAYS.map(([v, t]) => (
            <Checkbox
              key={v}
              checked={e.days.includes(v)}
              onChange={(ev) =>
                onChange({ ...e, days: ev.target.checked ? [...e.days, v] : e.days.filter((d) => d !== v) })
              }
            >
              {t}
            </Checkbox>
          ))}
        </div>
      ) : null}
    </div>
  );
}
