// The profile fields, shared by the welcome screen and Settings → People:
// name and color (never sent to bots). The home's area is a home
// setting (Settings → General); what bots should know about a person is
// their memory list (Settings → Memory).
import { useEffect, useRef, useState } from "react";
import { PrivacyText, TermsText } from "../Settings/Legal";
import { Checkbox, Field, Input, vars } from "../../components/ui";
import type { ProfileView } from "../../net/protocol";
import { type ProfileDraft, draftFrom } from "./profile";
import "./welcome.css";

/** A draft that follows the server's view, except while the form is in use. */
export function useProfileDraft(view: ProfileView | null) {
  const formRef = useRef<HTMLFormElement>(null);
  const [draft, setDraft] = useState<ProfileDraft | null>(view ? draftFrom(view) : null);
  useEffect(() => {
    if (!view) return;
    if (formRef.current?.contains(document.activeElement)) return;
    setDraft(draftFrom(view));
  }, [view]);
  return { formRef, draft, setDraft };
}

type TextKey = "name";
type Legal = "terms" | "privacy";

/** A link inside a checkbox's text: opens the text without ticking the box. */
function LegalLink({ children, onOpen }: { children: string; onOpen: () => void }) {
  return (
    <button
      type="button"
      className="legal-link"
      onClick={(e) => {
        e.preventDefault();
        e.stopPropagation();
        onOpen();
      }}
    >
      {children}
    </button>
  );
}

/** `boxId` is the fields' box id ("welcomeFields", "meFields"): the colour
 *  radios and the photo picker are named after it. */
export function ProfileFields({
  boxId,
  view,
  draft,
  onChange,
}: {
  boxId: string;
  view: ProfileView;
  draft: ProfileDraft;
  onChange: (d: ProfileDraft) => void;
}) {
  const set = (patch: Partial<ProfileDraft>) => onChange({ ...draft, ...patch });
  // Which of the terms is open to read, right under the boxes.
  const [reading, setReading] = useState<Legal | null>(null);
  const openLegal = (which: Legal) => {
    setReading(which);
    requestAnimationFrame(() => document.getElementById(`${boxId}${which === "terms" ? "Terms" : "Privacy"}`)?.scrollIntoView({ block: "start", behavior: "smooth" }));
  };
  const onToggle = (which: Legal, open: boolean) => setReading((cur) => (open ? which : cur === which ? null : cur));

  const field = (label: string, key: TextKey, max: number, hint: string, placeholder?: string) => (
    <Field label={label} hint={hint}>
      <Input data-key={key} maxLength={max} autoComplete="off" placeholder={placeholder} value={draft[key]} onChange={(e) => set({ [key]: e.target.value })} />
    </Field>
  );

  return (
    <div id={boxId} className="profile-fields">
      {field("Name", "name", 40, "Bots never see your name.")}
      {/* Color: shown with your messages, never sent to bots. */}
      <div className="pf">
        <div className="swatches">
          {view.colors.map((c) => (
            <label key={c} style={vars({ person: c })} title={c}>
              <input type="radio" name={`${boxId}Color`} value={c} checked={c === draft.color} aria-label={c} onChange={() => set({ color: c })} />
            </label>
          ))}
        </div>
      </div>
      {view.owner_confirm ? (
        <div className="confirms">
          <Checkbox data-confirm="adult" checked={draft.adult} onChange={(e) => set({ adult: e.target.checked })}>
            I'm 18 or older.
          </Checkbox>
          <Checkbox data-confirm="terms" checked={draft.terms} onChange={(e) => set({ terms: e.target.checked })}>
            I accept {view.ai_from_service ? "Oxbot Family's" : "oxbot's"} <LegalLink onOpen={() => openLegal("terms")}>Terms of use</LegalLink> and{" "}
            <LegalLink onOpen={() => openLegal("privacy")}>Privacy policy</LegalLink>, including how kid accounts work
            {view.ai_from_service ? "." : <>, and OpenRouter's terms (openrouter.ai/terms) for the home's AI account.</>}
          </Checkbox>
          <details className="legal-read" id={`${boxId}Terms`} open={reading === "terms"} onToggle={(e) => onToggle("terms", e.currentTarget.open)}>
            <summary>Terms of use</summary>
            <TermsText cloud={view.ai_from_service} />
          </details>
          <details className="legal-read" id={`${boxId}Privacy`} open={reading === "privacy"} onToggle={(e) => onToggle("privacy", e.currentTarget.open)}>
            <summary>Privacy policy</summary>
            <PrivacyText cloud={view.ai_from_service} />
          </details>
        </div>
      ) : null}
    </div>
  );
}
