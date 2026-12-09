// The message box: file chips, attach, the box itself, the microphone, Stop
// and Send. Enter sends; the box grows with its text. It stays usable while
// the bot works: a message then goes into its task.
import { useEffect, useLayoutEffect, useRef } from "react";
import { useApp, useSel } from "../../app/context";
import { Chip as ChipPiece, IconButton } from "../../components/ui";
import type { BotInfo } from "../../net/protocol";
import type { Chip } from "../../state/chat";
import { local } from "../../state/store";
import { PHONE, pageOf } from "../Calendar/HomeMode";
import { Attach } from "./Attach";
import { CancelIcon, MicIcon, StopIcon, usePhoneMic } from "./mic";
import { NOTES_BOT, PHONE_FILES, PREMIUM_CHAT, premiumNote, addFiles, canAttach, isLocked, removeChip, sendMessage, sizeText, startDictation, stopDictation } from "./actions";

const MIC_TITLE = "Dictate with the home computer's microphone (the audio stays on the home computer)";
const NO_CHIPS: Chip[] = [];

function ChipView({ c }: { c: Chip }) {
  const app = useApp();
  // The server's message names the file itself, mostly.
  const name = c.state !== "error" ? c.name : c.error.includes(c.name) ? c.error : `${c.name}: ${c.error}`;
  const small =
    c.state === "sending" ? "sending…" : c.state === "uploading" ? (c.progress >= 1 ? "checking…" : `${Math.round(c.progress * 100)}%`) : c.att?.note || sizeText(c.att?.size ?? c.size);
  return (
    <span className="file-pick">
    <ChipPiece
      data-state={c.state}
      {...(c.state === "error" ? { tone: "bad" as const } : { sub: small })}
      {...(c.state !== "sending" ? { onRemove: () => removeChip(app, c.bot, c.key) } : {})}
      title={c.name}
      lead={c.thumb ? <img className="chip-thumb" src={c.thumb} alt="" /> : c.state === "uploading" || c.state === "sending" ? <span className="spin" aria-hidden="true" /> : null}
      removeLabel={`Remove ${c.name}`}
    >
      {name}
    </ChipPiece>
    </span>
  );
}

export function Composer({ info, busy }: { info: BotInfo | undefined; busy: boolean }) {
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
  const form = useRef<HTMLFormElement>(null);
  const locked = isLocked(info);
  // The Family Planner (no AI): chats are shown but can't be used; Records
  // still takes files, filed privately (no message, so no AI).
  const aiOff = useSel((s) => !!s.home.profile?.ai_off);
  const records = current === NOTES_BOT;
  const premiumHint = () => premiumNote(app, PREMIUM_CHAT);
  // A phone's own microphone (talking instead of typing), where the home
  // computer's isn't offered.
  const phoneMic = usePhoneMic(app, input, (text) => app.dispatch(local("chat/input", { text })), () => box.current);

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

  // Always who you're writing to, so no one wonders which bot it goes to.
  const idle = info?.name ? `Message ${info.name}` : "Message";

  const known = !!info;
  // Send lights up once there's something to send: words, or a file (a
  // photo waits here for its caption; it goes once it's up).
  const hasSomething = !!input.trim() || chips.some((c) => c.state !== "error");
  return (
    <>
      <form
        className="composer"
        id="composer"
        ref={form}
        onSubmit={(ev) => {
          ev.preventDefault();
          if (aiOff && !(records && chips.length)) { premiumHint(); return; }
          phoneMic.stop();
          const had = !!app.store.getState().chat.input.trim() || chips.length > 0;
          sendMessage(app);
          // Sent from a Home view's page (Calendar, Meal Plan…) on a phone:
          // its chat shows, with the message and the bot at work, as a bot's
          // own page does. The Page/Chat switch goes back.
          const s = app.store.getState();
          const page = pageOf(s);
          if (had && page !== "chat" && page !== "view" && matchMedia(PHONE).matches) {
            app.dispatch(local("ui/homeMode", { page, mode: "chat" }));
          }
        }}
      >
        <div className="chips" id="chips" aria-live="polite">
          {current ? chips.map((c) => <ChipView key={c.key} c={c} />) : null}
        </div>
        <div className="composer-field">
          {phoneMic.listening ? (
            <IconButton className="icon-btn mic-cancel" id="micCancel" label="Cancel: drop what was said" onClick={phoneMic.cancel}>
              <CancelIcon />
            </IconButton>
          ) : null}
          <Attach
            hidden={phoneMic.listening}
            id="attach"
            disabled={known && locked}
            blocked={() => {
              if (aiOff && !records) { premiumHint(); return true; }
              if (!canAttach(app)) { app.toast(PHONE_FILES, true); return true; }
              return false;
            }}
            onFiles={(files) => addFiles(app, files)}
          />
          <textarea
            id="input"
            className="composer-input"
            rows={1}
            ref={box}
            placeholder={aiOff ? (records ? "Attach a file to keep it in Records" : "Chats need Premium") : known && locked ? "Private" : dictating || phoneMic.listening ? "Listening…" : idle}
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
            <MicIcon />
          </IconButton>
          <IconButton
            className={`icon-btn phone-mic${phoneMic.listening ? " on" : ""}`}
            id="phoneMic"
            label={phoneMic.listening ? "Stop listening" : "Talk instead of typing"}
            pressed={phoneMic.listening}
            hidden={!known || locked || micOk || aiOff || !phoneMic.usable}
            onClick={() => void phoneMic.toggle()}
          >
            {phoneMic.listening ? <StopIcon /> : <MicIcon />}
          </IconButton>
          {/* Round buttons at the end of the box, like most chat apps: a
              square stops the bot, an arrow sends. */}
          <IconButton className="round-btn stop-btn" id="stop" label="Stop" hidden={!known || !busy || locked} onClick={() => current && app.send({ type: "cancel", bot: current })}>
            <svg viewBox="0 0 24 24" aria-hidden="true"><rect x="7" y="7" width="10" height="10" rx="2" fill="currentColor" /></svg>
          </IconButton>
          <IconButton className="round-btn send-btn" id="send" label="Send" type="submit" hidden={!hasSomething} disabled={!hasSomething || (known && (locked || !connected))}>
            <svg viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" strokeWidth="2.6" strokeLinecap="round" strokeLinejoin="round"><path d="M12 18V6.5M6.5 12 12 6.5 17.5 12" /></svg>
          </IconButton>
        </div>
      </form>
    </>
  );
}
