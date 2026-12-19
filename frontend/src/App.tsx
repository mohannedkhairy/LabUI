import { lazy, Suspense, useEffect, useRef, useState, type MouseEvent } from "react";
import { useQuery } from "@tanstack/react-query";
import { api, type ReadyResponse } from "./api";
import { NAV, WORKSPACES, resolveRoute } from "./navigation";
import ModuleIcon from "./components/ModuleIcon";
import { setAppearance } from "./appearance";
import ChatPage from "./pages/ChatPage";
import SearchPage from "./pages/SearchPage";
import LibraryPage from "./pages/LibraryPage";
import GraphPage from "./pages/GraphPage";
const StylePage = lazy(() => import("./pages/StylePage"));
const WritingPage = lazy(() => import("./pages/WritingPage"));
import EquipmentPage from "./pages/EquipmentPage";
import EvidencePage from "./pages/EvidencePage";
import ManuscriptsPage from "./pages/ManuscriptsPage";
import SubmissionsPage from "./pages/SubmissionsPage";
import SetupPage from "./pages/SetupPage";
import ScoutPage from "./pages/ScoutPage";
import DisplayPage from "./pages/DisplayPage";
import SettingsPage from "./pages/SettingsPage";
import PlannerPage from "./pages/PlannerPage";
import MemoryPage from "./pages/MemoryPage";
import NotesPage from "./pages/NotesPage";
import JournalFitPage from "./pages/JournalFitPage";
import CommandPalette, { searchShortcut } from "./components/CommandPalette";
import GlobalModelPicker from "./components/GlobalModelPicker";
import WorkspacePage from "./pages/WorkspacePage";
import DashboardPage from "./pages/DashboardPage";
import UploadPage from "./pages/UploadPage";
import { allowNavigation } from "./lib/navigationGuard";
import WorkspaceSidebar from "./components/WorkspaceSidebar";
const PaperReaderPage = lazy(() => import("./pages/PaperReaderPage"));
const PaperReviewPage = lazy(() => import("./pages/PaperReviewPage"));

const currentLocation = () => window.location.pathname + window.location.search;

export default function App() {
  const [location, setLocation] = useState(currentLocation);
  const [searchOpen, setSearchOpen] = useState(false);
  const [pageVersion, setPageVersion] = useState(0);
  const [toolsOpen, setToolsOpen] = useState(false);
  const [compact, setCompact] = useState(() => window.matchMedia("(max-width: 767px)").matches);
  const toolsTrigger = useRef<HTMLButtonElement>(null);
  const activeLocation = useRef(location);
  activeLocation.current = location;
  const previous = useRef("/");
  useEffect(() => {
    const pop = () => {
      setSearchOpen(false);
      if (!allowNavigation()) { window.history.pushState(null, "", activeLocation.current); return; }
      setToolsOpen(false);
      setLocation(currentLocation());
    };
    window.addEventListener("popstate", pop);
    return () => window.removeEventListener("popstate", pop);
  }, []);
  useEffect(() => {
    const media = window.matchMedia("(max-width: 767px)");
    const changed = () => { setCompact(media.matches); setToolsOpen(false); };
    media.addEventListener("change", changed);
    return () => media.removeEventListener("change", changed);
  }, []);
  const route = resolveRoute(location);
  const searchEnabled = !window.__LABUI__?.setup && route.page !== "display";
  useEffect(() => {
    if (!searchEnabled) return;
    function shortcut(e: KeyboardEvent) {
      if (e.isComposing || e.altKey || e.shiftKey || !(e.metaKey || e.ctrlKey) || e.key.toLowerCase() !== "k") return;
      if (document.querySelector('#app-content [aria-modal="true"]')) return;
      e.preventDefault();
      e.stopPropagation();
      if (!e.repeat) setSearchOpen(open => !open);
    }
    window.addEventListener("keydown", shortcut, true);
    return () => window.removeEventListener("keydown", shortcut, true);
  }, [searchEnabled]);
  function openSearch() { setSearchOpen(true); }
  function navigate(href: string, fromSearch = false) {
    if (!allowNavigation()) return;
    setToolsOpen(false);
    if (route.page !== "display") previous.current = location;
    // A planner editor or writing section may have changed inside this route.
    // Reopen the requested record even if the original route was identical.
    if (fromSearch && location === href.split("#")[0]) setPageVersion(v => v + 1);
    if (currentLocation() + window.location.hash !== href) window.history.pushState(null, "", href);
    setLocation(currentLocation());
  }
  function follow(event: MouseEvent<HTMLAnchorElement>, href: string) {
    if (event.button || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    event.preventDefault();
    navigate(href);
  }

  if (window.__LABUI__?.setup) return <SetupPage />;
  if (route.page === "display") return <DisplayPage onExit={() => navigate(previous.current)} />;

  const pages = {
    chat: <ChatPage follow={follow} />, search: <SearchPage follow={follow} />, library: <LibraryPage follow={follow} />, graph: <GraphPage follow={follow} />,
    writing: <Suspense fallback={<p role="status" className="p-6">Loading writing projects…</p>}><WritingPage follow={follow} /></Suspense>, equipment: <EquipmentPage navigate={navigate} />, submissions: <SubmissionsPage />,
    evidence: <EvidencePage follow={follow} navigate={navigate} />,
    manuscripts: <ManuscriptsPage follow={follow} navigate={navigate} />,
    style: <Suspense fallback={<p role="status" className="p-6">Loading writing style…</p>}><StylePage follow={follow} /></Suspense>,
    memory: <MemoryPage follow={follow} />,
    scout: <ScoutPage />, plan: <PlannerPage />, notes: <NotesPage />, fit: <JournalFitPage />,
    settings: <SettingsPage />,
    dashboard: <DashboardPage follow={follow} openSearch={openSearch} />,
    upload: <UploadPage follow={follow} />,
    reader: <Suspense fallback={<p className="p-6" role="status">Loading paper reader…</p>}><PaperReaderPage follow={follow} /></Suspense>,
    review: <Suspense fallback={<p className="p-6" role="status">Loading paper review…</p>}><PaperReviewPage follow={follow} /></Suspense>,
    missing: <div className="mx-auto max-w-3xl p-6"><h1 className="text-3xl">Page not found</h1>
      <p className="my-4 text-sm">Check the link or choose a workspace above.</p>
      <a className="settings-button inline-block" href="/" onClick={(e) => follow(e, "/")}>Back to dashboard</a></div>,
    overview: <WorkspacePage workspace={route.workspace} follow={follow} />,
  };
  const hasTools = route.page !== "settings" && route.page !== "missing";
  const dashboard = route.page === "dashboard";
  const drawerOpen = hasTools && compact && toolsOpen;
  function closeTools() {
    setToolsOpen(false);
    requestAnimationFrame(() => toolsTrigger.current?.focus());
  }
  return <div className="flex h-screen flex-col overflow-hidden">
    {searchOpen && <CommandPalette workspace={route.workspace} navigate={href => navigate(href, true)}
      close={() => setSearchOpen(false)} />}
    <a href="#app-content" className="sr-only focus:not-sr-only focus:absolute focus:z-50 focus:bg-white focus:p-3">Skip to content</a>
    <header className="bench-header module-bar shrink-0" inert={drawerOpen || undefined}>
        {hasTools && compact && <button ref={toolsTrigger} type="button" className="bench-tools-toggle"
          aria-label={`Open ${dashboard ? "Dashboard" : route.workspace} navigation`} aria-expanded={toolsOpen} aria-controls="workspace-tools"
          onClick={() => setToolsOpen(true)}><ModuleIcon name="Open sidebar" />Tools</button>}
        <nav aria-label="Workspaces" className="bench-workspaces module-tabs">
          <a href="/" onClick={e => follow(e, "/")} aria-current={dashboard ? "page" : undefined}>Dashboard</a>
          {WORKSPACES.map((workspace) => {
            const href = NAV[workspace][0].href;
            return <a key={workspace} href={href} onClick={(e) => follow(e, href)}
              aria-current={hasTools && !dashboard && route.workspace === workspace ? "true" : undefined}>
              {workspace}
            </a>;
          })}
        </nav>
        {(!hasTools || compact) && <GlobalModelPicker />}
        <button className="module-search" aria-label="Global search" aria-haspopup="dialog"
          aria-keyshortcuts="Control+k Meta+k" title={`Search everything (${searchShortcut})`} onClick={openSearch}>
          <ModuleIcon name="Search" /><span>Search everything…</span><kbd>{searchShortcut}</kbd>
        </button>
        <a href="/display" onClick={e => follow(e, "/display")} className="module-action" title="Lab display">
          <ModuleIcon name="/display" size={18} /><span className="sr-only">Lab display ↗</span>
        </a>
        <button type="button" className="module-action" title="Toggle light/dark" aria-label="Toggle light/dark"
          onClick={() => setAppearance({ mode: document.documentElement.classList.contains("dark") ? "light" : "dark" })}>
          <ModuleIcon name="Dark mode" size={18} />
        </button>
        <a href="/settings" onClick={e => follow(e, "/settings")} className="module-action" title="Settings"
          aria-current={route.page === "settings" ? "page" : undefined}>
          <ModuleIcon name="/settings" size={18} /><span className="sr-only">Settings</span>
        </a>
    </header>
    <div className="bench-body flex min-h-0 min-w-0 flex-1">
      {hasTools && <WorkspaceSidebar workspace={dashboard ? "Dashboard" : route.workspace} activeLabel={route.label} compact={compact}
        status={<><GlobalModelPicker /><EngineStatus /></>}
        open={toolsOpen} follow={follow} onClose={closeTools} />}
      <main id="app-content" tabIndex={-1} key={pageVersion + ":" + location} inert={drawerOpen || undefined} className="min-h-0 min-w-0 flex-1 overflow-hidden outline-none">
        {pages[route.page]}
      </main>
    </div>
  </div>;
}

function EngineStatus() {
  const ready = useQuery({ queryKey: ["ready"], queryFn: () => api<ReadyResponse>("/ready"), refetchInterval: 5000 });
  const ok = !ready.isError && ready.data?.status === "ok";
  const label = ok ? "Engine ready" : ready.isError ? "Engine unreachable" : ready.data ? "Engine degraded" : "Connecting…";
  return <div className="bench-engine" role="status"
    title={`${label}${ready.data?.papers != null ? ` · ${ready.data.papers} papers` : ""}`}>
    <span className={`h-1.5 w-1.5 rounded-full ${ok ? "bg-emerald-600" : ready.isError ? "bg-red-500" : "bg-amber-500"}`} />
    <span>{label}</span>
    {ready.data?.papers != null && <span className="ml-auto">{ready.data.papers} papers</span>}
  </div>;
}
