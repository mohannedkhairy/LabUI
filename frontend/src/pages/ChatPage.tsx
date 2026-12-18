// M1 Chat: streaming answers over SSE (POST /api/rag/query), inline [n]
// citations wired to the sources panel, agent/model pickers, example prompts,
// and persisted sessions. SSE is manual state; GET data uses TanStack Query.
import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type KeyboardEvent,
} from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  api,
  fetchAgents,
  fetchModels,
  fetchSamplePapers,
  fetchSession,
  fetchSessions,
} from "../api";
import { attachmentContext, readAttachment, type Attachment } from "../lib/chatAttachments";
import { streamQuery } from "../chat/sse";
import type {
  AgentConfig,
  SessionTurn,
  SourceCard,
  WebResult,
} from "../types";
import { formatTime, truncate } from "../lib/format";
import Markdown from "../components/Markdown";
import SourcePanel, { type SourceTab } from "../components/SourcePanel";
import type { FollowLink } from "./DashboardPage";
import { ErrorNote, Spinner } from "../components/ui";
import { setGenerationModel, useGenerationModel } from "../modelPreference";
import { SaveAnswer } from "./MemoryPage";
import { openProject, type Project } from "../../../submission_strategy/jfr/web/static/project-assistant.js";
import "../../../submission_strategy/jfr/web/static/project-assistant.css";
import { useDraftGuard } from "../lib/navigationGuard";

interface ChatMessage {
  id: string;
  role: "user" | "assistant";
  text: string;
  streaming?: boolean;
  complete?: boolean;
  sources?: SourceCard[];
  web?: WebResult[];
  citationsOk?: boolean | null;
  error?: string;
  agentId?: string;
}

const FALLBACK_AGENT: AgentConfig = {
  name: "Academic Chat",
  category: "Exploration",
  icon: "💬",
  description: "Ask anything about your papers",
  placeholder: "Ask a question about your research papers… (Enter to send)",
  top_k: 8,
  examples: [],
};

let idCounter = 0;
const nextId = () => `m${Date.now().toString(36)}-${++idCounter}`;

function turnToMessage(t: SessionTurn): ChatMessage {
  return t.role === "user"
    ? { id: t.turn_id, role: "user", text: t.content }
    : {
        id: t.turn_id,
        role: "assistant",
        text: t.content,
        streaming: false,
        sources: t.sources ?? [],
        web: t.web ?? [],
        citationsOk: null,
        complete: true,
        agentId: t.agent_id ?? undefined,
      };
}

export default function ChatPage({ follow }: { follow: FollowLink }) {
  const [params] = useState(() => new URLSearchParams(window.location.search));
  const [scoped, setScoped] = useState(params.has("graph_node") || params.has("paper_id"));
  const [useWebSearch, setUseWebSearch] = useState(!scoped);
  const scope = useQuery({
    queryKey: ["chat-graph-scope", params.toString()],
    enabled: scoped,
    retry: false,
    gcTime: 0,
    staleTime: Infinity,
    queryFn: async () => {
      let ids = [...new Set(params.getAll("paper_id"))].slice(0, 80);
      if (params.has("graph_node")) {
        const filters = new URLSearchParams({ id: params.get("graph_node")! });
        for (const key of ["q", "year_from", "year_to"]) {
          const value = params.get(`graph_${key}`);
          if (value) filters.set(key, value);
        }
        ids = (await api<{ paper_ids: string[] }>(`/rag/knowledge/node?${filters}`)).paper_ids;
      }
      if (!ids?.length || ids.some(id => !id.trim())) throw new Error("No papers match this graph scope.");
      return ids;
    },
  });
  const scopeBlocked = scoped && (!scope.data?.length || scope.isError);
  const queryClient = useQueryClient();
  const ready = useQuery({ queryKey:["ready"], queryFn:() => api<{allow_writes:boolean}>("/ready") });

  const [project, setProject] = useState<Project | null>(() => {
    const key = params.get("project");
    return key && !scoped && !params.has("session") ? {key} : null;
  });
  const [messages, setMessages] = useState<ChatMessage[]>([]);
  const [useHistory, setUseHistory] = useState(true);
  const [sessionId, setSessionId] = useState<string | null>(null);
  const [activeSessionId, setActiveSessionId] = useState<string | null>(null);
  const [agentId, setAgentId] = useState(() => {
    const requested = params.get("agent") ?? "";
    return ["writing", "evidence", "gaps", "matrix"].includes(requested) ? requested : "chat";
  });
  const [shareStyle,setShareStyle] = useState("");
  const preview = useQuery({
    queryKey:["style","preview"], enabled:false, retry:false, gcTime:0,
    queryFn:()=>api<{text:string; revision:string}>("/rag/style/phrasebank/context"),
  });
  const seed = params.has("session") ? "" : params.get("q") ?? "";
  const [draft, setDraft] = useState(seed);
  const [untouchedSeed, setUntouchedSeed] = useState(seed);
  const [sending, setSending] = useState(false);
  const [panelId, setPanelId] = useState<string | null>(null);
  const [tab, setTab] = useState<SourceTab>("sources");
  const [highlight, setHighlight] = useState<number[]>([]);
  const [loadingSession, setLoadingSession] = useState(false);
  const [sessionError, setSessionError] = useState<string | null>(null);
  const [attachments, setAttachments] = useState<Attachment[]>([]);
  const [attaching, setAttaching] = useState(false);
  const [attachmentError, setAttachmentError] = useState("");
  const dirty = (!!draft.trim() && draft !== untouchedSeed) || attachments.length > 0;
  async function attach(files: File[]) {
    if (scoped || sending || loadingSession || attaching || !files.length) return;
    setAttachmentError("");
    setAttaching(true);
    try {
      const pending: Attachment[] = [];
      for (const file of files) pending.push(await readAttachment(file));
      setAttachments(current => [...current, ...pending]);
    } catch (e) {
      setAttachmentError("No files from this selection added. " + (e as Error).message);
    } finally { setAttaching(false); }
  }
  useDraftGuard(dirty || sending, attaching, sending ? "Stop this answer and leave Chat?" : "Discard the unsent question and any attached files?");

  const abortRef = useRef<AbortController | null>(null);
  const threadRef = useRef<HTMLDivElement>(null);
  const stickRef = useRef(true);
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const initialSession = useRef(new URLSearchParams(window.location.search).get("session"));

  const agents = useQuery({
    queryKey: ["rag-agents"],
    queryFn: fetchAgents,
    staleTime: Infinity,
  });
  const models = useQuery({
    queryKey: ["rag-models"],
    queryFn: fetchModels,
    staleTime: 5 * 60_000,
  });
  const genModel = useGenerationModel(models.data?.selection_scope);
  const sample = useQuery({
    queryKey: ["rag-sample-papers"],
    queryFn: () => fetchSamplePapers(4),
    enabled: !project && !scoped,
    staleTime: Infinity,
  });
  const sessions = useQuery({
    queryKey: ["rag-sessions"],
    queryFn: fetchSessions,
  });

  const agent = agents.data?.[agentId] ?? FALLBACK_AGENT;

  const patchMessage = useCallback(
    (
      id: string,
      patch: Partial<ChatMessage> | ((m: ChatMessage) => Partial<ChatMessage>),
    ) => {
      setMessages((ms) =>
        ms.map((m) =>
          m.id === id
            ? { ...m, ...(typeof patch === "function" ? patch(m) : patch) }
            : m,
        ),
      );
    },
    [],
  );

  // Abort any in-flight stream when the page unmounts.
  useEffect(() => () => abortRef.current?.abort(), []);

  // Keep the thread pinned to the bottom while streaming (unless scrolled up).
  useEffect(() => {
    const el = threadRef.current;
    if (el && stickRef.current) el.scrollTop = el.scrollHeight;
  }, [messages]);

  // Citation click → highlight + scroll the matching source card.
  useEffect(() => {
    if (!highlight.length) return;
    const el = document.getElementById(`labui-source-${highlight[0]}`);
    el?.scrollIntoView({ behavior: "smooth", block: "center" });
    const t = setTimeout(() => setHighlight([]), 2500);
    return () => clearTimeout(t);
  }, [highlight, panelId]);

  const hasHistory = !!sessionId && messages.some(m => m.role === "assistant" && m.complete);
  const send = async (raw: string) => {
    const text = raw.trim() || (attachments.length ? "Please analyse the attached content." : "");
    if (!text || sending || loadingSession || scopeBlocked || attaching) return;
    let reviewed;
    const chosenModel = genModel || (project ? models.data?.default : undefined);
    if (project) {
      if (scoped || attachments.length || !ready.data?.allow_writes || !models.data?.selection_scope) return;
      const choice = await openProject({token:window.__LABUI__?.token, current:project, locked:true,
        question:text, model:[models.data.provider_label, chosenModel || "default model"].filter(Boolean).join(" · ")});
      if (!choice?.parts || !choice.revision) return;
      reviewed = {key:choice.key,parts:choice.parts,revision:choice.revision,section:choice.section};
      setProject(choice);
    }
    const style = agentId==="writing" && !project && !scoped && shareStyle ? shareStyle : undefined;
    if (style && (preview.data?.revision!==style || !models.data?.selection_scope)) return;
    if (style && models.data?.cloud && !window.confirm(
      "Share the reviewed writing samples with " + models.data.provider_label + " using " +
      (genModel || models.data.default) + " for this question?")) return;
    if (attachments.length && (scoped || !models.data?.selection_scope)) return;
    if (attachments.length && models.data?.cloud && !window.confirm(
      "Send extracted text from " + attachments.length + " document(s) to " + models.data.provider_label +
      " using " + (genModel || models.data.default) + " for this question?")) return;
    const includeHistory = !project && !scoped && hasHistory && useHistory;
    if (includeHistory && models.data?.cloud && !window.confirm(
      "Share up to four earlier questions, answers and their source IDs and titles with " +
      models.data.provider_label + " for this follow-up? Uncheck conversation history to send only the current question and context.")) return;
    setShareStyle("");
    const asstId = nextId();
    const assistant: ChatMessage = {
      id: asstId,
      role: "assistant",
      text: "",
      streaming: true,
      sources: [],
      web: [],
      citationsOk: null,
      agentId,
    };
    setMessages((ms) => [...ms, { id: nextId(), role: "user", text: [text,...attachments.map(a => "📄 " + a.filename)].join("\n") }, assistant]);
    setPanelId(asstId);
    setTab("sources");
    setHighlight([]);
    setDraft("");
    setUntouchedSeed("");
    setSending(true);
    stickRef.current = true;

    const controller = new AbortController();
    abortRef.current = controller;
    try {
      await streamQuery(
        {
          query: text,
          project: reviewed,
          doc_context: attachmentContext(attachments, scoped),
          style_revision: style,
          agent: agentId,
          session_id: sessionId ?? undefined,
          include_history: includeHistory,
          gen_model: chosenModel || undefined,
          gen_provider: models.data?.provider,
          gen_scope: models.data?.selection_scope,
          web_search: !project && !scoped && useWebSearch,
          library_only: scoped,
          selected_paper_ids: scoped ? scope.data : undefined,
        },
        {
          onSession: (e) => { setSessionId(e.session_id); setActiveSessionId(e.session_id); },
          onPapers: (e) => patchMessage(asstId, { sources: e.papers }),
          onWebResults: (web) => patchMessage(asstId, { web }),
          onToken: (t) => patchMessage(asstId, (m) => ({ text: m.text + t })),
          onDone: (e) => {
            setAttachments([]); setAttachmentError("");
            // Final cleaned answer (incl. References) replaces streamed text.
            patchMessage(asstId, {
              text: e.answer,
              streaming: false,
              citationsOk: e.citations_ok,
              complete: true,
            });
            void queryClient.invalidateQueries({ queryKey: ["rag-sessions"] });
            void queryClient.invalidateQueries({ queryKey: ["rag-session"] });
          },
          onError: (message) => {
            patchMessage(asstId, { streaming: false, error: message });
            setDraft((current) => current || text);
          },
        },
        controller.signal,
      );
      patchMessage(asstId, (m) => (m.streaming ? { streaming: false } : {}));
    } catch (e) {
      if (controller.signal.aborted) {
        setDraft(current => current || text);
        patchMessage(asstId, (m) => ({
          streaming: false,
          text: m.text || "(stopped)",
          error: m.text ? "Stopped. This answer is incomplete." : undefined,
        }));
      } else {
        setDraft((current) => current || text);
        patchMessage(asstId, {
          streaming: false,
          error: e instanceof Error ? e.message : String(e),
        });
      }
    } finally {
      setSending(false);
      abortRef.current = null;
    }
  };

  const stop = () => abortRef.current?.abort();

  const newChat = () => {
    if (sending || loadingSession || attaching) return;
    if (dirty && !window.confirm("Discard the unsent question and any attached files?")) return;
    setAttachments([]); setAttachmentError("");
    setShareStyle("");
    setUseHistory(true);
    setMessages([]);
    setProject(null);
    setSessionId(null);
    setActiveSessionId(null);
    setPanelId(null);
    setHighlight([]);
    setSessionError(null);
    setDraft("");
    textareaRef.current?.focus();
  };

  const loadSession = async (id: string) => {
    if (sending || loadingSession || attaching) return;
    if (dirty && !window.confirm("Discard this draft and its attachments to open another conversation?")) return;
    setLoadingSession(true);
    setSessionError(null);
    try {
      const s = await queryClient.fetchQuery({
        queryKey: ["rag-session", id],
        queryFn: () => fetchSession(id),
        staleTime: 30_000,
      });
      setAttachments([]); setAttachmentError(""); setDraft(""); setUntouchedSeed("");
      setShareStyle("");
      setUseHistory(true);
      setProject(s.project_key ? {key:s.project_key} : null);
      if (s.project_key) setScoped(false);
      setMessages(s.turns.map(turnToMessage));
      setSessionId(s.session_id);
      setActiveSessionId(s.session_id);
      if (s.agent_id) setAgentId(s.agent_id);
      const lastAssistant = [...s.turns]
        .reverse()
        .find((t) => t.role === "assistant");
      setPanelId(lastAssistant?.turn_id ?? null);
      setTab("sources");
      setHighlight([]);
      stickRef.current = true;
    } catch (e) {
      setSessionError(e instanceof Error ? e.message : String(e));
    } finally {
      setLoadingSession(false);
    }
  };

  const handleCite = (messageId: string, ns: number[]) => {
    setPanelId(messageId);
    setTab("sources");
    setHighlight(ns);
  };

  useEffect(() => {
    const id = initialSession.current;
    if (id) { initialSession.current = null; void loadSession(id); }
  }, []);

  const fillDraft = (text: string) => {
    if (draft.trim() && dirty && !window.confirm("Replace the unsent question?")) return;
    setDraft(text);
    textareaRef.current?.focus();
  };

  const onComposerKey = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
      e.preventDefault();
      void send(draft);
    }
  };

  const lastAssistant = [...messages]
    .reverse()
    .find((m) => m.role === "assistant");
  const panelMsg =
    messages.find((m) => m.id === panelId && m.role === "assistant") ??
    lastAssistant;

  const selectClass =
    "rounded-lg border border-neutral-300 bg-white px-2 py-1.5 text-xs outline-none transition focus:border-blue-500 dark:border-neutral-700 dark:bg-neutral-900";

  return (
    <div className="flex h-full min-h-0">
      {/* Sessions sidebar */}
      <div className="hidden w-56 shrink-0 flex-col border-r border-neutral-200 md:flex dark:border-neutral-800">
        <div className="shrink-0 border-b border-neutral-200 p-3 dark:border-neutral-800">
          <button
            type="button"
            onClick={newChat}
            disabled={sending || loadingSession}
            className="w-full rounded-lg bg-blue-600 px-3 py-2 text-sm font-medium text-white transition hover:bg-blue-700 disabled:cursor-not-allowed disabled:opacity-50"
          >
            + New chat
          </button>
        </div>
        <div className="min-h-0 flex-1 space-y-1 overflow-y-auto p-2">
          {sessions.isPending ? (
            <Spinner label="Sessions…" />
          ) : sessions.isError ? (
            <p className="p-2 text-xs text-red-600 dark:text-red-400">
              Sessions unavailable — is the engine running?
            </p>
          ) : sessions.data && sessions.data.length > 0 ? (
            sessions.data.map((s) => (
              <button
                key={s.session_id}
                type="button"
                aria-current={s.session_id === activeSessionId ? "true" : undefined}
                onClick={() => void loadSession(s.session_id)}
                className={`block w-full rounded-lg px-3 py-2 text-left transition ${
                  s.session_id === activeSessionId
                    ? "bg-neutral-200 dark:bg-neutral-800"
                    : "hover:bg-neutral-100 dark:hover:bg-neutral-900"
                }`}
              >
                <p className="truncate text-sm font-medium" title={s.title}>
                  {s.title || "Untitled"}
                </p>
                <p className="mt-0.5 text-xs text-neutral-500">
                  {formatTime(s.updated_at)} · {s.turn_count} turn
                  {s.turn_count === 1 ? "" : "s"}
                </p>
              </button>
            ))
          ) : (
            <p className="p-2 text-xs text-neutral-400">
              No saved conversations yet.
            </p>
          )}
        </div>
      </div>

      {/* Thread + composer */}
      <div className="flex min-w-0 flex-1 flex-col">
        <div
          ref={threadRef}
          onScroll={() => {
            const el = threadRef.current;
            if (el)
              stickRef.current =
                el.scrollHeight - el.scrollTop - el.clientHeight < 80;
          }}
          className="min-h-0 flex-1 space-y-4 overflow-y-auto px-6 py-4"
        >
          {loadingSession ? (
            <Spinner label="Loading conversation…" />
          ) : sessionError ? (
            <ErrorNote message={sessionError} />
          ) : messages.length === 0 && project ? (
            <div className="mx-auto max-w-xl py-10 text-center">
              <h3 className="text-xl font-semibold break-words">{project.title || "Project assistant"}</h3>
              <p className="mt-2 text-sm">Ask about your hypothesis, results or draft. Review the selected sources before sending.</p>
              <p className="mt-2 text-xs text-neutral-500">Web search and global memory are off.</p>
            </div>
          ) : messages.length === 0 ? (
            <div className="mx-auto max-w-2xl py-10 text-center">
              <div className="text-4xl">{agent.icon}</div>
              <h3 className="mt-3 text-xl font-semibold">{agent.name}</h3>
              <p className="mt-1 text-sm text-neutral-500">
                {agent.description}
              </p>
              <div className="mt-6 flex flex-wrap justify-center gap-2">
                {agent.examples.map((ex) => (
                  <button
                    key={ex}
                    type="button"
                    onClick={() => fillDraft(ex)}
                    className="rounded-full border border-neutral-300 px-3 py-1.5 text-left text-xs transition hover:border-blue-400 hover:text-blue-600 dark:border-neutral-700 dark:hover:border-blue-600 dark:hover:text-blue-400"
                  >
                    {ex}
                  </button>
                ))}
                {!scoped && (sample.data?.papers ?? []).map((p) => (
                  <button
                    key={p.paper_id}
                    type="button"
                    onClick={() => fillDraft(`Summarize "${p.title}"`)}
                    title={p.title}
                    className="rounded-full border border-neutral-300 px-3 py-1.5 text-xs transition hover:border-blue-400 hover:text-blue-600 dark:border-neutral-700 dark:hover:border-blue-600 dark:hover:text-blue-400"
                  >
                    📄 {truncate(p.title, 60)}
                  </button>
                ))}
              </div>
            </div>
          ) : (
            messages.map((m) =>
              m.role === "user" ? (
                <div key={m.id} className="flex justify-end">
                  <div className="max-w-[85%] whitespace-pre-wrap rounded-xl bg-blue-600 px-4 py-2 text-sm text-white">
                    {m.text}
                  </div>
                </div>
              ) : (
                <div
                  key={m.id}
                  className="rounded-xl border border-neutral-200 bg-white p-4 dark:border-neutral-800 dark:bg-neutral-900"
                >
                  <div className="mb-2 flex items-center gap-2 text-xs text-neutral-500">
                    <span>
                      {agents.data?.[m.agentId ?? agentId]?.icon ?? "💬"}
                    </span>
                    <span className="font-medium">
                      {agents.data?.[m.agentId ?? agentId]?.name ?? "Assistant"}
                    </span>
                    {m.streaming && (
                      <span className="text-blue-600 dark:text-blue-400">
                        streaming…
                      </span>
                    )}
                  </div>
                  {m.text ? (
                    <>
                      <Markdown
                        text={m.text}
                        sourceNumbers={(m.sources ?? []).map(source => source.n)}
                        onCite={(ns) => handleCite(m.id, ns)}
                      />
                      {m.streaming && (
                        <span className="animate-pulse text-blue-600 dark:text-blue-400">
                          ▍
                        </span>
                      )}
                    </>
                  ) : m.streaming ? (
                    <Spinner label={project ? "Preparing a project answer…" : "Searching your library…"} />
                  ) : null}
                  {ready.data?.allow_writes && m.complete && m.text && !m.error && sessionId &&
                    <SaveAnswer session={sessionId} text={m.text} follow={follow} />}
                  {m.error && (
                    <div className="mt-2 rounded-lg border border-red-300 bg-red-50 p-2 text-xs text-red-700 dark:border-red-900 dark:bg-red-950 dark:text-red-300">
                      {m.error}
                    </div>
                  )}
                </div>
              ),
            )
          )}
        </div>

        {/* Composer */}
        <div className="max-h-[65%] shrink-0 space-y-2 overflow-y-auto border-t border-neutral-200 p-4 dark:border-neutral-800">
          {!!attachments.length && !models.data?.selection_scope && <p role="status" className="text-xs">Waiting for the generation provider. Refresh the model list to send attachments.</p>}
          {models.data?.cloud && <p className="text-xs" style={{ color: "var(--warn)" }}>{models.data.provider_label}: cloud generation. Your question and retrieved/active document context are sent to this provider; API charges and its data-retention terms apply.</p>}
          {scoped && <div role={scope.isError ? "alert" : "status"} className="text-xs">
            {scope.isError ? `Graph scope unavailable: ${scope.error.message}` : scope.isPending ? "Loading graph scope…" :
              `Graph scope: ${scope.data.length} library ${scope.data.length === 1 ? "paper" : "papers"}. Web, memory and conversation history excluded.`}
            {" "}<button className="underline" disabled={sending} onClick={() => setScoped(false)}>Clear scope</button>
          </div>}
          {!scoped && ready.data?.allow_writes && <div className="flex flex-wrap items-center gap-3 text-xs">
            <button className="max-w-full break-words rounded-lg border border-[var(--line)] px-3 py-1.5 disabled:opacity-60"
              disabled={sending || loadingSession || attaching || !!attachments.length || (!!sessionId && !project)}
              onClick={async () => {
                const choice = await openProject({token:window.__LABUI__?.token, current:project, locked:!!sessionId,
                  answer:lastAssistant?.complete ? lastAssistant.text : undefined});
                if (!choice) return;
                setShareStyle(""); setProject(choice);
                if (choice.starter) fillDraft(choice.starter);
              }}>Project assistant{project ? " · " + (project.title || project.key) : ""}</button>
            {project && <span>Project only · review before sending</span>}
            {project && !sessionId && <button className="underline" disabled={sending} onClick={() => setProject(null)}>Clear project</button>}
            {sessionId && <button disabled={sending || loadingSession} className="underline" onClick={newChat}>New chat to change project</button>}
            {project && !models.data?.selection_scope && <button disabled={models.isFetching} onClick={() => void models.refetch()} className="underline">
              {models.isFetching ? "Loading models…" : "Retry loading models"}
            </button>}
          </div>}
          {project && !ready.isPending && !ready.data?.allow_writes &&
            <p role="alert">Project chat needs a writable library. Open a writable library or start a new chat.</p>}
          {agentId==="writing" && !project && !scoped && <div className="space-y-2 text-xs">
            <div className="flex flex-wrap items-center gap-3">
              <button className="underline" disabled={sending || preview.isFetching} onClick={()=>{
                setShareStyle(""); void preview.refetch();
              }}>{preview.isFetching?"Loading samples…":"Review writing samples"}</button>
              <a className="underline" href="/research/style" onClick={e=>follow(e,"/research/style")}>Manage samples</a>
            </div>
            {preview.error ? <p role="alert">{preview.error.message}</p> : preview.data && <>
              <details open><summary className="cursor-pointer">Newest samples first · up to 12,000 characters</summary>
                <pre className="max-h-36 overflow-auto whitespace-pre-wrap break-words">{preview.data.text}</pre></details>
              <label className="flex items-center gap-2"><input type="checkbox" disabled={sending || preview.isFetching || !models.data?.selection_scope}
                checked={shareStyle===preview.data.revision} onChange={e=>setShareStyle(e.target.checked ? preview.data!.revision : "")}/>
                Include these excerpts in the next message to {models.data?.provider_label || "the selected provider"}</label>
            </>}
          </div>}
          {!scoped && !project && <div className="space-y-1 text-xs">
            <label className="cursor-pointer underline focus-within:outline">
              {attaching ? "Extracting text…" : "Attach PDF or text…"}
              <input type="file" className="sr-only" aria-label="Attach documents" multiple accept=".pdf,.txt,.md,.csv,.tsv,.json"
                disabled={sending || loadingSession || attaching}
                onChange={e => { void attach(Array.from(e.currentTarget.files ?? [])); e.currentTarget.value = ""; }} />
            </label>
            {attachmentError && <p role="alert">{attachmentError}</p>}
            {attachments.length > 0 && <p>Only the first 12,000 characters per file go to the selected model. Files are excluded from the library and web search.</p>}
            {attachments.map((file,i) => <details key={i}>
              <summary className="cursor-pointer break-all">{file.filename} · {Array.from(file.text).length} characters · Preview</summary>
              <pre className="max-h-32 overflow-auto whitespace-pre-wrap break-words">{file.text}</pre>
              <button type="button" className="underline" disabled={sending || attaching}
                onClick={() => setAttachments(files => files.filter((_, j) => j !== i))}>Remove {file.filename}</button>
            </details>)}
          </div>}
          {hasHistory && !project && !scoped && <label className="flex items-center gap-2 text-xs text-neutral-500">
            <input type="checkbox" checked={useHistory} disabled={sending || loadingSession} onChange={e => setUseHistory(e.target.checked)} />
            Include conversation history (up to four recent exchanges)
          </label>}
          {!project && <label className="flex items-center gap-2 text-xs text-neutral-500"><input type="checkbox" aria-label="Include web search" checked={!scoped && useWebSearch} disabled={sending || scoped} onChange={(e) => setUseWebSearch(e.target.checked)} />Include web search (sends the question to search services)</label>}
          <div className="flex flex-wrap items-center gap-2">
            <select
              value={agentId}
              onChange={(e) => {setShareStyle(""); setAgentId(e.target.value);}}
              aria-label="Agent" id="agent-select" autoFocus={window.location.hash === "#agent-select"}
              className={selectClass}
            >
              {agents.data ? (
                Object.entries(agents.data).map(([id, a]) => (
                  <option key={id} value={id}>
                    {a.icon} {a.name}
                  </option>
                ))
              ) : (
                <option value="chat">💬 Academic Chat</option>
              )}
            </select>
            {models.data?.provider_label && <span className="text-xs text-neutral-500" id="chat-provider">{models.data.provider_label}</span>}
            <select
              aria-describedby={models.data?.provider_label ? "chat-provider" : undefined}
              value={genModel}
              onChange={(e) => setGenerationModel(e.target.value, models.data?.selection_scope)}
              aria-label="Generation model"
              title={models.data?.error ?? "Generation model"}
              className={selectClass}
            >
              <option value="">
                Default · {models.data?.default ?? "…"}
              </option>
              {genModel && !models.data?.models.some((model) => model.name === genModel) &&
                <option value={genModel}>{genModel} — unavailable</option>}
              {(models.data?.models ?? []).map((m) => (
                <option key={m.name} value={m.name}>
                  {m.name}
                  {m.parameter_size ? ` · ${m.parameter_size}` : ""}
                  {m.size_gb ? ` · ${m.size_gb} GB` : ""}
                  {m.is_default ? " ★" : ""}
                </option>
              ))}
            </select>
            <a className="ml-auto text-xs underline" href="/research/graph" onClick={e => follow(e, "/research/graph")}>Choose papers on map</a>
          </div>
          <div className="flex items-end gap-2">
            <textarea
              ref={textareaRef}
              disabled={loadingSession || (sending && attachments.length > 0)}
              value={draft}
              onChange={(e) => setDraft(e.target.value)}
              onKeyDown={onComposerKey}
              rows={2}
              placeholder={project ? "Ask a question about this project…" : agent.placeholder}
              className="max-h-40 min-h-[2.75rem] w-full resize-none overflow-y-auto rounded-xl border border-neutral-300 bg-white px-4 py-2.5 text-sm outline-none transition focus:border-blue-500 focus:ring-2 focus:ring-blue-500/30 dark:border-neutral-700 dark:bg-neutral-900"
            />
            {sending ? (
              <button
                type="button"
                onClick={stop}
                className="shrink-0 rounded-xl border border-red-300 px-4 py-2.5 text-sm font-medium text-red-600 transition hover:bg-red-50 dark:border-red-900 dark:text-red-400 dark:hover:bg-red-950"
              >
                Stop
              </button>
            ) : (
              <button
                type="button"
                onClick={() => void send(draft)}
                disabled={(!draft.trim() && !attachments.length) || loadingSession || scopeBlocked || attaching || (!!project && !ready.data?.allow_writes) || ((!!attachments.length || !!project) && !models.data?.selection_scope)}
                className="shrink-0 rounded-xl bg-blue-600 px-4 py-2.5 text-sm font-medium text-white transition hover:bg-blue-700 disabled:cursor-not-allowed disabled:opacity-50"
              >
                {project ? "Review & send" : "Send"}
              </button>
            )}
          </div>
          <p className="text-xs text-neutral-400">
            Enter to {project ? "review" : "send"} · Shift+Enter for a new line
          </p>
        </div>
      </div>

      {/* Sources / web panel */}
      <div className="hidden w-80 shrink-0 border-l border-neutral-200 lg:flex dark:border-neutral-800">
        <SourcePanel
          follow={follow}
          sources={panelMsg?.sources ?? []}
          web={panelMsg?.web ?? []}
          citationsOk={panelMsg?.citationsOk ?? null}
          highlight={highlight}
          tab={tab}
          onTab={setTab}
        />
      </div>
    </div>
  );
}
