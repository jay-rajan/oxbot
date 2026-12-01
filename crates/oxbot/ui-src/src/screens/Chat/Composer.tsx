// The message box: file chips, attach, the box itself, the microphone, Stop
// and Send. Enter sends; the box grows with its text. It stays usable while
// the bot works: a message then goes into its task.
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { useApp, useSel } from "../../app/context";
import { Chip as ChipPiece, IconButton } from "../../components/ui";
import type { BotInfo } from "../../net/protocol";
import type { Chip } from "../../state/chat";
import { HOME_LEADS } from "../../state/sidebar";
import { local } from "../../state/store";
import { FileDialog } from "../Notes/FileDialog";
import { NOTES_BOT, PHONE_FILES, PREMIUM_CHAT, premiumNote, addFiles, canAttach, isLocked, onAttachMenu, removeChip, sendMessage, sizeText, startDictation, stopDictation } from "./actions";

const MIC_TITLE = "Dictate with the home computer's microphone (the audio stays on the home computer)";
const NO_CHIPS: Chip[] = [];

function ChipView({ c }: { c: Chip }) {
  const app = useApp();
  // The server's message names the file itself, mostly.
  const name = c.state !== "error" ? c.name : c.error.includes(c.name) ? c.error : `${c.name}: ${c.error}`;
  const small =
    c.state === "sending" ? "sending…" : c.state === "uploading" ? (c.progress >= 1 ? "checking…" : `${Math.round(c.progress * 100)}%`) : c.att?.note || sizeText(c.att?.size ?? c.size);
  // Private unless the person lets the AI read it: the whole file then goes
  // to the AI provider.
  const pick = c.state === "error" ? null : (
    <button
      type="button"
      className={`ai-pick${c.ai ? " on" : ""}`}
      aria-pressed={c.ai ? "true" : "false"}
      disabled={c.state === "sending"}
      title={
        c.ai
          ? "The AI reads this file: the whole file is sent to the AI provider. Tap to keep it private."
          : "Private: kept on the home computer; the AI never sees it. Tap to let the AI read it."
      }
      onClick={() => app.dispatch(local("chat/chip", { bot: c.bot, key: c.key, patch: { ai: !c.ai } }))}
    >
      {c.ai ? "AI may read" : "Private"}
    </button>
  );
  return (
    <span className="file-pick">
    <ChipPiece
      data-state={c.state}
      {...(c.state === "error" ? { tone: "bad" as const } : { sub: small })}
      {...(c.state !== "sending" ? { onRemove: () => removeChip(app, c.bot, c.key) } : {})}
      title={c.name}
      lead={c.state === "uploading" || c.state === "sending" ? <span className="spin" aria-hidden="true" /> : null}
      removeLabel={`Remove ${c.name}`}
    >
      {name}
    </ChipPiece>
    {pick}
    </span>
  );
}

export function Composer({ info, busy, uploadingNow }: { info: BotInfo | undefined; busy: boolean; uploadingNow: boolean }) {
  const app = useApp();
  const current = useSel((s) => s.ui.current);
  const input = useSel((s) => s.chat.input);
  const dictating = useSel((s) => !!s.chat.dictating);
  const caret = useSel((s) => s.chat.caret);
  const chips = useSel((s) => (s.ui.current ? s.chat.drafts[s.ui.current] : undefined)) ?? NO_CHIPS;
  const micOk = useSel((s) => !!s.connection.settings?.dictation);
  // A phone can send while its home computer sleeps (sending wakes it);
  // not twice while it's waking.
  const connected = useSel((s) => s.connection.status === "open" || (!!app.phone && !s.connection.sendWhenOpen));
  const box = useRef<HTMLTextAreaElement>(null);
  const fileInput = useRef<HTMLInputElement>(null);
  const form = useRef<HTMLFormElement>(null);
  const locked = isLocked(info);
  // The Family Planner (no AI): chats are shown but can't be used; Records
  // still takes files, filed privately (no message, so no AI).
  const aiOff = useSel((s) => !!s.home.profile?.ai_off);
  const records = current === NOTES_BOT;
  const premiumHint = () => premiumNote(app, PREMIUM_CHAT);

  // The box grows with its text, up to 40% of the window.
  useLayoutEffect(() => {
    const t = box.current;
    if (!t) return;
    t.style.height = "auto";
    t.style.height = `${Math.min(t.scrollHeight, window.innerHeight * 0.4)}px`;
  }, [input]);

  // Dictation put text in: the cursor goes after it.
  useEffect(() => {
    const t = box.current;
    if (!t || !caret) return;
    t.setSelectionRange(caret.at, caret.at);
    if (caret.focus) t.focus();
  }, [caret]);

  // A bot opened: the cursor goes in the box, except on a touch screen, where focus
  // brings up the keyboard over the chat before anyone asked for it.
  useEffect(() => { if (current && !matchMedia("(hover: none)").matches) box.current?.focus(); }, [current]);

  // A Home bot's examples, rolling in the empty box (every 4 s).
  const hints = HOME_LEADS.find((h) => h.id === current)?.hints;
  const [roll, setRoll] = useState(0);
  useEffect(() => {
    if (!hints || input) return;
    const t = setInterval(() => setRoll((n) => n + 1), 4000);
    return () => clearInterval(t);
  }, [hints, input]);
  const idle = hints ? hints[roll % hints.length] : current === NOTES_BOT ? "Ask, or attach a file" : "Message";

  // On a phone, + opens a small menu: Camera, Photos or Files.
  const touch = typeof matchMedia === "function" && matchMedia("(hover: none)").matches;
  const [attachMenu, setAttachMenu] = useState(false);
  const photoInput = useRef<HTMLInputElement>(null);
  const galleryInput = useRef<HTMLInputElement>(null);
  const attachPop = useRef<HTMLDivElement>(null);
  // A bot page's photo button lands here with the menu open.
  useEffect(() => onAttachMenu(() => setAttachMenu(true)), []);
  useEffect(() => {
    if (!attachMenu) return;
    const away = (ev: PointerEvent) => {
      const t = ev.target as Node;
      if (!attachPop.current?.contains(t) && !document.getElementById("attach")?.contains(t)) setAttachMenu(false);
    };
    document.addEventListener("pointerdown", away);
    return () => document.removeEventListener("pointerdown", away);
  }, [attachMenu]);

  const known = !!info;
  return (
    <>
      <form
        className="composer"
        id="composer"
        ref={form}
        onSubmit={(ev) => {
          ev.preventDefault();
          if (aiOff && !(records && chips.length)) { premiumHint(); return; }
          sendMessage(app);
        }}
      >
        <div className="chips" id="chips" aria-live="polite">
          {current ? chips.map((c) => <ChipView key={c.key} c={c} />) : null}
        </div>
        <div className="composer-field">
          <IconButton
            className="icon-btn"
            id="attach"
            label="Attach files"
            title="Attach files (you can also drop or paste them)"
            disabled={known && locked}
            aria-haspopup={touch ? "menu" : undefined}
            aria-expanded={touch ? attachMenu : undefined}
            onClick={() => {
              if (aiOff && !records) { premiumHint(); return; }
              if (!canAttach(app)) { app.toast(PHONE_FILES, true); return; }
              // A phone offers a file or a new photo; a computer picks files.
              if (touch) setAttachMenu((o) => !o);
              else fileInput.current?.click();
            }}
          >
            <svg viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round"><path d="M12 5v14M5 12h14" /></svg>
          </IconButton>
          <input
            type="file"
            id="fileInput"
            className="file-input"
            multiple
            tabIndex={-1}
            aria-hidden="true"
            ref={fileInput}
            onChange={(ev) => { addFiles(app, ev.currentTarget.files); ev.currentTarget.value = ""; }}
          />
          <input
            type="file"
            id="galleryInput"
            className="file-input"
            accept="image/*,video/*"
            multiple
            tabIndex={-1}
            aria-hidden="true"
            ref={galleryInput}
            onChange={(ev) => { addFiles(app, ev.currentTarget.files); ev.currentTarget.value = ""; }}
          />
          <input
            type="file"
            id="photoInput"
            className="file-input"
            accept="image/*"
            capture="environment"
            tabIndex={-1}
            aria-hidden="true"
            ref={photoInput}
            onChange={(ev) => { addFiles(app, ev.currentTarget.files); ev.currentTarget.value = ""; }}
          />
          {attachMenu ? (
            <div className="menu-pop attach-menu" role="menu" ref={attachPop}>
              <button type="button" className="menu-item" role="menuitem" onClick={() => { setAttachMenu(false); photoInput.current?.click(); }}>
                Camera
              </button>
              <button type="button" className="menu-item" role="menuitem" onClick={() => { setAttachMenu(false); galleryInput.current?.click(); }}>
                Photos
              </button>
              <button type="button" className="menu-item" role="menuitem" onClick={() => { setAttachMenu(false); fileInput.current?.click(); }}>
                Files
              </button>
            </div>
          ) : null}
          <textarea
            id="input"
            className="composer-input"
            rows={1}
            ref={box}
            placeholder={aiOff ? (records ? "Attach a file to keep it in Records" : "Chats need Premium") : known && locked ? "Private" : dictating ? "Listening…" : idle}
            aria-label="Message"
            disabled={known && locked}
            readOnly={aiOff}
            onClick={aiOff ? premiumHint : undefined}
            value={input}
            onChange={(ev) => {
              // Typing takes over from dictation.
              stopDictation(app);
              app.dispatch(local("chat/input", { text: ev.currentTarget.value }));
            }}
            onPaste={(ev) => {
              const files = ev.clipboardData?.files;
              if (files?.length) { ev.preventDefault(); addFiles(app, files); }
            }}
            onKeyDown={(ev) => {
              if (ev.key === "Escape" && dictating) { ev.preventDefault(); stopDictation(app); return; }
              if (ev.key === "Enter" && !ev.shiftKey && !ev.nativeEvent.isComposing) { ev.preventDefault(); form.current?.requestSubmit(); }
            }}
          />
          <IconButton
            className={`icon-btn${dictating ? " on" : ""}`}
            id="mic"
            label="Dictate"
            pressed={dictating}
            title={dictating ? "Stop dictating" : MIC_TITLE}
            hidden={!known || locked || !micOk || aiOff}
            onClick={() => (dictating ? stopDictation(app) : startDictation(app, box.current))}
          >
            <svg viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round"><rect x="9" y="3" width="6" height="11" rx="3" /><path d="M5.5 11a6.5 6.5 0 0 0 13 0M12 17.5V21" /></svg>
          </IconButton>
          {/* Round buttons at the end of the box, like most chat apps: a
              square stops the bot, an arrow sends. */}
          <IconButton className="round-btn stop-btn" id="stop" label="Stop" hidden={!known || !busy || locked} onClick={() => current && app.send({ type: "cancel", bot: current })}>
            <svg viewBox="0 0 24 24" aria-hidden="true"><rect x="7" y="7" width="10" height="10" rx="2" fill="currentColor" /></svg>
          </IconButton>
          <IconButton className="round-btn send-btn" id="send" label="Send" type="submit" disabled={known && (locked || !connected || uploadingNow)}>
            <svg viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" strokeWidth="2.6" strokeLinecap="round" strokeLinejoin="round"><path d="M10 6.5 15.5 12 10 17.5" /></svg>
          </IconButton>
        </div>
      </form>
      {current === NOTES_BOT ? <FileDialog bot={current} /> : null}
    </>
  );
}
