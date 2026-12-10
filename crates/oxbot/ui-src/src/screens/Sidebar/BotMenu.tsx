// The right-click menu: a bot's (the same rules as its ··· settings) or a
// section's. Right-click, a long press on a phone, or the menu key opens it;
// a press elsewhere, Escape, Tab, scrolling the list or resizing closes it.
// Styled by components/ui/menu.css (its ›, drawn by CSS, turns when the
// section list is open).
import { type KeyboardEvent, type MouseEvent, type PointerEvent as RPointerEvent, useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useApp, useSel } from "../../app/context";
import { avatarColor, avatarSvg } from "../../components/brand";
import { vars } from "../../components/ui";
import { useBackCloses } from "../../web/back";
import { usePhone } from "./SideButton";
import { chosenGroups, KINDS, kindOf, templateKinds } from "../../state/groups";
import { HOME_LEADS } from "../../state/sidebar";
import { local } from "../../state/store";
import type { NameAsk as AskName } from "../Welcome/NameDialog";
import { mayKeepPrivate, ownsHome } from "../BotSettings/sharing";

export type MenuFor = { bot: string; section?: undefined } | { section: string; bot?: undefined };
export interface MenuAt {
  for: MenuFor;
  x: number;
  y: number;
}

interface Item {
  label?: string;
  rule?: boolean;
  confirm?: string;
  danger?: boolean;
  disabled?: boolean;
  title?: string;
  sub?: boolean;
  expanded?: boolean;
  indent?: boolean;
  checked?: boolean;
  act?: () => void;
}

export function menuKey(ev: KeyboardEvent): boolean {
  return ev.key === "ContextMenu" || (ev.key === "F10" && ev.shiftKey);
}

/** Focuses the row or section header a menu was for (after it closes). */
export function refocus(f: MenuFor): void {
  const nav = document.getElementById("bots");
  if (!nav) return;
  const el = f.bot
    ? [...nav.querySelectorAll<HTMLElement>(".bot-item")].find((e) => e.dataset.bot === f.bot)
    : [...nav.querySelectorAll<HTMLElement>(".group")].find((g) => g.dataset.key === `s:${f.section}`)?.querySelector<HTMLElement>(".group-head");
  el?.focus();
}

export function BotMenu({
  at,
  close,
  askName,
}: {
  at: MenuAt | null;
  close: (refocusAfter?: boolean) => void;
  askName: (a: AskName) => void;
}) {
  const { send, dispatch, toast } = useApp();
  const byId = useSel((s) => s.bots.byId);
  const sections = useSel((s) => s.home.sections);
  const placed = useSel((s) => s.home.placed);
  const readyBots = useSel((s) => s.home.readyBots);
  const busyNow = useSel((s) => s.sidebar.busy);
  const settings = useSel((s) => s.connection.settings);
  const pinned = useSel((s) => s.sidebar.pinned);
  const [openSub, setOpenSub] = useState(false);
  // A phone shows it as a sheet from the bottom (as phones' own long-press
  // menus): the bot at the top, big rows, Move to as a second page.
  const phone = usePhone();
  const [armed, setArmed] = useState<string | null>(null);
  const ref = useRef<HTMLDivElement>(null);
  const menuFor = at?.for ?? null;
  const target = menuFor?.bot ?? (menuFor ? `s:${menuFor.section}` : null);

  // A new menu starts with the section list folded and nothing armed.
  useEffect(() => {
    setOpenSub(false);
    setArmed(null);
  }, [at]);
  // Two-step: the first press relabels the item, the second does it; after 5 s it goes back.
  useEffect(() => {
    if (!armed) return;
    const t = setTimeout(() => setArmed(null), 5000);
    return () => clearTimeout(t);
  }, [armed]);

  // Gone (deleted here or on another device): the menu closes.
  const gone = !!menuFor && (menuFor.bot ? !byId[menuFor.bot] : !sections.some((x) => x.id === menuFor.section));
  useEffect(() => {
    if (gone) close();
  }, [gone, close]);

  const open = !!at && !gone;
  // Back closes the sheet (or its second page) first.
  useBackCloses(open && phone, () => (openSub ? setOpenSub(false) : close()), "botMenu");
  // A short tap of vibration as it opens, as a phone's long press does.
  useEffect(() => {
    if (open && phone) navigator.vibrate?.(12);
  }, [open, phone]);
  // Escape closes it first (before the phone drawer or a dialog); a press
  // anywhere else, or the window changing, closes it.
  useEffect(() => {
    if (!open) return;
    const key = (ev: globalThis.KeyboardEvent) => {
      if (ev.key === "Escape") {
        ev.preventDefault();
        ev.stopPropagation();
        close(true);
      }
    };
    const down = (ev: PointerEvent) => {
      if (!ref.current?.contains(ev.target as Node)) close();
    };
    const resize = () => close();
    document.addEventListener("keydown", key, true);
    document.addEventListener("pointerdown", down, true);
    window.addEventListener("resize", resize);
    return () => {
      document.removeEventListener("keydown", key, true);
      document.removeEventListener("pointerdown", down, true);
      window.removeEventListener("resize", resize);
    };
  }, [open, close]);

  const items: Item[] = [];
  if (open && menuFor?.bot) {
    const id = menuFor.bot;
    const b = byId[id];
    if (b) {
      const name = b.name || id;
      // Its settings (or, for one they don't manage, its reports), as the
      // name at the top of its chat opens them.
      if (!b.locked) {
        items.push({
          label: b.can_manage ? "Bot settings" : "Reports",
          act: () => {
            close();
            dispatch(local("ui/select", { bot: id }));
            dispatch(local("ui/open", { dialog: "botSettings" }));
          },
        });
      }
      // Pinned bots sit at the top of the list, on this device.
      if (!HOME_LEADS.some((h) => h.id === id)) {
        const on = pinned.includes(id);
        items.push({
          label: on ? "Unpin" : "Pin to top",
          act: () => {
            close();
            dispatch(local("sidebar/pin", { bot: id, pinned: !on }));
          },
        });
      }
      if (b.can_manage) {
        items.push({
          label: "Rename…",
          act: () => {
            close();
            askName({
              title: `Rename ${name}`,
              value: name,
              max: 60,
              done: (n) => {
                if (n && n !== b.name) send({ type: "rename_bot", bot: id, name: n });
              },
            });
          },
        });
        const busy = !!(busyNow[id] ?? b.busy);
        const wait = "Wait until it's done working";
        if (b.private && ownsHome(settings)) {
          items.push({
            label: "Make shared",
            confirm: "Yes, share with everyone",
            disabled: busy,
            title: busy ? wait : "Everyone sees and uses it, and its chat",
            act: () => {
              close(true);
              send({ type: "set_private", bot: id, private: false });
            },
          });
        } else if (mayKeepPrivate(b, settings)) {
          // Only the owner keeps bots private, and only their own.
          items.push({
            label: "Make private",
            disabled: busy,
            title: busy ? wait : "",
            act: () => {
              close(true);
              send({ type: "set_private", bot: id, private: true });
              toast("Private now: only you and the home's administrators see it.");
            },
          });
        }
      }
      if (!HOME_LEADS.some((h) => h.id === id)) {
        // The home screen groups bots by kind: Move to files the bot
        // in this person's own section of that name (made the first time),
        // so it shows there on every device of theirs; Automatic goes back
        // to its template's kind, or the one its name suggests.
        const chosen = chosenGroups(sections, placed)[id];
        const auto = templateKinds(readyBots)[id] ?? kindOf(b);
        items.push({ label: "Move to", sub: true, expanded: openSub, act: () => setOpenSub((o) => !o) });
        if (openSub) {
          for (const kind of KINDS.filter((k) => k !== "Other"))
            items.push({
              label: kind,
              indent: true,
              checked: chosen === kind,
              act: () => {
                close(true);
                if (chosen === kind) return;
                const sec = sections.find((x) => x.name === kind);
                send(sec ? { type: "move_bot", bot: id, section: sec.id } : { type: "create_section", name: kind, bot: id });
              },
            });
          items.push({
            label: `Automatic (${auto})`,
            indent: true,
            checked: chosen === undefined,
            title: "Where its template or its name puts it",
            act: () => {
              close(true);
              if (placed[id]) send({ type: "move_bot", bot: id, section: null });
            },
          });
        }
      }
      // Compare is a developer tool: only the owner, and only with developer tools on.
      if (settings?.owner && settings.dev_tools && !b.central && !b.locked)
        items.push({
          label: "Compare…",
          act: () => {
            close();
            dispatch(local("ui/open", { dialog: "compare", arg: id }));
          },
        });
      if (b.can_manage) {
        items.push({ rule: true });
        items.push({
          label: "Delete…",
          confirm: `Yes, delete ${name}`,
          danger: true,
          act: () => {
            close();
            send({ type: "delete_bot", bot: id });
          },
        });
      }
    }
  } else if (open && menuFor?.section) {
    const sec = sections.find((s) => s.id === menuFor.section);
    if (sec) {
      items.push({
        label: "Rename…",
        act: () => {
          close();
          askName({
            title: `Rename ${sec.name}`,
            value: sec.name,
            max: 40,
            done: (n) => {
              if (n !== sec.name) send({ type: "rename_section", id: sec.id, name: n });
            },
          });
        },
      });
      items.push({
        label: "Delete",
        confirm: `Yes, delete ${sec.name} (its bots stay)`,
        danger: true,
        act: () => {
          close(true);
          send({ type: "delete_section", id: sec.id });
        },
      });
    }
  }
  const who = menuFor?.bot ? byId[menuFor.bot]?.name : sections.find((s) => s.id === menuFor?.section)?.name;

  // Kept inside the window; the first item takes focus when it opens.
  const opened = useRef<string | null>(null);
  useLayoutEffect(() => {
    const menu = ref.current;
    if (!menu || !open || !at) {
      opened.current = null;
      return;
    }
    if (phone) {
      menu.style.left = "";
      menu.style.top = "";
      return;
    }
    const r = menu.getBoundingClientRect();
    menu.style.left = `${Math.max(8, Math.min(at.x, innerWidth - r.width - 8))}px`;
    menu.style.top = `${Math.max(8, Math.min(at.y, innerHeight - r.height - 8))}px`;
    if (opened.current !== target) {
      opened.current = target;
      menu.querySelector("button")?.focus();
    }
  });

  const keyDown = (ev: KeyboardEvent<HTMLDivElement>) => {
    const list = [...(ref.current?.querySelectorAll("button") ?? [])];
    const i = list.indexOf(document.activeElement as HTMLButtonElement);
    if (ev.key === "ArrowDown" || ev.key === "ArrowUp") {
      ev.preventDefault();
      const n = list.length;
      const down = ev.key === "ArrowDown";
      if (n) list[i < 0 ? (down ? 0 : n - 1) : (i + (down ? 1 : n - 1)) % n]?.focus();
    } else if (ev.key === "Home" || ev.key === "End") {
      ev.preventDefault();
      (ev.key === "Home" ? list[0] : list[list.length - 1])?.focus();
    } else if (ev.key === "Tab") close(true);
  };

  // The sheet: its first page leaves out Move to's choices (they're the
  // second page), the second shows only them.
  const sheetItems = phone ? items.filter((it) => (openSub ? it.indent : !it.indent)) : items;
  const drag = useRef<{ y: number; dy: number } | null>(null);
  const grab = (ev: RPointerEvent<HTMLDivElement>) => {
    drag.current = { y: ev.clientY, dy: 0 };
    ev.currentTarget.setPointerCapture(ev.pointerId);
  };
  const pull = (ev: RPointerEvent<HTMLDivElement>) => {
    if (!drag.current || !ref.current) return;
    drag.current.dy = Math.max(0, ev.clientY - drag.current.y);
    ref.current.style.transform = `translateY(${drag.current.dy}px)`;
  };
  const letGo = () => {
    const d = drag.current;
    drag.current = null;
    if (ref.current) ref.current.style.transform = "";
    if (d && d.dy > 80) close();
  };
  const botId = menuFor?.bot;
  const sheetHead = phone && open ? (
    <div className="sheet-head" onPointerDown={grab} onPointerMove={pull} onPointerUp={letGo} onPointerCancel={letGo}>
      <span className="sheet-grab" aria-hidden="true" />
      {openSub ? (
        <button type="button" className="sheet-back" onClick={(ev) => { ev.stopPropagation(); setOpenSub(false); }} aria-label="Back">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="M15 5l-7 7 7 7" /></svg>
          <span>Move {who} to</span>
        </button>
      ) : (
        <span className="sheet-who">
          {botId ? (
            // biome-ignore lint/security/noDangerouslySetInnerHtml: oxbot's own SVG
            <span className="sheet-face" style={vars({ tint: avatarColor(botId) })} dangerouslySetInnerHTML={{ __html: avatarSvg(botId, !!byId[botId]?.central) }} />
          ) : null}
          <b>{who}</b>
        </span>
      )}
    </div>
  ) : null;
  return createPortal(
    <>
    {phone && open ? <div className="sheet-scrim" aria-hidden="true" /> : null}
    <div className={phone ? "menu-pop menu-sheet" : "menu-pop"} id="botMenu" role="menu" hidden={!open} ref={ref} aria-label={open ? who || "Menu" : undefined} onKeyDown={keyDown}>
      {sheetHead}
      {open
        ? sheetItems.map((it, n) => {
            if (it.rule) return <hr key={`rule${n}`} className="menu-rule" role="separator" />;
            const key = `${it.indent ? "sub:" : ""}${it.label}`;
            const isArmed = !!it.confirm && armed === key;
            const click = (ev: MouseEvent) => {
              ev.stopPropagation();
              if (it.disabled) return;
              if (it.confirm && !isArmed) {
                setArmed(key);
                return;
              }
              it.act?.();
            };
            const cls = ["menu-item", it.indent ? "sub" : "", it.danger || isArmed ? "danger" : ""].filter(Boolean).join(" ");
            return (
              <button
                key={key}
                type="button"
                role={it.checked !== undefined ? "menuitemradio" : "menuitem"}
                aria-checked={it.checked !== undefined ? String(it.checked) as "true" | "false" : undefined}
                aria-haspopup={it.sub ? "true" : undefined}
                aria-expanded={it.sub ? String(!!it.expanded) as "true" | "false" : undefined}
                className={cls}
                title={it.title || undefined}
                aria-disabled={it.disabled ? "true" : undefined}
                onClick={click}
              >
                {isArmed ? it.confirm : it.label}
              </button>
            );
          })
        : null}
    </div>
    </>,
    document.body,
  );
}
