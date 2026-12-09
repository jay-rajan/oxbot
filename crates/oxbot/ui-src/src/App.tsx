// The page: the sidebar and the open bot's chat, the dialogs, and the toast.
// Same structure, ids and classes as the hand-written page, so the
// end-to-end tests apply as they are. The frame's layout is in shell.css.
import { useSel } from "./app/context";
import { setWeekStart } from "./state/calendar";
import { Toast } from "./components/ui";
import { CalendarView } from "./screens/Calendar/CalendarView";
import { NotesView } from "./screens/Notes/NotesView";
import { MealsView } from "./screens/Meals/MealsView";
import { GroceriesView } from "./screens/Meals/GroceriesView";
import { pageOf, useHomeMode, useSavedHomeMode } from "./screens/Calendar/HomeMode";
import { BotSettingsDialog } from "./screens/BotSettings/BotSettingsDialog";
import { ChatMain, UsageToasts } from "./screens/Chat/ChatMain";
import { ReportDialog } from "./screens/Chat/ReportDialog";
import { CaseDialog } from "./screens/Compare/CaseDialog";
import { CompareDialog } from "./screens/Compare/CompareDialog";
import { PiecesDialog } from "./screens/Pieces/PiecesDialog";
import { SettingsDialog } from "./screens/Settings/SettingsDialog";
import { BotPage } from "./screens/BotPage/BotPage";
import { ExploreDialog } from "./screens/Explore/ExploreDialog";
import { Tour } from "./components/Tour";
import { MediaAsk } from "./components/MediaAsk";
import { Updating } from "./components/Updating";
import { PushAsk } from "./components/PushAsk";
import { FileDialog } from "./screens/Notes/FileDialog";
import { NOTES_BOT } from "./screens/Chat/actions";
import { NewBotDialog } from "./screens/Sidebar/NewBotDialog";
import { PhoneTabs } from "./screens/Sidebar/PhoneTabs";
import { Sidebar } from "./screens/Sidebar/Sidebar";
import { NameDialog } from "./screens/Welcome/NameDialog";
import { WelcomeDialog } from "./screens/Welcome/WelcomeDialog";
import "./shell.css";

export function App() {
  const page = useSel(pageOf);
  const current = useSel((s) => s.ui.current);
  // Every calendar's first day, set before the views below draw.
  const weekStartsOn = useSel((s) => s.connection.settings?.week_start);
  setWeekStart(weekStartsOn);
  const mode = useHomeMode();
  // No AI (the Family Planner): no message box under a Home view.
  const aiOff = useSel((s) => !!s.home.profile?.ai_off);
  useSavedHomeMode();
  return (
    <>
      {/* A Home view sits beside the chat on a wide screen (calendar.css). */}
      <div className={page === "chat" ? "app" : `app home mode-${mode} page-${page}${aiOff ? " ai-off" : ""}`}>
        <Sidebar />
        {page === "calendar" ? <CalendarView /> : null}
        {page === "notes" ? <NotesView /> : null}
        {page === "meals" ? <MealsView /> : null}
        {page === "groceries" ? <GroceriesView /> : null}
        {page === "view" ? <BotPage /> : null}
        <ChatMain />
      </div>
      <PhoneTabs />
      <NewBotDialog />
      {/* Files for Records: asked about here, whether they came from the
          chat's box or Records' "Add a record" (the chat may be hidden). */}
      {current === NOTES_BOT ? <FileDialog bot={NOTES_BOT} /> : null}
      <ExploreDialog />
      <Tour />
      <PushAsk />
      <MediaAsk />
      <BotSettingsDialog />
      <ReportDialog />
      <SettingsDialog />
      <WelcomeDialog />
      <NameDialog />
      <CaseDialog />
      <CompareDialog />
      <PiecesDialog />
      <Updating />
      <UsageToasts />
      <Toast />
    </>
  );
}
