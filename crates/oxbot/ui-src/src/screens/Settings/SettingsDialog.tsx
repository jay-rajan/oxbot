// Settings: one fixed-size window, six pages down the side: Plan & usage,
// Family (People, Memory), Bots (Schedules, Websites), Notifications (only
// a phone paired with a family's cloud home), Activity and General (with
// Terms & privacy). On a phone it opens to a menu of them,
// and each opens as its own page with a back arrow, like a phone's own
// settings. Opened with `ui/open {dialog:"settings", arg?}` (arg: a page,
// a part, which opens its page there, or "addDevice", which opens People's
// form straight away). The page it was left on is kept for next time.
import { type ReactNode, useCallback, useEffect, useRef, useState } from "react";
import { useApp, useSel } from "../../app/context";
import { BackIcon, Banner, Dialog, DialogFrame, IconButton, Tabs } from "../../components/ui";
import type { SettingsTab } from "../../state/activity";
import { local } from "../../state/store";
import { useMedia } from "../Calendar/HomeMode";
import { useBackCloses } from "../../web/back";
import { expose } from "../../web/testBridge";
import { ActivityTab, askNet } from "./ActivityTab";
import { GeneralTab, UsageAlerts, useAppVersion } from "./GeneralTab";
import { MemoryTab } from "./MemoryTab";
import { NotificationsTab, usePushOffered } from "./NotificationsTab";
import { DeleteFamily, PeopleTab, SignOut } from "./PeopleTab";
import { SchedulesTab } from "./SchedulesTab";
import { TaskPlansSetting } from "./TaskPlansSetting";
import { UsageTab } from "./UsageTab";
import { WebsitesTab } from "./WebsitesTab";
import { PrivacyText, TermsText } from "./Legal";
import "./settings.css";

const TABS: (readonly [SettingsTab, string, string?])[] = [
  ["setPlan", "Plan & usage", "planTab"],
  ["setFamily", "Family", "familyTab"],
  ["setBots", "Bots", "botsTab"],
  ["setScheduled", "Schedules", "schedulesTab"],
  ["setNotify", "Notifications", "notifyTab"],
  ["setActivity", "Activity", "activityTab"],
  ["setGeneral", "General", "generalTab"],
];

const PHONE = "(max-width: 600px)";

const line = { viewBox: "0 0 24 24", fill: "none", stroke: "currentColor", strokeWidth: 1.8, strokeLinecap: "round", strokeLinejoin: "round", "aria-hidden": true } as const;
const ICONS: Record<SettingsTab, ReactNode> = {
  setPlan: (
    <svg {...line}>
      <path d="M4.5 17a8 8 0 1 1 15 0" />
      <path d="M12 13l3.5-4" />
    </svg>
  ),
  setFamily: (
    <svg {...line}>
      <circle cx="9" cy="8" r="3.2" />
      <path d="M3 19c.6-3.2 3-5 6-5s5.4 1.8 6 5M16 5.2a3 3 0 0 1 0 5.6M18 14.4c1.6.7 2.6 2.3 3 4.6" />
    </svg>
  ),
  setBots: (
    <svg {...line}>
      <rect x="4.5" y="8" width="15" height="11" rx="3" />
      <path d="M12 8V4.5M9.5 13h.01M14.5 13h.01M2.5 13v2M21.5 13v2" />
    </svg>
  ),
  setScheduled: (
    <svg {...line}>
      <circle cx="12" cy="12.5" r="7.5" />
      <path d="M12 8.5v4l2.5 2M9 3h6" />
    </svg>
  ),
  setNotify: (
    <svg {...line}>
      <path d="M6 16.5V11a6 6 0 0 1 12 0v5.5l1.5 2h-15z" />
      <path d="M10 20.5a2 2 0 0 0 4 0" />
    </svg>
  ),
  setActivity: (
    <svg {...line}>
      <path d="M3 12h4l2.5-6 5 12 2.5-6h4" />
    </svg>
  ),
  setGeneral: (
    <svg {...line}>
      <path d="M4 7h10M18 7h2M4 17h4M12 17h8" />
      <circle cx="16" cy="7" r="2" />
      <circle cx="10" cy="17" r="2" />
    </svg>
  ),
};

/** A part's heading on a page with several. */
function PartTitle({ id, children }: { id: string; children: ReactNode }) {
  return (
    <h2 className="set-part-title" id={id}>
      {children}
    </h2>
  );
}

/** The phone's first page: each part of Settings, with a word on what's in it. */
function SettingsMenu({ tabs, go, pop }: { tabs: typeof TABS; go: (tab: SettingsTab) => void; pop: boolean }) {
  const owner = useSel((s) => !!s.connection.settings?.owner);
  const sites = useSel((s) => s.home.homeSites.length + (owner ? s.home.mySites.length : 0));
  const people = useSel((s) => s.home.people.length);
  const schedules = useSel((s) => s.cards.allSchedules?.length ?? null);
  const mac = useSel((s) => s.connection.serverName);
  const version = useSel((s) => s.connection.settings?.version);
  const appVersion = useAppVersion();
  const about: Record<SettingsTab, string> = {
    setPlan: "Your plan, and AI used this month",
    setFamily: [people ? `${people} of 6 people` : "Add the family", "what bots remember"].join(" · "),
    setBots: ["Plan cards", sites ? `${sites} ${sites === 1 ? "site" : "sites"} signed in` : "websites"].join(" · "),
    setScheduled: schedules ? `${schedules} repeating` : "Tasks bots run on their own",
    setNotify: "Scheduled results, OKs and sign-ins",
    setActivity: "What went in and out today",
    setGeneral: "AI, startup, about, terms & privacy",
  };
  return (
    <div className={pop ? "settings-menu pop" : "settings-menu"}>
      <nav className="set-card" aria-label="Settings">
        {tabs.map(([id, name]) => (
          <button key={id} type="button" className="set-row nav" data-tab={id} onClick={() => go(id)}>
            <span className="set-icon">{ICONS[id]}</span>
            <span className="set-text">
              <span className="set-name">{name}</span>
              <small>{about[id]}</small>
            </span>
            <span className="set-go" aria-hidden="true">›</span>
          </button>
        ))}
      </nav>
      <SignOut />
      <DeleteFamily />
      <p className="set-foot">
        {(appVersion ? [`Oxbot Family ${appVersion}`, version ? `home ${version}` : ""] : [mac, version ? `version ${version}` : ""]).filter(Boolean).join(" · ")}
      </p>
    </div>
  );
}

export function SettingsDialog() {
  const app = useApp();
  const { dispatch, send, store } = app;
  const open = useSel((s) => s.ui.dialog === "settings");
  const tab = useSel((s) => s.activity.tab);
  const part = useSel((s) => s.activity.part);
  // A family's cloud home: Oxbot Family's terms and privacy.
  const cloud = useSel((s) => !!s.home.profile?.ai_from_service);
  const profilesChanged = useSel((s) => s.home.profilesChanged);
  const arg = useSel((s) => (s.ui.dialog === "settings" ? s.ui.dialogArg : null));
  const phone = useMedia(PHONE);
  // Notifications: only on a phone paired with a family's cloud home.
  const pushOffered = usePushOffered();
  const tabs = pushOffered ? TABS : TABS.filter(([id]) => id !== "setNotify");
  // On a phone: the menu, or one page. Opening to a named page skips the menu.
  const [paged, setPaged] = useState(false);
  // How the last move went, so it slides that way (none on opening: the sheet rises).
  const [move, setMove] = useState<"push" | "pop" | null>(null);
  useEffect(() => {
    if (open) {
      setPaged(!!arg);
      setMove(null);
    }
  }, [open, arg]);
  const onMenu = phone && !paged;
  const back = useCallback(() => {
    setPaged(false);
    setMove("pop");
  }, []);
  // Back from one of its pages goes to the menu, not out of Settings.
  useBackCloses(open && phone && paged, back, "settings-page");
  const onClose = useCallback(() => {
    dispatch(local("ui/close", { dialog: "settings" }));
    // The browser hands focus back to the sidebar button that opened it,
    // ringed as if tabbed to: let it go.
    requestAnimationFrame(() => {
      const el = document.activeElement;
      if (el instanceof HTMLElement && el.closest(".side-foot")) el.blur();
    });
  }, [dispatch]);

  // Tests read the latest door state (door.networks, door.current).
  useEffect(() => expose("door", () => store.getState().home.door), [store]);

  // A tab coming into view asks for what it shows.
  useEffect(() => {
    if (!open || onMenu) return;
    if (tab === "setFamily") send({ type: "get_profile" });
    if (tab === "setActivity") askNet(app);
  }, [open, onMenu, tab, send, app]);

  // Each page opens at its top, or at the part it was opened at
  // (Websites, People…), that part's heading at the top.
  const panes = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open || onMenu) return;
    if (!part) {
      if (panes.current && tab) panes.current.scrollTop = 0;
      return;
    }
    const frame = requestAnimationFrame(() => document.getElementById(`${part}Title`)?.scrollIntoView({ block: "start" }));
    return () => cancelAnimationFrame(frame);
  }, [open, onMenu, part, tab]);

  // Someone's profile changed while People is open: ask again.
  useEffect(() => {
    const s = store.getState();
    if (profilesChanged && s.ui.dialog === "settings" && s.activity.tab === "setFamily") send({ type: "get_profile" });
  }, [profilesChanged, store, send]);

  return (
    <Dialog id="appDlg" size="xl" className="settings-dlg" labelledBy="appTitle" open={open} onClose={onClose}>
      <DialogFrame
        title={
          phone && paged ? (
            <>
              <IconButton label="Back to Settings" id="appBack" className="set-back" onClick={back}>
                <BackIcon />
              </IconButton>
              {tabs.find(([id]) => id === tab)?.[1] ?? "Settings"}
            </>
          ) : (
            "Settings"
          )
        }
        titleId="appTitle"
        onClose={onClose}
        closeId="appClose"
        className={phone ? "settings-frame phone" : "settings-frame"}
        bodyClassName="settings-body"
      >
        <WakeNote />
        {onMenu ? (
          <SettingsMenu
            tabs={tabs}
            pop={phone && move === "pop"}
            go={(id) => {
              dispatch(local("activity/tab", { tab: id }));
              setPaged(true);
              setMove("push");
            }}
          />
        ) : null}
        <Tabs
          hidden={phone}
          label="Settings"
          vertical
          className="settings-tabs"
          tabs={tabs}
          value={tab}
          onChange={(id) => {
            if (tab === id) {
              // Clicking the open tab asks again, as before.
              if (id === "setFamily") send({ type: "get_profile" });
              if (id === "setActivity") askNet(app);
            }
            dispatch(local("activity/tab", { tab: id }));
          }}
        />
        <div ref={panes} className={phone && move === "push" ? "settings-panes push" : "settings-panes"} hidden={onMenu}>
          <div id="setPlan" className="settings-pane" role="tabpanel" hidden={tab !== "setPlan"}>
            <UsageTab hidden={!open || tab !== "setPlan"} />
            <UsageAlerts />
          </div>
          <div id="setFamily" className="settings-pane" role="tabpanel" hidden={tab !== "setFamily"}>
            <PartTitle id="setPeopleTitle">People</PartTitle>
            <PeopleTab hidden={false} />
            <PartTitle id="setMemoryTitle">Memory</PartTitle>
            <MemoryTab hidden={!open || tab !== "setFamily"} />
          </div>
          <div id="setBots" className="settings-pane" role="tabpanel" hidden={tab !== "setBots"}>
            <PartTitle id="setTaskPlansTitle">Plans</PartTitle>
            <TaskPlansSetting />
            <PartTitle id="setSigninsTitle">Websites</PartTitle>
            <WebsitesTab hidden={false} />
          </div>
          <div id="setScheduled" className="settings-pane" role="tabpanel" hidden={tab !== "setScheduled"}>
            <SchedulesTab hidden={!open || tab !== "setScheduled"} />
          </div>
          {pushOffered ? (
            <div id="setNotify" className="settings-pane" role="tabpanel" hidden={tab !== "setNotify"}>
              <NotificationsTab hidden={!open || tab !== "setNotify"} />
            </div>
          ) : null}
          <div id="setActivity" className="settings-pane" role="tabpanel" hidden={tab !== "setActivity"}>
            <ActivityTab hidden={tab !== "setActivity"} />
          </div>
          <div id="setGeneral" className="settings-pane" role="tabpanel" hidden={tab !== "setGeneral"}>
            <GeneralTab hidden={false} />
            <PartTitle id="setLegalTitle">Terms &amp; privacy</PartTitle>
            <div id="setLegal" className="settings-part">
              <TermsText cloud={cloud} />
              <PrivacyText cloud={cloud} />
            </div>
          </div>
        </div>
      </DialogFrame>
    </Dialog>
  );
}

/** On a phone: a change made here waits for the home computer (still
 *  starting); it's saved once it's up. Nothing is said otherwise. */
function WakeNote() {
  const { phone } = useApp();
  const status = useSel((s) => s.connection.status);
  const changes = useSel((s) => s.connection.heldChanges);
  if (!phone || status === "open" || changes === 0) return null;
  const name = phone.homeComputer || "the home computer";
  const text = `Starting ${name}… This takes a few seconds; your change is saved as soon as it's up.`;
  return (
    <Banner className="settings-wake" id="settingsWake" role="status">
      {text}
    </Banner>
  );
}
