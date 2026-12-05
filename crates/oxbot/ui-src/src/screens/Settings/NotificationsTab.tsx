// Settings → Notifications, on a phone paired with a family's cloud home:
// this phone's switches (kept by oxbot's accounts, which checks them before
// every push), and where the phone's own permission stands. Not on the home
// computer, nor on a phone paired with a Mac: no pushes there.
import { useCallback, useEffect, useState } from "react";
import { useSel } from "../../app/context";
import { Banner, Button, ErrorText, Hint, Section, Switch } from "../../components/ui";
import { deviceBridge, type PushBridge, type PushPermission, type PushSwitches } from "../../web/address";

/** The switches, in order: [key, words, admins only]. */
export const PUSH_SWITCHES: readonly (readonly [keyof PushSwitches, string, boolean])[] = [
  ["all", "Notifications", false],
  ["results", "Scheduled results", false],
  ["asks", "OKs and sign-ins", false],
  ["kids", "Kids' messages", true],
];

const IDS: Record<keyof PushSwitches, string> = { all: "pushAll", results: "pushResults", asks: "pushAsks", kids: "pushKids" };

/** What the screen shows. */
export interface PushView {
  /** null until the phone has said. */
  permission: PushPermission | null;
  /** null until accounts has said. */
  switches: PushSwitches | null;
  error: string | null;
}

export const EMPTY_VIEW: PushView = { permission: null, switches: null, error: null };

/** Reads the phone's permission and this phone's switches. */
export async function loadPush(push: PushBridge): Promise<PushView> {
  const { permission } = await push.state().catch(() => ({ permission: "unavailable" as const }));
  try {
    return { permission, switches: await push.settings(), error: null };
  } catch (e) {
    return { permission, switches: null, error: String(e) };
  }
}

/** Saves one switch: shown at once, then as accounts answers (or put back,
 *  with why, if it refuses). */
export async function savePush(push: PushBridge, view: PushView, key: keyof PushSwitches, on: boolean, show: (v: PushView) => void): Promise<PushView> {
  const before = view.switches;
  if (!before) return view;
  show({ ...view, switches: { ...before, [key]: on }, error: null });
  try {
    const switches = await push.settings({ [key]: on });
    const done = { ...view, switches, error: null };
    show(done);
    return done;
  } catch (e) {
    const failed = { ...view, switches: before, error: `Couldn't save: ${e}` };
    show(failed);
    return failed;
  }
}

/** The screen itself, from what's known. */
export function NotificationsView({
  view,
  admin,
  onToggle,
  onAsk,
  onOpenSettings,
  onRetry,
}: {
  view: PushView;
  admin: boolean;
  onToggle: (key: keyof PushSwitches, on: boolean) => void;
  onAsk: () => void;
  onOpenSettings: () => void;
  onRetry: () => void;
}) {
  const { permission, switches, error } = view;
  return (
    <Section id="pushSection" title="On this phone">
      {permission === "denied" ? (
        <Banner
          tone="warn"
          id="pushDenied"
          actions={
            <Button size="sm" id="pushOpenSettings" onClick={onOpenSettings}>
              Open phone settings
            </Button>
          }
        >
          Notifications are turned off for Oxbot Family in this phone's settings.
        </Banner>
      ) : null}
      {permission === "prompt" ? (
        <Banner
          id="pushPrompt"
          actions={
            <Button size="sm" kind="primary" id="pushAsk" onClick={onAsk}>
              Turn on
            </Button>
          }
        >
          This phone hasn't allowed notifications from Oxbot Family yet.
        </Banner>
      ) : null}
      {permission === "unavailable" ? <Hint id="pushUnavailable">This phone app can't get notifications.</Hint> : null}
      {PUSH_SWITCHES.filter(([, , adminsOnly]) => admin || !adminsOnly).map(([key, words]) => (
        <Switch
          key={key}
          id={IDS[key]}
          checked={switches ? switches[key] : false}
          disabled={!switches || (key !== "all" && !switches.all)}
          onChange={(e) => onToggle(key, e.target.checked)}
        >
          {words}
        </Switch>
      ))}
      <Hint id="pushHint">A notification says only which bot and what happened; the rest shows in the app.</Hint>
      {error ? (
        <div className="btn-row">
          <ErrorText id="pushErr">{error}</ErrorText>
          {switches ? null : (
            <Button size="sm" kind="quiet" id="pushRetry" onClick={onRetry}>
              Try again
            </Button>
          )}
        </div>
      ) : null}
    </Section>
  );
}

/** Whether this phone gets notifications from its home (a cloud home's
 *  phone app); false on the home computer and a Mac's phones. */
export function usePushOffered(): boolean {
  const [offered, setOffered] = useState(false);
  useEffect(() => {
    let live = true;
    deviceBridge(window)
      ?.push?.state()
      .then((s) => live && setOffered(s.cloud))
      .catch(() => {});
    return () => {
      live = false;
    };
  }, []);
  return offered;
}

export function NotificationsTab({ hidden }: { hidden: boolean }) {
  const admin = useSel((s) => !!s.connection.settings?.admin);
  const [view, setView] = useState<PushView>(EMPTY_VIEW);
  const push = deviceBridge(window)?.push;

  const load = useCallback(() => {
    if (push) loadPush(push).then(setView);
  }, [push]);
  // Read each time it opens, and on coming back from the phone's settings.
  useEffect(() => {
    if (hidden) return;
    load();
    const back = () => {
      if (!document.hidden) load();
    };
    document.addEventListener("visibilitychange", back);
    return () => document.removeEventListener("visibilitychange", back);
  }, [hidden, load]);

  if (!push) return null;
  return (
    <div id="setNotify" className="settings-pane" role="tabpanel" hidden={hidden}>
      <NotificationsView
        view={view}
        admin={admin}
        onToggle={(key, on) => {
          savePush(push, view, key, on, setView);
        }}
        onAsk={() => {
          push
            .ask()
            .then((permission) => setView((v) => ({ ...v, permission })))
            .catch((e) => setView((v) => ({ ...v, error: String(e) })));
        }}
        onOpenSettings={() => {
          push.openSettings().catch((e) => setView((v) => ({ ...v, error: String(e) })));
        }}
        onRetry={load}
      />
    </div>
  );
}
