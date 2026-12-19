export type Workspace = "Lab" | "Research & AI" | "Writing & Publishing";
export type PageId = "plan" | "equipment" | "chat" | "search" | "library" | "graph" |
  "evidence" | "memory" | "notes" | "scout" | "writing" | "style" | "manuscripts" | "fit" | "submissions" | "display" | "settings" | "dashboard" | "upload" | "reader" | "review" | "overview" | "missing";
export interface NavItem { id: PageId; label: string; href: string }

// Workspace ownership mirrors the web app's workspaces.py. Display and
// Settings belong to the application, not an individual workspace.
export const NAV: Record<Workspace, NavItem[]> = {
  Lab: [
    { id: "overview", label: "Overview", href: "/spaces/lab" },
    { id: "plan", label: "Calendar", href: "/plan?view=month&kind=all" },
    { id: "plan", label: "Tasks", href: "/plan?view=board&kind=task" },
    { id: "plan", label: "Experiments", href: "/plan?view=list&kind=experiment" },
    { id: "equipment", label: "Equipment inventory", href: "/equipment" },
  ],
  "Research & AI": [
    { id: "overview", label: "Overview", href: "/spaces/research" },
    { id: "chat", label: "Chat & agents", href: "/research/chat" },
    { id: "library", label: "Library", href: "/library" },
    { id: "search", label: "Paper search", href: "/research/search" },
    { id: "scout", label: "Publication scout", href: "/research/scout" },
    { id: "review", label: "Paper review", href: "/review" },
    { id: "memory", label: "Research memory", href: "/research/memory" },
    { id: "notes", label: "Notes", href: "/research/notes" },
    { id: "graph", label: "Knowledge graph", href: "/research/graph" },
    { id: "upload", label: "Add papers", href: "/research/upload" },
  ],
  "Writing & Publishing": [
    { id: "overview", label: "Overview", href: "/spaces/writing" },
    { id: "writing", label: "Writing projects", href: "/write" },
    { id: "manuscripts", label: "Manuscripts", href: "/manuscripts" },
    { id: "fit", label: "Journal recommendations", href: "/recommend" },
    { id: "submissions", label: "Submissions", href: "/submissions" },
    { id: "submissions", label: "Published papers", href: "/publications" },
    { id: "submissions", label: "Journals", href: "/journals" },
    { id: "style", label: "Writing style", href: "/research/style" },
  ],
};
export const WORKSPACES = Object.keys(NAV) as Workspace[];

export function resolveRoute(href: string): { page: PageId; workspace: Workspace; label: string } {
  const url = new URL(href, "http://labui.local");
  if (url.pathname === "/" || url.pathname === "/dashboard") return { page: "dashboard", workspace: "Lab", label: "Dashboard" };
  if (url.pathname === "/lab") return { page: "evidence", workspace: "Research & AI", label: "Manuscript evidence" };
  if (url.pathname === "/display") return { page: "display", workspace: "Lab", label: "Lab display" };
  if (url.pathname === "/settings") return { page: "settings", workspace: "Lab", label: "Settings" };
  if (url.pathname === "/research/upload") return { page: "upload", workspace: "Research & AI", label: "Add papers" };
  if (/^\/research\/paper\/[^/]+\/view$/.test(url.pathname)) return { page: "reader", workspace: "Research & AI", label: "Library" };
  if (url.pathname === "/review") return { page: "review", workspace: "Research & AI", label: "Paper review" };
  if (/^\/equipment\/[^/]+$/.test(url.pathname))
    return { page: "equipment", workspace: "Lab", label: "Equipment inventory" };
  if (url.pathname === "/plan") {
    const kind = url.searchParams.get("kind");
    return { page: "plan", workspace: "Lab", label: kind === "task" ? "Tasks" : kind === "experiment" ? "Experiments" : "Calendar" };
  }
  if (/^\/write\/[\w-]+$/.test(url.pathname)) return { page: "writing", workspace: "Writing & Publishing", label: "Writing projects" };
  if (/^\/submissions\/[\w-]+$/.test(url.pathname))
    return { page: "submissions", workspace: "Writing & Publishing", label: "Submissions" };
  if (/^\/manuscripts\/(new|[^/]+\/edit)$/.test(url.pathname))
    return { page: "manuscripts", workspace: "Writing & Publishing", label: "Manuscripts" };
  for (const workspace of WORKSPACES) {
    const item = NAV[workspace].find((i) => url.pathname === i.href.split("?")[0]);
    if (item) return { page: item.id, workspace, label: item.label };
  }
  return { page: "missing", workspace: "Lab", label: "Page not found" };
}
