// Bot settings (its maker, or the home computer): name, what it's for, who
// it's shared with, the kind of job, its reports and schedules, delete.
// Anyone who may open the bot sees its reports and schedules here; only
// those who manage it change it.
import { type FormEvent, useCallback, useEffect, useRef, useState } from "react";
import { useApp, useSel } from "../../app/context";
import {
  Button,
  Checkbox,
  Dialog,
  DialogForm,
  Field,
  Hint,
  Input,
  List,
  ListRow,
  Note,
  Section,
  Segmented,
  Select,
  Switch,
  TextArea,
  vars,
} from "../../components/ui";
import type { BotInfo, ModelList, Person, Sharing } from "../../net/protocol";
import { local } from "../../state/store";
import { BotNotes } from "./BotNotes";
import { ScheduleList } from "./ScheduleList";
import { mayKeepPrivate, ownsHome, sharingOf } from "./sharing";
import "./botSettings.css";

export function BotSettingsDialog() {
  const { dispatch } = useApp();
  const open = useSel((s) => s.ui.dialog === "botSettings");
  const current = useSel((s) => s.ui.current);
  const info = useSel((s) => (s.ui.current ? s.bots.byId[s.ui.current] : undefined));
  const onClose = useCallback(() => dispatch(local("ui/close", { dialog: "botSettings" })), [dispatch]);
  const show = open && !!info && !info.locked;
  return (
    <Dialog id="botDlg" open={show} onClose={onClose} labelledBy="bdTitle">
      {show && info && current ? <BotForm key={current} info={info} onClose={onClose} /> : null}
    </Dialog>
  );
}

const NO_LISTS: ModelList[] = [];
const sameList = (a: string[], b: string[]) => a.length === b.length && a.every((x, i) => x === b[i]);

function BotForm({ info: live, onClose }: { info: BotInfo; onClose: () => void }) {
  const { send, dispatch } = useApp();
  const people = useSel((s) => s.home.people);
  const settings = useSel((s) => s.connection.settings);
  const lists = useSel((s) => s.home.engines?.model_lists ?? NO_LISTS);
  const reports = useSel((s) => s.cards.reports);
  const notes = useSel((s) => s.cards.notes);
  const schedules = useSel((s) => s.cards.schedules);
  const schedulesChanged = useSel((s) => s.cards.schedulesChanged);
  // What the bot was when the dialog opened: the form starts from it.
  const [b] = useState(live);
  const id = b.id;
  const manage = b.can_manage;
  const busy = b.busy;
  const central = b.central;
  const bdList = modelsOf(b);
  // Only administrators pick who sees a bot: their own, or one already
  // kept from everyone. Everyone else's are shared with the whole home.
  const picks = mayKeepPrivate(b, settings) || (ownsHome(settings) && sharingOf(b) !== "everyone");

  const [name, setName] = useState(b.name || b.id);
  const [purpose, setPurpose] = useState((b.instructions || "").trim());
  const [sharing, setSharing] = useState<Sharing>(sharingOf(b));
  const [picked, setPicked] = useState<string[]>(b.members ?? []);
  const [kind, setKind] = useState<string>(() => kindOf(lists, bdList));
  const [hidden, setHidden] = useState(!!b.browser_hidden);
  const [lead, setLead] = useState(!!b.lead);
  const [longMemory, setLongMemory] = useState(!!b.long_context);
  // How its page shows: only for a page kept as rows, on a home that
  // changes it (an older one doesn't know the message).
  const styles = useSel((s) => s.connection.features.includes("page_style"));
  const shownAs = layoutOf(b.page_kind);
  const [style, setStyle] = useState(shownAs);
  // The kinds of job came (or changed): pick the bot's again.
  const firstLists = useRef(lists);
  useEffect(() => {
    if (lists !== firstLists.current) setKind(kindOf(lists, modelsOf(b)));
  }, [lists, b]);
  const [deleteArmed, setDeleteArmed] = useState(false);
  const [reportArmed, setReportArmed] = useState<string | null>(null);
  const timers = useRef<{ del?: ReturnType<typeof setTimeout>; rep?: ReturnType<typeof setTimeout> }>({});

  // Its reports and schedules: asked for when it opens, again when schedules change.
  useEffect(() => {
    dispatch(local("cards/settingsFor", { bot: id }));
    send({ type: "list_reports", bot: id });
    send({ type: "list_bot_notes", bot: id });
    send({ type: "list_schedules", bot: id });
    const t = timers.current;
    return () => {
      clearTimeout(t.del);
      clearTimeout(t.rep);
      dispatch(local("cards/settingsFor", { bot: null }));
    };
  }, [id, send, dispatch]);
  const firstChange = useRef(schedulesChanged);
  useEffect(() => {
    if (schedulesChanged !== firstChange.current) send({ type: "list_schedules", bot: id });
  }, [schedulesChanged, id, send]);

  // Read from the select itself at Save, as the old page did, so a change
  // made to the element directly (assistive tools, tests) still counts.
  const kindRef = useRef<HTMLSelectElement>(null);
  const pickedKindList = (): string[] => {
    const v = kindRef.current?.value ?? kind;
    if (v === "own") return bdList;
    const k = lists.find((l) => l.kind === v);
    return k ? [...(k.models ?? [])] : [];
  };

  const submit = (ev: FormEvent) => {
    ev.preventDefault();
    if (!manage) {
      onClose();
      return;
    }
    const n = name.trim();
    if (n && n !== live.name) send({ type: "rename_bot", bot: id, name: n });
    if (hidden !== !!b.browser_hidden) send({ type: "set_browser_hidden", bot: id, hidden });
    if (!central && lead !== !!b.lead) send({ type: "set_lead", bot: id, lead });
    if (!central && longMemory !== !!b.long_context) send({ type: "set_long_context", bot: id, on: longMemory });
    // The home moves the page's things, or says why it can't (a toast).
    if (!central && styles && style && style !== shownAs) send({ type: "set_page_style", bot: id, layout: style });
    if (!central && !busy) {
      const p = purpose.trim();
      if (p !== (b.instructions || "").trim()) send({ type: "set_bot_instructions", bot: id, instructions: p });
    }
    if (!central) {
      if (picks) {
        const people = sharing === "people" ? picked : [];
        const was = b.members || [];
        const same =
          sharing === sharingOf(b) &&
          (sharing !== "people" || (people.length === was.length && people.every((x) => was.includes(x))));
        if (!same) send({ type: "set_sharing", bot: id, sharing, people });
      }
      // The bot keeps its engine; only its models change here.
      const list = pickedKindList();
      if (!sameList(list, bdList)) send({ type: "set_engine", bot: id, engine: b.engine, model: null, models: list });
    }
    onClose();
  };

  const onDelete = () => {
    clearTimeout(timers.current.del);
    if (!deleteArmed) {
      setDeleteArmed(true);
      timers.current.del = setTimeout(() => setDeleteArmed(false), 5000);
      return;
    }
    setDeleteArmed(false);
    send({ type: "delete_bot", bot: id });
    onClose();
  };

  // A bot from Explore knows its job already: these are only the family's own.
  const ready = !!b.ready_made;
  const purposeHint = busy
    ? "Wait until it's done working to change this."
    : ready
      ? `Added to what ${b.name} already knows. It also keeps notes as you chat; tell it to change one any time.`
      : "Changing it starts a fresh conversation; the chat stays.";

  return (
    <DialogForm
      id="botForm"
      title={manage ? "Bot settings" : b.name || b.id}
      titleId="bdTitle"
      onClose={onClose}
      onSubmit={submit}
      footer={
        <>
          <Button kind="danger" className="start" id="bdDelete" hidden={!manage} onClick={onDelete}>
            {deleteArmed ? `Yes, delete ${b.name}` : "Delete bot"}
          </Button>
          <Button id="bdCancel" onClick={onClose}>
            {manage ? "Cancel" : "Close"}
          </Button>
          <Button kind="primary" type="submit" id="bdSave" hidden={!manage}>
            Save
          </Button>
        </>
      }
    >
      <Field label="Name" id="bdManage" hidden={!manage}>
        <Input id="bdName" required autoComplete="off" disabled={!manage} value={name} onChange={(e) => setName(e.target.value)} />
      </Field>
      {/* What it's for: its instructions. Others read them; the Assistant's
          are built in, and a bot from Explore's are oxbot's (never shown). */}
      <div className="bd-group" id="bdPurposeBox" hidden={central}>
        <Field label={ready ? "Your instructions" : "What it's for"}>
          <TextArea
            id="bdPurpose"
            rows={4}
            maxLength={8000}
            placeholder={ready ? "Anything it should always know or do, e.g. we shop at Costco on Saturdays." : "What should it do?"}
            readOnly={!manage}
            disabled={manage && busy}
            value={purpose}
            onChange={(e) => setPurpose(e.target.value)}
          />
        </Field>
        <Hint id="bdPurposeHint" hidden={!manage}>
          {purposeHint}
        </Hint>
      </div>
      {/* What its page keeps and how it shows it: the data is the bot's,
          the look can change (a layout made for this bot reads the same data). */}
      {live.view && SHOW_ADVANCED ? (
        <div className="bd-group" id="bdPageKind">
          <span className="field-name">Its page</span>
          <p className="bd-page-kind">{pageKindText(live.view, live.page_kind)}</p>
        </div>
      ) : null}
      {/* How its page shows: its things move to the style picked. */}
      {manage && styles && shownAs && !central ? (
        <Field label="Page style" hint={PAGE_STYLE_HINTS[style] ?? ""}>
          <Select id="bdPageStyle" disabled={busy} value={style} onChange={(e) => setStyle(e.target.value)}>
            {PAGE_STYLES.map(([v, text]) => (
              <option key={v} value={v}>
                {text}
              </option>
            ))}
          </Select>
        </Field>
      ) : null}
      <div className="bd-stack" id="bdManage2" hidden={!manage}>
        <div className="bd-group" id="bdShareBox" hidden={central || !picks}>
          <span className="field-name">
            Shared with
          </span>
          <Segmented<Sharing>
            name="bdSharing"
            label="Shared with"
            options={SHARING}
            value={sharing}
            disabled={busy}
            onChange={setSharing}
          />
          <PeoplePick b={b} people={people} chosen={picked} setChosen={setPicked} hidden={sharing !== "people"} />
        </div>
        <p className="note-text" id="bdSharedLine" hidden={central || picks}>
          Shared with everyone in the home
        </p>
        <div className="bd-group" id="bdLeadBox" hidden={central || !manage || !SHOW_ADVANCED}>
          <Switch id="bdLead" checked={lead} onChange={(e) => setLead(e.target.checked)}>
            Lead bot
          </Switch>
          <Hint>Can ask the home's other bots for help and make helper bots for its job, after your OK.</Hint>
        </div>
        <div className="bd-group" id="bdHiddenBox" hidden={!SHOW_ADVANCED}>
          <Switch id="bdHidden" checked={hidden} onChange={(e) => setHidden(e.target.checked)}>
            Browse with the browser hidden
          </Switch>
          <Hint>No browser window while it works. A sign-in or robot check still brings it forward.</Hint>
        </div>
        {/* The purpose's hint already says so, unless the bot has none. */}
        <Hint id="bdHint" hidden={!busy || !central}>
          Wait until it's done working to change this.
        </Hint>
        <details className="advanced" id="bdAdvanced" hidden={!manage || central || !SHOW_ADVANCED}>
          <summary>Advanced</summary>
          <Field label="Kind of job" hint="Decides which AI models it tries, free ones first.">
            <Select id="bdKind" ref={kindRef} disabled={busy} value={kind} onChange={(e) => setKind(e.target.value)}>
              <option value="">Automatic</option>
              {lists.map((l) => (
                <option key={l.kind} value={l.kind}>{`${l.label} — ${l.about}`}</option>
              ))}
              {kindOf(lists, bdList) === "own" ? <option value="own">Its own list of models</option> : null}
            </Select>
          </Field>
          <div className="bd-group" id="bdLongBox">
            <Switch id="bdLong" checked={longMemory} onChange={(e) => setLongMemory(e.target.checked)}>
              Longer memory
            </Switch>
            <Hint>Keeps more of the conversation before summarizing it, for bots that read a lot in one task. Each step uses more AI.</Hint>
          </div>
        </details>
      </div>
      <BotNotes bot={id} notes={notes} manage={manage} />
      <Section className="reports-box" title="Reports" titleId="bdReportsTitle" hidden={!reports?.length}>
        <List id="bdReports">
          {(reports ?? []).map((r) => (
            <ListRow
              className="report-row"
              key={r.id}
              title={
                <button
                  type="button"
                  className="report-open"
                  onClick={() => dispatch(local("ui/open", { dialog: "report", arg: `${id}:${r.id}` }))}
                >
                  {r.title}
                </button>
              }
              sub={`${new Date(r.created_ms).toLocaleDateString([], { month: "short", day: "numeric" })} · ${r.sources} source${r.sources === 1 ? "" : "s"}`}
              trail={
                manage ? (
                  <Button
                    kind="quiet"
                    size="sm"
                    onClick={() => {
                      clearTimeout(timers.current.rep);
                      if (reportArmed !== r.id) {
                        setReportArmed(r.id);
                        timers.current.rep = setTimeout(() => setReportArmed(null), 5000);
                        return;
                      }
                      setReportArmed(null);
                      send({ type: "delete_report", bot: id, id: r.id });
                    }}
                  >
                    {reportArmed === r.id ? "Yes, delete" : "Delete"}
                  </Button>
                ) : null
              }
            />
          ))}
        </List>
      </Section>
      <Section className="rules-box" title="Schedules" titleId="bdSchedTitle">
        <ScheduleList id="bdScheds" list={schedules} withBot={false} />
      </Section>
    </DialogForm>
  );
}

/** Bot settings stay simple for now: name, instructions, sharing, notes,
 *  reports and schedules. The lead-bot and hidden-browser switches, its page
 *  line and Advanced (kind of job, longer memory) are kept but not shown. */
const SHOW_ADVANCED = false;

const SHARING = [
  ["everyone", "Everyone"],
  ["me", "Just me"],
  ["people", "Picked people"],
] as const satisfies readonly (readonly [Sharing, string])[];

/** The bot's own models (the server leaves an empty list out). */
function modelsOf(b: BotInfo): string[] {
  return b.models?.length ? b.models : b.model ? [b.model] : [];
}

/** The kind of job whose models are the bot's list: "" automatic, "own" none of them. */
function kindOf(lists: ModelList[], models: string[]): string {
  if (!models.length) return "";
  return lists.find((l) => sameList(l.models ?? [], models))?.kind ?? "own";
}

// The people a bot may be shared with: everyone oxbot knows but its maker.
function PeoplePick({
  b,
  people,
  chosen,
  setChosen,
  hidden,
}: {
  b: BotInfo;
  people: Person[];
  chosen: string[];
  setChosen: (names: string[]) => void;
  hidden: boolean;
}) {
  const others = people.filter((p) => p.name !== b.created_by);
  return (
    <div className="people-pick" id="bdPeople" hidden={hidden}>
      {!others.length ? <Note>Nobody else yet. Add a device for someone first.</Note> : null}
      {others.map((p) => (
        <Checkbox
          key={p.name}
          value={p.name}
          checked={chosen.includes(p.name)}
          disabled={b.busy}
          onChange={(e) => setChosen(e.target.checked ? [...chosen, p.name] : chosen.filter((n) => n !== p.name))}
        >
          <span className="person-dot maker-dot" style={vars({ person: p.color })} />
          {p.name}
        </Checkbox>
      ))}
    </div>
  );
}

/** Plain words for what a bot's page keeps and how it shows it. */
const KIND_WORDS: Record<string, string> = {
  documents: "documents (stories, briefs)",
  list: "a list",
  log: "a dated log",
  plan: "a day-by-day plan",
};
const LAYOUT_WORDS: Record<string, string> = {
  reader: "a story reader",
  calendar: "a calendar",
  plan: "a week plan",
  trail: "a trip, day by day",
  checklist: "a checklist",
  cards: "cards",
};

/** The styles a page kept as rows can show as, in plain words. */
export const PAGE_STYLES = [
  ["checklist", "Checklist"],
  ["cards", "Cards"],
  ["plan", "Plan"],
  ["trail", "Trail"],
  ["reader", "Reader"],
  ["calendar", "Calendar"],
] as const;
const PAGE_STYLE_HINTS: Record<string, string> = {
  checklist: "Everything on one page with tick boxes: best for to-dos. The bot redoes its page to fit.",
  cards: "Each list on its own tab, pictures shown big: best for things to choose from. The bot redoes its page to fit.",
  plan: "Steps toward a goal, with progress and dates. The bot redoes its page to fit.",
  trail: "Day by day, stops in order: best for trips. The bot redoes its page to fit.",
  reader: "Pages to read, like stories or notes. The bot redoes its page to fit.",
  calendar: "A log by day with each day's totals. The bot redoes its page to fit.",
};

/** How a bot's page shows (`plan` from `plan · plan`); "" when it isn't
 *  kept as rows, or is one the app doesn't offer. */
export function layoutOf(pageKind: string | null | undefined): string {
  const layout = pageKind?.split(" · ")[1] ?? "";
  return PAGE_STYLES.some(([v]) => v === layout) ? layout : "";
}

export function pageKindText(view: string, pageKind: string | null | undefined): string {
  if (!pageKind) return `${view}: a page the bot writes itself.`;
  const [kind = "", layout = ""] = pageKind.split(" · ");
  return `${view}: keeps ${KIND_WORDS[kind] ?? kind}, shown as ${LAYOUT_WORDS[layout] ?? layout}.`;
}
