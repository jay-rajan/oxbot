// Settings → Websites: one list. The home's sites (shared bots) first, then
// the owner's private ones (their private bots ask for those themselves;
// nobody else has any). A home
// row's actions are on the row: Open (only on the home computer) and Sign out (there, or by an administrator anywhere: a
// cloud home has no home computer); a private row's only action is Share
// with the home. Each sign-in is remembered until someone signs out of it.
import { useApp, useSel } from "../../app/context";
import { Button, cx, Hint, List, ListRow, Note, Section } from "../../components/ui";
import type { SiteInfo } from "../../net/protocol";
import { siteRows } from "./format";
import { useArm } from "./useArm";

/** The site's own icon (from that browser's saved icons), else its first letter. */
function SiteMark({ s }: { s: SiteInfo }) {
  if (s.icon?.startsWith("data:image/"))
    return (
      <span className="site-mark has-icon">
        <img src={s.icon} alt="" />
      </span>
    );
  return <span className="site-mark">{s.site.replace(/^www\./, "")[0] || "?"}</span>;
}

const NO_SITES: SiteInfo[] = [];

export function WebsitesTab({ hidden }: { hidden: boolean }) {
  const { send } = useApp();
  const homeComputer = useSel((s) => !!s.connection.settings?.home_computer);
  const admin = useSel((s) => !!s.connection.settings?.admin);
  const canSignOut = homeComputer || admin;
  const homeSites = useSel((s) => s.home.homeSites);
  // Only the owner of the home computer has private sign-ins.
  const ownsHome = useSel((s) => !!s.connection.settings?.owner);
  const allMine = useSel((s) => s.home.mySites);
  const mySites = ownsHome ? allMine : NO_SITES;
  const row = useArm();
  const all = useArm();
  const mineAll = useArm();
  const rows = siteRows(homeSites, mySites);

  const homeAll = homeSites.length > 0 && canSignOut;
  return (
    <div id="setSignins" className="settings-pane" role="tabpanel" hidden={hidden}>
      <Section>
        <Hint id="siteHint">
          {ownsHome
            ? "Bots ask you to sign in when a website needs it; shared bots then use it. Private bots ask for their own. Sign-ins are remembered until you sign out of them here."
            : "Bots use the home browser and the websites the home is signed in to. Sign-ins are remembered until someone signs out of them here."}
        </Hint>
      </Section>
      <Section>
        <List className="site-rows" id="siteRows">
          {rows.length === 0 ? (
            <li>
              <Note>No websites yet.</Note>
            </li>
          ) : null}
          {rows.map(({ site: s, mine }) => {
            const key = (mine ? "me:" : "home:") + s.site;
            const since = s.signed_in_ms
              ? ` · since ${new Date(s.signed_in_ms).toLocaleDateString([], { month: "short", day: "numeric" })}`
              : "";
            return (
              <ListRow
                key={key}
                className={cx("site-row", mine && "private")}
                lead={<SiteMark s={s} />}
                title={s.site}
                sub={mine ? `Private: your bots · remembered${since}` : `Shared bots · remembered${since}`}
                trail={
                  mine ? (
                    // The home computer says when it's shared (or why it couldn't be).
                    <Button
                      kind="quiet"
                      size="sm"
                      title="Shared bots can then use this sign-in too. Your private bots keep theirs."
                      onClick={() => send({ type: "share_site", site: s.site })}
                    >
                      Share with the home
                    </Button>
                  ) : (
                    <>
                      {/* Only the home computer opens the home browser; it or an administrator signs it out. */}
                      {canSignOut ? (
                        <>
                          {homeComputer ? (
                            <Button kind="quiet" size="sm" onClick={() => send({ type: "open_site", site: s.site, mine: false })}>
                              Open
                            </Button>
                          ) : null}
                          <Button
                            kind="quiet"
                            size="sm"
                            onClick={() => {
                              if (row.fire(key)) send({ type: "sign_out_site", site: s.site, mine: false });
                            }}
                          >
                            {row.armed === key ? "Yes, sign out" : "Sign out"}
                          </Button>
                        </>
                      ) : null}
                    </>
                  )
                }
              />
            );
          })}
        </List>
        <div className="btn-row" hidden={!homeAll && !mySites.length}>
          <Button
            size="sm"
            id="signOutAll"
            hidden={!homeAll}
            onClick={() => {
              if (all.fire("all")) send({ type: "sign_out_all", mine: false });
            }}
          >
            {all.armed === "all" ? "Yes, sign out everywhere" : "Sign out of all sites"}
          </Button>
          <Button
            size="sm"
            id="signOutMine"
            hidden={!mySites.length}
            onClick={() => {
              if (mineAll.fire("mine")) send({ type: "sign_out_all", mine: true });
            }}
          >
            {mineAll.armed === "mine" ? "Yes, sign out of all your private sites" : "Sign out of all your private sites"}
          </Button>
        </div>
      </Section>
    </div>
  );
}
