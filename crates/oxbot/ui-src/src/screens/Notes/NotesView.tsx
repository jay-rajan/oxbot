// Records: every file the family kept, by year and topic, newest
// first, with a search box (title, topic, tags, people, summary, month).
// One short row each: what it is, its day and who it's about. Open shows
// it in the device's own app (a phone keeps copies of its records; the
// home computer opens its own file, or shows it in Finder); the arrow
// beside it downloads a copy (Downloads; Save to Files on an iPhone); tapping the
// row shows and changes what it's filed by. New files come in through the
// Records chat beside it.
import { type ChangeEvent, useEffect, useMemo, useRef, useState } from "react";
import { useApp, useSel } from "../../app/context";
import { SideButton } from "../Sidebar/SideButton";
import { Button, Dialog, DialogFrame, Input } from "../../components/ui";
import type { HomeNoteInfo } from "../../net/protocol";
import { byYearTopic, dayFrom, search, topics as topicsOf } from "../../state/notes";
import { local } from "../../state/store";
import { deviceBridge } from "../../web/address";
import { longDay } from "../Calendar/CalendarView";
import { HomeMode } from "../Calendar/HomeMode";
import { addFiles, canAttach, NOTES_BOT, PHONE_FILES } from "../Chat/actions";
import { DownloadButton, runDownload, useDownloads } from "../Chat/FileChip";
import { recordFileName } from "../../web/download";
import { HomeIcon } from "../Sidebar/HomeIcon";
import { NoteDialog } from "./NoteDialog";
import "../Calendar/calendar.css";
import "./notes.css";

const KIND_ICON: Record<string, string> = { pdf: "📄", image: "🖼️", text: "📝", document: "📃", sheet: "📊", slides: "📽️", video: "🎞️" };

/** How far copying Records to this phone is: `done` of `total`, until a
 *  moment after it finishes; null when nothing's being copied. */
function useRecordsSync(): { done: number; total: number } | null {
  const [at, setAt] = useState<{ done: number; total: number } | null>(null);
  useEffect(() => {
    let hide: ReturnType<typeof setTimeout> | undefined;
    const stop = deviceBridge(window)?.onRecordsSync?.((done, total) => {
      clearTimeout(hide);
      setAt({ done, total });
      if (done >= total) hide = setTimeout(() => setAt(null), 3000);
    });
    return () => {
      clearTimeout(hide);
      stop?.();
    };
  }, []);
  return at;
}

export function NotesView() {
  const app = useApp();
  const { send, dispatch, toast } = app;
  // Add a record by hand: pick a file here (the chat's box may be hidden,
  // as on the Family Planner), then the same form as attaching one (title,
  // date, who, topic). Records files it, private: no AI needed.
  const picker = useRef<HTMLInputElement>(null);
  const camera = useRef<HTMLInputElement>(null);
  const gallery = useRef<HTMLInputElement>(null);
  const [choosing, setChoosing] = useState(false);
  const addRecord = (from: HTMLInputElement | null) => {
    setChoosing(false);
    if (!canAttach(app)) {
      toast(PHONE_FILES, true);
      return;
    }
    if (app.store.getState().ui.current !== NOTES_BOT) dispatch(local("ui/select", { bot: NOTES_BOT, keepPage: true }));
    // A sleeping home wakes while the file is picked: it files it.
    app.wake();
    from?.click();
  };
  const picked = (ev: ChangeEvent<HTMLInputElement>) => {
    addFiles(app, ev.currentTarget.files);
    ev.currentTarget.value = "";
  };
  const copying = useRecordsSync();
  const notes = useSel((s) => s.notes.notes);
  const loaded = useSel((s) => s.notes.loaded);
  const changed = useSel((s) => s.notes.changed);
  const status = useSel((s) => s.connection.status);
  const homeComputer = useSel((s) => !!s.connection.settings?.home_computer);
  const [query, setQuery] = useState("");
  const [topic, setTopic] = useState("");
  const [editing, setEditing] = useState<HomeNoteInfo | null>(null);
  const [deleted, setDeleted] = useState<{ note: HomeNoteInfo; back: boolean } | null>(null);

  useEffect(() => {
    if (status === "open") send({ type: "home_notes" });
  }, [changed, status, send]);

  // A phone keeps copies of its records: a new list may mean new ones.
  const device = useMemo(() => deviceBridge(window), []);
  useEffect(() => {
    if (loaded) device?.syncRecords?.().catch(() => {});
  }, [notes, loaded, device]);
  const open = (n: HomeNoteInfo) => {
    if (device?.openRecord) device.openRecord(n.id).catch((e) => toast(String(e), true));
    else send({ type: "open_note", id: n.id, reveal: false });
  };
  const canOpen = homeComputer || !!device?.openRecord;
  // Download beside Open: a phone app made with it, or the home computer.
  const download = useDownloads().record;

  const topics = useMemo(() => topicsOf(notes), [notes]);
  const found = useMemo(() => search(notes, query, topic), [notes, query, topic]);
  const groups = useMemo(() => byYearTopic(found), [found]);

  return (
    <main className="cal notes" id="notes" aria-label="Records">
      <header className="cal-head">
        <SideButton className="menu cal-menu" />
        <div className="page-who">
          <HomeIcon id="home-notes" />
          <h1>Records</h1>
        </div>
        {/* Visually hidden, not `hidden`: iOS opens no picker for an input
            that isn't laid out (as the chat box's). */}
        <input type="file" id="recordFile" className="file-input" multiple tabIndex={-1} aria-hidden="true" ref={picker} onChange={picked} />
        <input type="file" id="recordPhoto" className="file-input" accept="image/*" capture="environment" tabIndex={-1} aria-hidden="true" ref={camera} onChange={picked} />
        <input type="file" id="recordGallery" className="file-input" accept="image/*,video/*" multiple tabIndex={-1} aria-hidden="true" ref={gallery} onChange={picked} />
        <HomeMode where="view" view="Records" />
      </header>
      {deleted ? (
        <div className="cal-saved" role="status">
          <span>{deleted.back ? `Brought back “${deleted.note.title}”.` : `Deleted “${deleted.note.title}”. It can be brought back for 30 days.`}</span>
          {deleted.back ? null : (
            <Button
              kind="quiet"
              size="sm"
              onClick={() => {
                send({ type: "restore_note", id: deleted.note.id });
                setDeleted({ ...deleted, back: true });
              }}
            >
              Undo
            </Button>
          )}
          <Button kind="quiet" size="sm" onClick={() => setDeleted(null)}>
            Dismiss
          </Button>
        </div>
      ) : null}
      {copying ? (
        <div className="cal-saved" role="status" id="recordsSync">
          <span>
            {copying.done < copying.total
              ? `Copying Records to this phone: ${copying.done} of ${copying.total}…`
              : "Records are up to date on this phone."}
          </span>
        </div>
      ) : null}
      <div className="notes-find">
        <Input
          id="notesSearch"
          type="search"
          value={query}
          placeholder="Find: blood test, insurance 2025, Akhila…"
          aria-label="Find a record"
          onChange={(x) => setQuery(x.target.value)}
        />
        {topics.length > 1 ? (
          <div className="notes-topics" role="group" aria-label="Topics">
            {["", ...topics].map((t) => (
              <button key={t || "all"} type="button" className="notes-topic" aria-pressed={topic === t ? "true" : "false"} onClick={() => setTopic(t)}>
                {t || "All"}
              </button>
            ))}
          </div>
        ) : null}
      </div>
      <div className="cal-body notes-body">
        {/* Adding by hand, inside the page (the message box is for asking). */}
        <button type="button" className="page-add" id="addRecord" aria-label="Add a record" title="Add a record" onClick={() => setChoosing(true)}>
          +
        </button>
        {!loaded ? null : !notes.length ? (
          <p className="cal-empty">
            Nothing kept yet. Tap + to add a bill, a report or a school form, or attach one in the Records chat. You choose whether the AI may read it.
          </p>
        ) : !found.length ? (
          <p className="cal-empty">Nothing matches. Try fewer words, or ask the Records bot.</p>
        ) : (
          groups.map(([year, byTopic]) => (
            <section key={year} className="notes-year" aria-label={year}>
              <h2>{year}</h2>
              {byTopic.map(([t, list]) => (
                <div key={t} className="notes-group">
                  <h3>
                    📁 {t} <span>{list.length}</span>
                  </h3>
                  <ul className="notes-list">
                    {list.map((n) => (
                      <li key={n.id} className="note-row-item">
                        <button type="button" className="note-main" onClick={() => setEditing(n)} title="See and change how it's filed">
                          <span className="note-icon" aria-hidden="true">
                            {KIND_ICON[n.kind] ?? "📄"}
                          </span>
                          <span className="note-text">
                            <span className="note-title">
                              {n.title}
                              {n.private ? <span className="note-lock" title="Private: the AI never read it"> 🔒</span> : null}
                            </span>
                            <span className="note-meta" title={dayFrom(n)}>
                              {longDay(n.day, { month: "short", day: "numeric", year: "numeric" })}
                              {n.people.length ? ` · ${n.people.join(", ")}` : ""}
                            </span>
                          </span>
                        </button>
                        {canOpen || download ? (
                          <span className="note-actions">
                            {canOpen ? (
                              <Button kind="quiet" size="sm" onClick={() => open(n)}>
                                Open
                              </Button>
                            ) : null}
                            {download ? <DownloadButton name={n.name} onClick={() => runDownload(download(n.id, recordFileName(n.title, n.name)), toast)} /> : null}
                            {homeComputer ? (
                              <Button kind="quiet" size="sm" onClick={() => send({ type: "open_note", id: n.id, reveal: true })}>
                                Finder
                              </Button>
                            ) : null}
                          </span>
                        ) : null}
                      </li>
                    ))}
                  </ul>
                </div>
              ))}
            </section>
          ))
        )}
      </div>
      <Dialog id="recordAdd" open={choosing} onClose={() => setChoosing(false)} size="lg" className="dlg-page" labelledBy="recordAddTitle">
        <DialogFrame titleId="recordAddTitle" title="Add a record" onClose={() => setChoosing(false)}>
          <p className="add-lead">A bill, a report, a school form, an ID. Records files it by what it is, when and who it's about.</p>
          <div className="add-choices">
            <button type="button" className="add-choice" id="recordCamera" onClick={() => addRecord(camera.current)}>
              <span className="add-choice-icon" aria-hidden="true">📷</span>
              <span><b>Take a photo</b><small>Snap a paper document</small></span>
            </button>
            <button type="button" className="add-choice" id="recordPhotos" onClick={() => addRecord(gallery.current)}>
              <span className="add-choice-icon" aria-hidden="true">🖼️</span>
              <span><b>Choose photos</b><small>From this phone's pictures</small></span>
            </button>
            <button type="button" className="add-choice" id="recordFiles" onClick={() => addRecord(picker.current)}>
              <span className="add-choice-icon" aria-hidden="true">📄</span>
              <span><b>Choose files</b><small>PDFs, documents, spreadsheets</small></span>
            </button>
          </div>
        </DialogFrame>
      </Dialog>
      <NoteDialog note={editing} onClose={() => setEditing(null)} onDeleted={(n) => setDeleted({ note: n, back: false })} />
    </main>
  );
}
