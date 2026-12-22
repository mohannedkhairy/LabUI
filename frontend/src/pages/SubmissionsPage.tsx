import { useEffect, useMemo, useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, fileUrl, patch, post, upload, type ReadyResponse } from "../api";
import { ErrorNote, Field, Modal, Select, TextArea, TextInput, inputClass } from "../components/labForm";
import { blankDetails, ManuscriptDetails, manuscriptDetails } from "../components/ManuscriptDetails";
import { importJcr } from "../../../submission_strategy/jfr/web/static/jcr-import.js";
import { editJournal } from "../../../submission_strategy/jfr/web/static/journal-editor.js";
import "../../../submission_strategy/jfr/web/static/journal-editor.css";
import type {
  Journal,
  JournalStats,
  Manuscript,
  ReviewerComment,
  SubmissionDetail,
  SubmissionSummary,
  SubmissionTransition,
} from "../types";

export function activeJournal(journal: Journal) {
  try { return JSON.parse(journal.metadata_json || "{}").active !== false; }
  catch { return false; }
}

const STATE_LABELS: Record<string, string> = {
  drafting: "Drafting",
  internal_review: "Internal review",
  awaiting_supervisor_approval: "Supervisor approval",
  submitted: "Submitted",
  under_review: "Peer review",
  revision_requested_minor: "Minor revisions requested",
  revision_requested_major: "Major revisions requested",
  revising: "Revising",
  resubmitted: "Revision submitted",
  accepted: "Accepted",
  proofs: "Proofs & production",
  published: "Published",
  rejected_desk: "Desk rejection",
  rejected_post_review: "Rejected after review",
  withdrawn: "Withdrawn",
};

const VALID_TRANSITIONS: Record<string, string[]> = {
  drafting: ["internal_review", "withdrawn"],
  internal_review: ["awaiting_supervisor_approval", "drafting", "withdrawn"],
  awaiting_supervisor_approval: ["submitted", "internal_review", "withdrawn"],
  submitted: ["under_review", "rejected_desk", "withdrawn"],
  under_review: ["revision_requested_minor", "revision_requested_major", "accepted", "rejected_post_review", "withdrawn"],
  revision_requested_minor: ["revising", "withdrawn"],
  revision_requested_major: ["revising", "withdrawn"],
  revising: ["resubmitted", "withdrawn"],
  resubmitted: ["under_review", "accepted", "rejected_post_review", "withdrawn"],
  accepted: ["proofs", "published"],
  proofs: ["published"],
  published: [],
  rejected_desk: [],
  rejected_post_review: [],
  withdrawn: [],
};

const INITIAL_STATES: Record<string, string> = {
  drafting: "Drafting",
  internal_review: "Internal review",
  awaiting_supervisor_approval: "Supervisor approval",
  submitted: "Submitted",
  under_review: "Peer review",
  accepted: "Accepted",
  proofs: "Proofs & production",
};

const ACTION_LABELS: Record<string, string> = {
  internal_review: "Send for internal review",
  drafting: "Return to drafting",
  awaiting_supervisor_approval: "Request supervisor approval",
  submitted: "Record journal submission",
  under_review: "Record peer review started",
  revision_requested_minor: "Minor revisions requested",
  revision_requested_major: "Major revisions requested",
  revising: "Start revisions",
  resubmitted: "Record revision submitted",
  accepted: "Record acceptance",
  proofs: "Start proofs & production",
  published: "Record publication",
  rejected_desk: "Record desk rejection",
  rejected_post_review: "Record rejection",
  withdrawn: "Withdraw this attempt",
};

function StateChip({ state }: { state: string }) {
  const tone = state.startsWith("rejected") || state === "withdrawn"
    ? "bg-red-100 text-red-700 dark:bg-red-950 dark:text-red-300"
    : state === "published"
      ? "bg-emerald-100 text-emerald-700 dark:bg-emerald-950 dark:text-emerald-300"
      : state === "accepted" || state === "proofs"
        ? "bg-blue-100 text-blue-700 dark:bg-blue-950 dark:text-blue-300"
        : state.startsWith("revision") || state === "revising" || state === "resubmitted"
          ? "bg-amber-100 text-amber-800 dark:bg-amber-950 dark:text-amber-300"
          : "bg-neutral-200 text-neutral-700 dark:bg-neutral-800 dark:text-neutral-300";
  return <span className={`rounded-full px-2 py-0.5 text-xs font-medium ${tone}`}>{STATE_LABELS[state] ?? state}</span>;
}

function today() {
  const d = new Date();
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}

// ── Create submission ───────────────────────────────────────────────────────

const rejectionReasons: Record<string, Record<string, string>> = {
  rejected_desk: {
    scope_mismatch: "Out of scope", novelty: "Insufficient novelty", format: "Submission requirements",
    completeness: "Missing materials", ethics: "Policy or ethics", other: "Other (see notes)",
  },
  rejected_post_review: {
    methods: "Methods or study design", analysis: "Analysis or interpretation", evidence: "Insufficient evidence",
    novelty: "Limited novelty", presentation: "Clarity or presentation", ethics: "Policy or ethics", other: "Other (see notes)",
  },
};

function EventDate({ label, value, onChange, estimated, setEstimated, published = false }: {
  label: string; value: string; onChange: (v: string) => void;
  estimated: boolean; setEstimated: (b: boolean) => void; published?: boolean;
}) {
  const [month, setMonth] = useState(value.length === 7);
  useEffect(() => { if (value) setMonth(value.length === 7); }, [value]);
  return <div className="space-y-1 text-sm">
    <Field label={label}>
      <TextInput type={month ? "month" : "date"} value={value} onChange={e => onChange(e.target.value)} />
    </Field>
    {!published && <div className="flex flex-wrap gap-3 text-xs">
      <label><input type="checkbox" checked={month} onChange={e => {
        setMonth(e.target.checked);
        onChange(e.target.checked ? value.slice(0, 7) : "");
      }} /> Month only</label>
      <label><input type="checkbox" checked={estimated} onChange={e => setEstimated(e.target.checked)} /> Estimated</label>
    </div>}
  </div>;
}

function refreshPublishing(qc: ReturnType<typeof useQueryClient>) {
  for (const key of ["dashboard", "manuscripts", "submissions", "publications"])
    void qc.invalidateQueries({ queryKey: [key] });
  void qc.invalidateQueries({ queryKey: ["workspace", "writing"] });
}

function NewSubmissionModal({
  initialManuscript,
  onClose,
  onCreated,
}: {
  onClose: () => void;
  initialManuscript: string;
  onCreated: (id: string, manuscript: string) => void;
}) {
  const qc = useQueryClient();
  const [manuscriptId, setManuscriptId] = useState(initialManuscript);
  const [journalId, setJournalId] = useState("");
  const [initial, setInitial] = useState("drafting");
  const [occurred, setOccurred] = useState(today());
  const [estimated, setEstimated] = useState(false);
  const [error, setError] = useState("");
  const [newManuscript, setNewManuscript] = useState(false);
  const [msTitle, setMsTitle] = useState("");
  const [msAbstract, setMsAbstract] = useState("");
  const [msClaim, setMsClaim] = useState("");
  const [details, setDetails] = useState(blankDetails);

  const manuscripts = useQuery({ queryKey: ["manuscripts"], queryFn: () => api<Manuscript[]>("/manuscripts"),
    select: rows => rows.filter(m => !m.is_published) });
  const journals = useQuery({ queryKey: ["journals"], queryFn: () => api<Journal[]>("/journals"), select: rows => rows.filter(activeJournal) });

  useEffect(() => {
    if (!manuscriptId && manuscripts.data?.length) setManuscriptId(manuscripts.data[0].id);
  }, [manuscripts.data, manuscriptId]);
  useEffect(() => {
    if (journals.data && !journals.data.some(j => j.id === journalId)) setJournalId(journals.data[0]?.id ?? "");
  }, [journals.data, journalId]);

  const createManuscript = useMutation({
    mutationFn: () =>
      post<{ id: string }>("/manuscripts", {
        title: msTitle,
        abstract: msAbstract,
        principal_claim: msClaim,
        ...manuscriptDetails(details),
      }),
    onSuccess: (m) => {
      setNewManuscript(false);
      setManuscriptId(m.id);
      setMsTitle("");
      setMsAbstract("");
      setMsClaim("");
      setDetails(blankDetails);
      setError("");
      refreshPublishing(qc);
    },
    onError: (e: Error) => setError(e.message),
  });

  const create = useMutation({
    mutationFn: () =>
      post<{ id: string }>("/submissions", {
        manuscript_id: manuscriptId,
        journal_id: journalId,
        initial_state: initial,
        occurred_on: occurred || null,
        date_estimated: estimated,
      }),
    onSuccess: (s) => {
      refreshPublishing(qc);
      onCreated(s.id, manuscriptId);
    },
    onError: (e: Error) => setError(e.message),
  });

  return (
    <Modal title="Start a submission" onClose={onClose}>
      <ErrorNote>{error}</ErrorNote>
      <div className="grid gap-3 sm:grid-cols-2">
        <Field label="Manuscript">
          <select className={inputClass} value={manuscriptId} onChange={(e) => setManuscriptId(e.target.value)}>
            {(manuscripts.data ?? []).map((m) => (
              <option key={m.id} value={m.id}>{m.title || "(untitled)"}</option>
            ))}
            {!manuscripts.data?.length && <option value="">No manuscripts in progress</option>}
            {!!manuscripts.data?.length && !manuscripts.data.some(m => m.id === manuscriptId) &&
              <option value={manuscriptId} disabled>Choose a manuscript in progress</option>}
          </select>
        </Field>
        <Field label="Journal">
          <select className={inputClass} value={journalId} onChange={(e) => setJournalId(e.target.value)}>
            {(journals.data ?? []).map((j) => (
              <option key={j.id} value={j.id}>{j.name}</option>
            ))}
            {!journals.data?.length && <option value="">Add an active journal first</option>}
          </select>
        </Field>
        <Field label="Start at stage">
          <Select value={initial} onChange={setInitial} options={INITIAL_STATES} />
        </Field>
        <EventDate label="Event date" value={occurred} onChange={setOccurred} estimated={estimated} setEstimated={setEstimated} />
      </div>
      {manuscriptId && manuscripts.isSuccess && !manuscripts.data.some(m => m.id === manuscriptId)
        && <p role="alert">Choose an available manuscript before starting.</p>}
      <button disabled={createManuscript.isPending} onClick={() => setNewManuscript((v) => !v)} className="mt-3 text-sm text-blue-600 hover:underline">
        {newManuscript ? "Choose an existing manuscript" : "+ New manuscript record"}
      </button>
      {newManuscript && (
        <fieldset disabled={createManuscript.isPending} className="mt-3 space-y-3 rounded-xl border border-neutral-200 p-3 dark:border-neutral-800">
          <Field label="Title">
            <TextInput value={msTitle} onChange={(e) => setMsTitle(e.target.value)} />
          </Field>
          <Field label="Abstract">
            <TextArea rows={3} value={msAbstract} onChange={(e) => setMsAbstract(e.target.value)} />
          </Field>
          <Field label="Principal claim">
            <TextArea rows={2} value={msClaim} onChange={(e) => setMsClaim(e.target.value)} />
          </Field>
          <ManuscriptDetails form={details} onChange={setDetails} />
          <button
            disabled={createManuscript.isPending || !msTitle.trim()}
            onClick={() => createManuscript.mutate()}
            className="rounded-lg border border-neutral-300 px-3 py-1.5 text-sm disabled:opacity-50 dark:border-neutral-700"
          >
            Create manuscript
          </button>
        </fieldset>
      )}
      <div className="mt-5 flex justify-end gap-2">
        <button onClick={onClose} className="rounded-lg border border-neutral-300 px-3 py-1.5 text-sm dark:border-neutral-700">
          Cancel
        </button>
        <button
          disabled={newManuscript || createManuscript.isPending || create.isPending || !manuscripts.data?.some(m => m.id === manuscriptId) || !journalId}
          onClick={() => create.mutate()}
          className="rounded-lg bg-blue-600 px-4 py-1.5 text-sm font-medium text-white disabled:opacity-50"
        >
          Start submission
        </button>
      </div>
    </Modal>
  );
}

// ── Detail ──────────────────────────────────────────────────────────────────

const pathNote = "A submitted revision can return to peer review or go straight to acceptance. Proofs are optional.";

export function PublicationPath() {
  return <div className="mt-2 max-w-3xl space-y-1 text-sm text-neutral-600 dark:text-neutral-400">
    <p>Draft → Internal review → Supervisor approval → Submitted → Peer review → Revisions → Revision submitted → Accepted → Proofs → Published</p>
    <p>{pathNote}</p>
  </div>;
}

function StageRail({ sub }: { sub: SubmissionDetail }) {
  const rail = useRef<HTMLOListElement>(null);
  useEffect(() => {
    const path = rail.current;
    const current = path?.querySelector('[aria-current="step"]');
    if (!path || !current || path.scrollWidth <= path.clientWidth) return;
    const rect = current.getBoundingClientRect();
    path.scrollLeft += rect.left - path.getBoundingClientRect().left + (rect.width - path.clientWidth) / 2;
  }, [sub.id, sub.current_state]);
  return (
    <ol ref={rail} aria-label="Publication path" tabIndex={0} className="flex items-start gap-2 overflow-x-auto pb-2">
      {sub.workflow.stages.map((stage) => {
        const tone =
          stage.status === "current"
            ? "border-blue-600 bg-blue-600 text-white"
            : stage.status === "complete"
              ? "border-emerald-500 bg-emerald-50 text-emerald-700 dark:bg-emerald-950 dark:text-emerald-300"
              : stage.status === "unrecorded"
                ? "border-dashed border-amber-400 text-amber-700 dark:text-amber-300"
                : "border-neutral-200 text-neutral-400 dark:border-neutral-800";
        return (
          <li key={stage.key} aria-current={stage.status === "current" ? "step" : undefined} className="w-28 shrink-0 text-center">
            <div className={`mx-auto flex h-9 items-center justify-center rounded-full border px-2 text-[11px] leading-tight ${tone}`}>
              {stage.label}
            </div>
            <p className="mt-1 text-[11px] text-neutral-400">
              {stage.date_estimated && "Est. "}{stage.date ?? (stage.status === "current" ? "current" : "")}
            </p>
          </li>
        );
      })}
    </ol>
  );
}

function AttemptIdentifiers({ sub }: { sub: SubmissionDetail }) {
  const qc = useQueryClient();
  const [number, setNumber] = useState(sub.manuscript_number ?? "");
  const [suffix, setSuffix] = useState(sub.revision_suffix ?? "");
  const [error, setError] = useState("");

  useEffect(() => {
    setNumber(sub.manuscript_number ?? "");
    setSuffix(sub.revision_suffix ?? "");
    setError("");
  }, [sub.id, sub.manuscript_number, sub.revision_suffix]);

  const save = useMutation({
    mutationFn: () =>
      patch<SubmissionDetail>(`/submissions/${sub.id}/identifiers`, {
        manuscript_number: number,
        revision_suffix: suffix,
      }),
    onSuccess: () => {
      setError("");
      qc.invalidateQueries({ queryKey: ["submission", sub.id] });
      qc.invalidateQueries({ queryKey: ["submissions"] });
    },
    onError: (e: Error) => setError(e.message),
  });

  return (
    <section className="rounded-xl border border-neutral-200 p-4 dark:border-neutral-800">
      <h2 className="font-medium">Journal identifiers</h2>
      <p className="mt-1 text-sm text-neutral-500">
        Saved with this journal attempt, so each submission keeps its own number and revision suffix.
      </p>
      <ErrorNote>{error}</ErrorNote>
      <div className="mt-3 grid gap-3 sm:grid-cols-2">
        <Field label="Journal manuscript number">
          <TextInput
            value={number}
            maxLength={128}
            placeholder="e.g. JCIS-D-26-01234"
            onChange={(e) => setNumber(e.target.value)}
          />
        </Field>
        <Field label="Revision suffix">
          <TextInput
            value={suffix}
            maxLength={32}
            placeholder="e.g. R1"
            onChange={(e) => setSuffix(e.target.value)}
          />
        </Field>
      </div>
      <button
        onClick={() => save.mutate()}
        disabled={save.isPending}
        className="mt-3 rounded-lg border border-neutral-300 px-3 py-1.5 text-sm disabled:opacity-50 dark:border-neutral-700"
      >
        Save identifiers
      </button>
    </section>
  );
}

function TimelineEditor({ sub }: { sub: SubmissionDetail }) {
  const qc = useQueryClient();
  const [estimates, setEstimates] = useState<Record<number, boolean>>({});
  const [dates, setDates] = useState<Record<number, string>>({});
  const [error, setError] = useState("");
  const [correctionState, setCorrectionState] = useState("");
  const [auditNote, setAuditNote] = useState("");
  const [correctionError, setCorrectionError] = useState("");

  useEffect(() => {
    const next: Record<number, string> = {};
    for (const t of sub.transitions) next[t.id] = t.occurred_on ?? "";
    setDates(next);
    setEstimates(Object.fromEntries(sub.transitions.map(t => [t.id, !!t.date_estimated])));
  }, [sub.id, sub.transitions]);

  const lastTransition = sub.transitions.length ? sub.transitions[sub.transitions.length - 1] : null;
  const correctionStates = useMemo(() => {
    if (!lastTransition || sub.current_state !== lastTransition.to_state || sub.current_state === "published") {
      return [];
    }
    const possible = lastTransition.from_state === null
      ? Object.keys(VALID_TRANSITIONS).filter((state) => state !== "published")
      : (VALID_TRANSITIONS[lastTransition.from_state] ?? []);
    return possible.filter(
      (state) =>
        state !== "published" &&
        state !== lastTransition.to_state &&
        !(state === "resubmitted" && !sub.workflow.can_resubmit),
    );
  }, [lastTransition, sub.current_state, sub.workflow.can_resubmit]);

  useEffect(() => {
    setCorrectionState(correctionStates[0] ?? "");
    setCorrectionError("");
  }, [sub.id, correctionStates]);

  const correct = useMutation({
    mutationFn: () =>
      post<SubmissionDetail>(`/submissions/${sub.id}/correction`, {
        to_state: correctionState,
        audit_note: auditNote,
      }),
    onSuccess: () => {
      setAuditNote("");
      setCorrectionError("");
      qc.invalidateQueries({ queryKey: ["submission", sub.id] });
      qc.invalidateQueries({ queryKey: ["submission-actions", sub.id] });
      refreshPublishing(qc);
    },
    onError: (e: Error) => setCorrectionError(e.message),
  });

  const save = useMutation({
    mutationFn: () =>
      patch<SubmissionDetail>(`/submissions/${sub.id}/timeline`, {
        dates: Object.entries(dates).map(([id, occurred_on]) => ({
          transition_id: Number(id),
          occurred_on: occurred_on || null,
          date_estimated: estimates[Number(id)],
        })),
      }),
    onSuccess: () => {
      setError("");
      qc.invalidateQueries({ queryKey: ["submission", sub.id] });
      qc.invalidateQueries({ queryKey: ["submissions"] });
    },
    onError: (e: Error) => setError(e.message),
  });

  return (
    <section className="rounded-xl border border-neutral-200 p-4 dark:border-neutral-800">
      <h2 id="timeline" tabIndex={-1} className="font-medium">Timeline</h2>
      <p className="mt-1 text-sm text-neutral-500">
        Event dates are the actual dates things happened; the log time is kept separately.
      </p>
      <ErrorNote>{error}</ErrorNote>
      <div className="mt-3 space-y-2">
        {sub.transitions.map((t: SubmissionTransition) => (
          <div key={t.id} className="flex flex-wrap items-center gap-3 text-sm">
            <EventDate label={STATE_LABELS[t.to_state] ?? t.to_state} value={dates[t.id] ?? ""}
              onChange={value => setDates(d => ({...d, [t.id]: value}))}
              estimated={!!estimates[t.id]} setEstimated={flag => setEstimates(d => ({...d, [t.id]: flag}))}
              published={t.to_state === "published"} />
            {t.rejection_reason && <span>{rejectionReasons[t.to_state]?.[t.rejection_reason]}</span>}
            <span className="text-xs text-neutral-400">logged {t.transitioned_at.slice(0, 10)}</span>
          </div>
        ))}
      </div>
      <button
        onClick={() => save.mutate()}
        disabled={save.isPending}
        className="mt-3 rounded-lg border border-neutral-300 px-3 py-1.5 text-sm disabled:opacity-50 dark:border-neutral-700"
      >
        Save timeline dates
      </button>
      {!!sub.corrections?.length && (
        <div className="mt-4 rounded-lg bg-amber-50 p-3 text-sm text-amber-900 dark:bg-amber-950 dark:text-amber-200">
          {sub.corrections.map((c) => (
            <p key={c.id} className="mt-1 first:mt-0">
              <strong>Correction {c.corrected_at.slice(0, 10)}:</strong>{" "}
              {STATE_LABELS[c.previous_to_state] ?? c.previous_to_state} →{" "}
              {STATE_LABELS[c.corrected_to_state] ?? c.corrected_to_state}. Audit note: {c.audit_note}
            </p>
          ))}
        </div>
      )}
      {!!correctionStates.length && (
        <details className="mt-4 rounded-lg border border-neutral-200 p-3 dark:border-neutral-800">
          <summary className="cursor-pointer text-sm font-medium">Correct the last transition</summary>
          <p className="mt-1 text-xs text-neutral-500">
            Use this only to fix a mistaken stage. The original change and your audit note remain in the timeline history.
          </p>
          <ErrorNote>{correctionError}</ErrorNote>
          <div className="mt-3 grid gap-3 sm:grid-cols-2">
            <Field label="Corrected stage">
              <select
                className={inputClass}
                value={correctionState}
                onChange={(e) => setCorrectionState(e.target.value)}
              >
                {correctionStates.map((state) => (
                  <option key={state} value={state}>
                    {STATE_LABELS[state] ?? state}
                  </option>
                ))}
              </select>
            </Field>
            <Field label="Audit note">
              <TextArea
                rows={2}
                value={auditNote}
                placeholder="Why is this correction needed?"
                onChange={(e) => setAuditNote(e.target.value)}
              />
            </Field>
          </div>
          <button
            disabled={!correctionState || !auditNote.trim() || correct.isPending}
            onClick={() => correct.mutate()}
            className="mt-3 rounded-lg bg-blue-600 px-3 py-1.5 text-sm font-medium text-white disabled:opacity-50"
          >
            Save correction
          </button>
        </details>
      )}
    </section>
  );
}

function CommentRow({
  comment,
  onSave,
}: {
  comment: ReviewerComment;
  onSave: (body: Record<string, unknown>) => void;
}) {
  const [response, setResponse] = useState(comment.response_text ?? "");
  const [addressed, setAddressed] = useState(!!comment.is_addressed);
  return (
    <article className="rounded-lg border border-neutral-200 p-3 dark:border-neutral-800">
      <p className="text-xs text-neutral-500">
        Reviewer {comment.reviewer_number} · {comment.received_at.slice(0, 10)}
      </p>
      <p className="mt-1 whitespace-pre-wrap text-sm">{comment.comment_text}</p>
      <TextArea
        rows={2}
        className="mt-2"
        placeholder="Response / change made"
        value={response}
        onChange={(e) => setResponse(e.target.value)}
      />
      <div className="mt-2 flex items-center gap-3">
        <label className="flex items-center gap-1.5 text-sm">
          <input type="checkbox" checked={addressed} onChange={(e) => setAddressed(e.target.checked)} />
          Addressed
        </label>
        <button
          onClick={() => onSave({ response_text: response, is_addressed: addressed })}
          className="rounded-lg border border-neutral-300 px-2.5 py-1 text-xs dark:border-neutral-700"
        >
          Save response
        </button>
      </div>
    </article>
  );
}

function ReviewRounds({ sub }: { sub: SubmissionDetail }) {
  const qc = useQueryClient();
  const [error, setError] = useState("");
  const [round, setRound] = useState(String(sub.workflow.round));
  const [reviewer, setReviewer] = useState("1");
  const [text, setText] = useState("");
  const invalidate = () => {
    qc.invalidateQueries({ queryKey: ["submission", sub.id] });
    qc.invalidateQueries({ queryKey: ["submissions"] });
  };

  useEffect(() => setRound(String(sub.workflow.round)), [sub.workflow.round]);

  const add = useMutation({
    mutationFn: () =>
      post(`/submissions/${sub.id}/comments`, {
        review_round: Number(round),
        reviewer_number: Number(reviewer),
        comment_text: text,
      }),
    onSuccess: () => {
      setText("");
      setError("");
      invalidate();
    },
    onError: (e: Error) => setError(e.message),
  });

  const edit = useMutation({
    mutationFn: (payload: { id: number; body: Record<string, unknown> }) =>
      patch(`/submissions/${sub.id}/comments/${payload.id}`, payload.body),
    onSuccess: () => {
      setError("");
      invalidate();
    },
    onError: (e: Error) => setError(e.message),
  });

  return (
    <section className="rounded-xl border border-neutral-200 p-4 dark:border-neutral-800">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h2 className="font-medium">Reviewer comments</h2>
        <p className="text-sm text-neutral-500">
          Round {sub.workflow.round} · {sub.workflow.addressed}/{sub.workflow.total} addressed
          {sub.workflow.total > 0 && ` (${sub.workflow.response_percent}%)`}
        </p>
      </div>
      <ErrorNote>{error}</ErrorNote>
      <div className="mt-3 space-y-3">
        {sub.workflow.rounds.map((r) => (
          <div key={r.number}>
            <p className="text-xs font-medium uppercase tracking-wide text-neutral-400">
              Round {r.number} · {r.addressed}/{r.total} addressed
            </p>
            <div className="mt-1 space-y-2">
              {r.comments.map((c: ReviewerComment) => (
                <CommentRow
                  key={c.id}
                  comment={c}
                  onSave={(body) => edit.mutate({ id: c.id, body })}
                />
              ))}
            </div>
          </div>
        ))}
        {sub.workflow.rounds.length === 0 && (
          <p className="text-sm text-neutral-500">No reviewer comments recorded yet.</p>
        )}
      </div>
      <div className="mt-4 rounded-lg border border-dashed border-neutral-300 p-3 dark:border-neutral-700">
        <p className="mb-2 text-sm font-medium">Add a reviewer comment</p>
        <div className="flex flex-wrap gap-2">
          <label className="text-sm">
            Round
            <TextInput className="ml-1 w-16" type="number" min={1} max={sub.workflow.round} value={round} onChange={(e) => setRound(e.target.value)} />
          </label>
          <label className="text-sm">
            Reviewer
            <TextInput className="ml-1 w-16" type="number" min={1} value={reviewer} onChange={(e) => setReviewer(e.target.value)} />
          </label>
        </div>
        <TextArea
          rows={2}
          className="mt-2"
          placeholder="Paste the reviewer's comment…"
          value={text}
          onChange={(e) => setText(e.target.value)}
        />
        <button
          disabled={add.isPending || !text.trim()}
          onClick={() => add.mutate()}
          className="mt-2 rounded-lg bg-blue-600 px-3 py-1.5 text-sm font-medium text-white disabled:opacity-50"
        >
          Add comment
        </button>
      </div>
    </section>
  );
}

function PublicationForm({ sub }: { sub: SubmissionDetail }) {
  const qc = useQueryClient();
  const [error, setError] = useState("");
  const [date, setDate] = useState(sub.publication_date ?? today());
  const [doi, setDoi] = useState(sub.publication_doi ?? "");
  const [url, setUrl] = useState(sub.publication_url ?? "");
  const [pdf, setPdf] = useState<File | null>(null);

  const save = useMutation({
    mutationFn: () => {
      if (pdf) {
        const form = new FormData();
        form.append("pdf", pdf);
        form.append("publication_date", date); form.append("doi", doi); form.append("url", url);
        return upload<SubmissionDetail>(`/submissions/${sub.id}/publication/file`, form);
      }
      return post<SubmissionDetail>(`/submissions/${sub.id}/publication`, { publication_date: date, doi, url });
    },
    onSuccess: () => {
      setError("");
      setPdf(null);
      qc.invalidateQueries({ queryKey: ["submission", sub.id] });
      refreshPublishing(qc);
    },
    onError: (e: Error) => setError(e.message),
  });

  return (
    <section className="rounded-xl border border-emerald-200 bg-emerald-50/40 p-4 dark:border-emerald-900 dark:bg-emerald-950/30">
      <h2 className="font-medium">Published paper</h2>
      <p className="mt-1 text-sm text-neutral-600 dark:text-neutral-400">
        Record the publication date and a DOI, link, or final PDF; this moves the attempt to Published.
      </p>
      <ErrorNote>{error}</ErrorNote>
      <div className="mt-3 grid gap-3 sm:grid-cols-3">
        <Field label="Publication date *">
          <TextInput type="date" value={date} onChange={(e) => setDate(e.target.value)} />
        </Field>
        <Field label="DOI">
          <TextInput placeholder="10.1234/example" value={doi} onChange={(e) => setDoi(e.target.value)} />
        </Field>
        <Field label="Link">
          <TextInput type="url" placeholder="https://" value={url} onChange={(e) => setUrl(e.target.value)} />
        </Field>
      </div>
      <div className="mt-3">
        <Field label="Final PDF (optional, up to 50 MB)">
          <input type="file" accept="application/pdf" onChange={(e) => setPdf(e.target.files?.[0] ?? null)} />
        </Field>
        {sub.publication_pdf && <a className="mt-2 inline-block text-blue-600 hover:underline" target="_blank" rel="noreferrer"
          href={fileUrl(`/submissions/${sub.id}/publication/file`)}>{sub.publication_pdf_name || "Published paper PDF"} ↗</a>}
      </div>
      <button
        disabled={save.isPending || !date || (!doi.trim() && !url.trim() && !sub.publication_pdf && !pdf)}
        onClick={() => save.mutate()}
        className="mt-3 rounded-lg bg-emerald-600 px-3 py-1.5 text-sm font-medium text-white disabled:opacity-50"
      >
        {sub.current_state === "published" ? "Update publication details" : "Record publication"}
      </button>
    </section>
  );
}

function SubmissionDetailView({
  id,
  readOnly,
  onBack,
}: {
  id: string;
  readOnly: boolean;
  onBack: () => void;
}) {
  const qc = useQueryClient();
  const [error, setError] = useState("");
  const [occurred, setOccurred] = useState(today());
  const [estimated, setEstimated] = useState(false);
  const [reason, setReason] = useState("");
  const [notes, setNotes] = useState("");
  const [journal, setJournal] = useState<Journal | null>(null);

  const detail = useQuery({
    queryKey: ["submission", id],
    queryFn: () => api<SubmissionDetail>(`/submissions/${id}`),
  });
  const manuscript = useQuery({
    queryKey: ["manuscript", detail.data?.manuscript_id],
    queryFn: () => api<Manuscript>(`/manuscripts/${detail.data!.manuscript_id}`),
    enabled: !!detail.data,
  });
  const actions = useQuery({
    queryKey: ["submission-actions", id, detail.data?.current_state],
    queryFn: () => api<{ actions: { to_state: string }[] }>(`/submissions/${id}/actions`),
  });
  const journals = useQuery({ queryKey: ["journals"], queryFn: () => api<Journal[]>("/journals") });

  useEffect(() => {
    if (detail.data && journals.data) {
      setJournal(journals.data.find((j) => j.id === detail.data!.journal_id) ?? null);
    }
  }, [detail.data, journals.data]);

  const transition = useMutation({
    mutationFn: (to: string) =>
      post(`/submissions/${id}/transition`, {
        to_state: to, occurred_on: occurred || null, notes: notes || null, date_estimated: estimated,
        rejection_reason: rejectionReasons[to] ? reason || null : null,
      }),
    onSuccess: () => {
      setNotes("");
      setReason("");
      setEstimated(false);
      setOccurred(today());
      setError("");
      qc.invalidateQueries({ queryKey: ["submission", id] });
      refreshPublishing(qc);
    },
    onError: (e: Error) => setError(e.message),
  });

  if (detail.isLoading) return <p className="p-8 text-sm text-neutral-500">Loading submission…</p>;
  if (detail.error) return <p className="p-8 text-sm text-red-600">{(detail.error as Error).message}</p>;
  const sub = detail.data!;
  const targets = (actions.data?.actions ?? []).map((a) => a.to_state).filter((to) => to !== "published");
  const rejection = targets.find(to => rejectionReasons[to]);

  return (
    <div className="h-full overflow-y-auto p-6">
      <div className="mx-auto max-w-5xl space-y-4">
        <div>
          <button onClick={onBack} className="mb-2 text-sm text-blue-600 hover:underline">
            ← Submissions
          </button>
          <div className="flex flex-wrap items-start justify-between gap-3">
            <div>
              <h1 className="text-2xl font-semibold">{manuscript.data?.title ?? sub.manuscript_title ?? sub.manuscript_id}</h1>
              <p className="mt-1 text-sm text-neutral-500">
                {journal?.name ?? sub.journal_name ?? sub.journal_id}
                {journal?.issn_print ? ` · ISSN ${journal.issn_print}` : ""}
              </p>
            </div>
            <div className="flex items-center gap-2">
              <StateChip state={sub.current_state} />
              {!sub.workflow.closed && !sub.workflow.approximate_stage && <span className="text-sm text-neutral-500">
                {sub.workflow.days_in_stage} days {sub.workflow.stage_date_known ? "in stage" : "since recorded"}
              </span>}
            </div>
          </div>
        </div>

        {readOnly && (
          <p className="rounded-lg bg-amber-50 px-3 py-2 text-sm text-amber-800 dark:bg-amber-950 dark:text-amber-300">
            Read-only mode — adopt the library to record transitions or comments.
          </p>
        )}

        <section className="rounded-xl border border-neutral-200 p-4 dark:border-neutral-800">
          <p className="mb-3 text-sm">
            First event {sub.workflow.started_on_estimated && "Est. "}{sub.workflow.started_on ?? "not set"}
            {" · "}Submitted {sub.workflow.submitted_on_estimated && "Est. "}{sub.workflow.submitted_on ?? "not set"}
          </p>
          <StageRail sub={sub} />
          <p className="mb-2 text-xs text-neutral-500">Each stage shows its latest recorded date. {pathNote}{" "}
            <a href="#timeline" className="underline">{readOnly ? "View timeline" : "Edit timeline dates"}</a></p>
          {sub.workflow.closed && sub.current_state !== "published" &&
            <a className="text-sm text-blue-600 hover:underline" href={"/recommend?ms=" + encodeURIComponent(sub.manuscript_id)}>Find the next journal</a>}
          <p className="mt-2 text-sm text-neutral-600 dark:text-neutral-400">{sub.workflow.hint}</p>
          <ErrorNote>{error}</ErrorNote>
          {!sub.workflow.closed && (
            <div className="mt-3 rounded-lg border border-dashed border-neutral-300 p-3 dark:border-neutral-700">
              <div className="flex flex-wrap items-end gap-3">
                <EventDate label="Event date" value={occurred} onChange={setOccurred} estimated={estimated} setEstimated={setEstimated} />
                {rejection && <Field label="Rejection reason (optional)">
                  <Select value={reason} onChange={setReason} options={{ "": "Reason not recorded", ...rejectionReasons[rejection] }} />
                </Field>}
                <Field label="Notes (optional)">
                  <TextInput value={notes} onChange={(e) => setNotes(e.target.value)} />
                </Field>
              </div>
              <div className="mt-2 flex flex-wrap gap-2">
                {targets.map((to) => {
                  const danger = to === "withdrawn" || to.startsWith("rejected");
                  return (
                    <button
                      key={to}
                      disabled={readOnly || transition.isPending || (to === "resubmitted" && !sub.workflow.can_resubmit)}
                      onClick={() => transition.mutate(to)}
                      className={`rounded-lg px-3 py-1.5 text-sm font-medium disabled:opacity-50 ${
                        danger
                          ? "bg-red-600 text-white"
                          : to === "published"
                            ? "border border-emerald-600 text-emerald-700 dark:text-emerald-300"
                            : "bg-blue-600 text-white"
                      }`}
                    >
                      {ACTION_LABELS[to] ?? to}
                    </button>
                  );
                })}
              </div>
              {sub.current_state === "revising" && sub.workflow.pending > 0 && (
                <p className="mt-2 text-xs text-amber-600 dark:text-amber-400">
                  {sub.workflow.pending} reviewer comment(s) still need a response before resubmitting.
                </p>
              )}
            </div>
          )}
        </section>

        <fieldset disabled={readOnly} className="min-w-0 space-y-4">
          {sub.workflow.can_publish && <PublicationForm sub={sub} />}
          <AttemptIdentifiers sub={sub} />
          <TimelineEditor sub={sub} />
          <ReviewRounds sub={sub} />
        </fieldset>

        {journal && (
          <section className="rounded-xl border border-neutral-200 p-4 text-sm dark:border-neutral-800">
            <h2 className="mb-2 font-medium">Journal</h2>
            <dl className="grid gap-2 sm:grid-cols-2">
              {[
                ["Publisher", journal.publisher],
                ["ISSN (print)", journal.issn_print ?? ""],
                ["ISSN (electronic)", journal.issn_electronic ?? ""],
                ["Open access", journal.is_fully_oa ? "Fully OA" : journal.is_hybrid_oa ? "Hybrid" : "Subscription"],
                ["Impact factor", journal.impact_factor != null ? String(journal.impact_factor) : ""],
                ["Scope", journal.scope_statement ?? ""],
              ].filter(([, v]) => v).map(([k, v]) => (
                <div key={k}>
                  <dt className="text-xs uppercase tracking-wide text-neutral-400">{k}</dt>
                  <dd>{v}</dd>
                </div>
              ))}
            </dl>
            {journal.submission_url && (
              <a href={journal.submission_url} target="_blank" rel="noreferrer" className="mt-2 inline-block text-blue-600 hover:underline">
                Journal submission site ↗
              </a>
            )}
          </section>
        )}
      </div>
    </div>
  );
}

// ── Journals ────────────────────────────────────────────────────────────────

interface Refresh {
  jcr_configured: boolean; last_run: string | null;
  running: boolean; phase: string; message: string; journal: string | null;
  journals_done: number; journals_total: number; articles_added: number; vectors_added: number;
  scheduled: boolean; next_run: string | null; error: string | null;
  errors: { journal: string; phase: string; message: string }[];
  warnings: { journal: string; message: string }[];
}

export function useJournalRefresh() {
  const qc = useQueryClient();
  const refresh = useQuery({
    queryKey: ["corpus-refresh"],
    queryFn: () => api<Refresh>("/corpus/refresh/status"),
    refetchInterval: query => query.state.data?.running ? 2000 : 30000,
  });
  useEffect(() => {
    if (!refresh.data?.running && refresh.data?.last_run) {
      for (const key of ["journal-stats", "journals", "journal-fit"]) qc.invalidateQueries({queryKey: [key]});
    }
  }, [refresh.data?.running, refresh.data?.last_run, qc]);
  return refresh;
}

export function MetricNote({ configured }: { configured?: boolean }) {
  return <p className="my-2 text-xs text-neutral-500">
    {configured === undefined ? "" : configured ? "Refresh checks Clarivate for the latest IF." :
      "Automatic IF updates require a Clarivate Journals API key. Import a JCR CSV in the journal registry to update IFs offline."}
  </p>;
}

function JournalMetrics({ journal }: { journal: Journal }) {
  let meta;
  try { meta = JSON.parse(journal.metadata_json || "{}"); } catch { meta = {}; }
  return <span className="text-neutral-600 dark:text-neutral-300">
    IF {journal.impact_factor ?? "—"}{journal.impact_factor != null &&
      (typeof meta?.jcr_year === "number" ? ` (JCR ${meta.jcr_year})` : " (unverified)")}
  </span>;
}

export function JournalsPanel({ readOnly }: { readOnly: boolean }) {
  const qc = useQueryClient();
  const [error, setError] = useState("");
  const [name, setName] = useState("");
  const [publisher, setPublisher] = useState("");
  const [issn, setIssn] = useState("");
  const [electronicIssn, setElectronicIssn] = useState("");
  const [url, setUrl] = useState("");
  const [impact, setImpact] = useState("");
  const [oa, setOa] = useState("subscription");
  const [expanded, setExpanded] = useState<string | null>(null);
  const [lookupQ, setLookupQ] = useState("");

  const journals = useQuery({ queryKey: ["journals"], queryFn: () => api<Journal[]>("/journals") });
  const stats = useQuery({
    queryKey: ["journal-stats", expanded],
    queryFn: () => api<JournalStats>(`/journals/${expanded}/stats`),
    enabled: !!expanded,
  });
  const lookup = useQuery({
    queryKey: ["journal-lookup", lookupQ],
    queryFn: () => api<{ results: { name: string; publisher: string; issn_print: string | null; issn_electronic: string | null }[] }>(`/journals/lookup?q=${encodeURIComponent(lookupQ)}`),
    enabled: lookupQ.trim().length >= 3,
    retry: false,
  });

  const add = useMutation({
    mutationFn: () =>
      post<{ id: string; name: string }>("/journals", {
        name,
        publisher,
        issn_print: issn || null,
        issn_electronic: electronicIssn || null,
        submission_url: url || null,
        impact_factor: impact ? Number(impact) : null,
        is_fully_oa: oa === "full",
        is_hybrid_oa: oa === "hybrid",
      }),
    onSuccess: () => {
      setName("");
      setPublisher("");
      setIssn("");
      setElectronicIssn("");
      setUrl("");
      setImpact("");
      setOa("subscription");
      setError("");
      qc.invalidateQueries({ queryKey: ["journals"] });
    },
    onError: (e: Error) => setError(e.message),
  });

  const picker = useRef<HTMLInputElement>(null);
  const csv = useMutation({
    mutationFn: (file: File) => importJcr(file, window.__LABUI__?.token),
    onSuccess: () => {
      for (const key of ["journals", "journal-fit", "journal-stats"]) qc.invalidateQueries({queryKey: [key]});
    },
  });
  const refresh = useJournalRefresh();
  const refreshOne = useMutation({
    mutationFn: (id: string) => post("/corpus/refresh/run" + (id ? "?journal_id=" + encodeURIComponent(id) : ""), {}),
    onSuccess: () => qc.invalidateQueries({queryKey: ["corpus-refresh"]}),
  });
  const issues = [...(refresh.data?.errors ?? []), ...(refresh.data?.warnings ?? [])];
  const trash = useQuery({
    queryKey: ["journal-trash"],
    queryFn: () => api<{id: string; name: string; article_count: number}[]>("/trash/journals"),
  });
  const move = useMutation({
    mutationFn: ({ id, restore }: {id: string; restore: boolean}) => restore
      ? post("/trash/journals/" + encodeURIComponent(id) + "/restore", {})
      : post("/trash/journals/" + encodeURIComponent(id), {}),
    onSuccess: () => {
      setExpanded(null);
      setError("");
      for (const key of ["journals", "journal-trash", "journal-stats", "journal-fit"]) {
        qc.invalidateQueries({ queryKey: [key] });
      }
    },
    onError: (e: Error) => setError(e.message),
  });

  return (
    <div className="space-y-4">
      <section className="rounded-xl border border-neutral-200 p-4 dark:border-neutral-800">
        <h2 className="font-medium">Add a journal</h2>
        <p className="mt-1 text-sm text-neutral-500">Search Crossref, or enter the details manually.</p>
        <ErrorNote>{error}</ErrorNote>
        <div className="mt-2 flex flex-wrap gap-2">
          <TextInput
            placeholder="Search journal name or ISSN…"
            value={lookupQ}
            onChange={(e) => setLookupQ(e.target.value)}
            className="sm:max-w-xs"
          />
          {lookup.isFetching && <span className="self-center text-xs text-neutral-400">Looking up…</span>}
        </div>
        {lookup.error && <p className="mt-1 text-xs text-red-600">{(lookup.error as Error).message}</p>}
        {lookup.data?.results?.length ? (
          <div className="mt-2 space-y-1">
            {lookup.data.results.map((r) => (
              <button
                key={r.name}
                onClick={() => {
                  setName(r.name);
                  setPublisher(r.publisher);
                  setIssn(r.issn_print ?? "");
                  setElectronicIssn(r.issn_electronic ?? "");
                  setLookupQ("");
                }}
                className="block w-full rounded-lg border border-neutral-200 px-3 py-2 text-left text-sm hover:bg-neutral-50 dark:border-neutral-800 dark:hover:bg-neutral-900"
              >
                <strong>{r.name}</strong>
                <span className="ml-2 text-neutral-500">{r.publisher}</span>
                {r.issn_print && <span className="ml-2 text-xs text-neutral-400">ISSN {r.issn_print}</span>}
              </button>
            ))}
          </div>
        ) : null}
        <div className="mt-3 grid gap-3 sm:grid-cols-2">
          <Field label="Name *">
            <TextInput value={name} onChange={(e) => setName(e.target.value)} />
          </Field>
          <Field label="Publisher">
            <TextInput value={publisher} onChange={(e) => setPublisher(e.target.value)} />
          </Field>
          <Field label="Electronic ISSN">
            <TextInput value={electronicIssn} onChange={(e) => setElectronicIssn(e.target.value)} />
          </Field>
          <Field label="Print ISSN">
            <TextInput value={issn} onChange={(e) => setIssn(e.target.value)} />
          </Field>
          <Field label="Impact factor">
            <TextInput type="number" step="0.001" value={impact} onChange={(e) => setImpact(e.target.value)} />
          </Field>
          <Field label="Submission URL">
            <TextInput type="url" value={url} onChange={(e) => setUrl(e.target.value)} />
          </Field>
          <Field label="Access model">
            <Select value={oa} onChange={setOa} options={{ subscription: "Subscription", hybrid: "Hybrid open access", full: "Fully open access" }} />
          </Field>
        </div>
        <button
          disabled={readOnly || add.isPending || !name.trim()}
          onClick={() => add.mutate()}
          className="mt-3 rounded-lg bg-blue-600 px-3 py-1.5 text-sm font-medium text-white disabled:opacity-50"
        >
          Add journal
        </button>
      </section>

      <section className="rounded-xl border border-neutral-200 p-4 dark:border-neutral-800">
        <button disabled={readOnly || refreshOne.isPending || refresh.data?.running}
          onClick={() => refreshOne.mutate("")}
          className="rounded-lg bg-blue-600 px-3 py-2 text-sm text-white disabled:opacity-40">Refresh all active journals</button>
        <button type="button" disabled={readOnly || csv.isPending} onClick={() => picker.current?.click()}
          className="ml-3 text-sm text-blue-600 hover:underline disabled:opacity-40">Import JCR CSV</button>
        <input hidden ref={picker} type="file" accept=".csv,text/csv" onChange={event => {
          const file = event.target.files?.[0];
          if (file) csv.mutate(file);
          event.target.value = "";
        }}/>
        <p role="status" className="text-sm">{csv.isPending ? "Checking JCR matches…" : csv.data}</p>
        <ErrorNote>{csv.error?.message}</ErrorNote>
        <MetricNote configured={refresh.data?.jcr_configured} />
        <ErrorNote>{refreshOne.error?.message || refresh.error?.message || refresh.data?.error}</ErrorNote>
        {(refresh.data?.running || refresh.data?.last_run || refreshOne.isSuccess) && <p role="status" className="mb-2 text-sm">{refresh.data?.message}</p>}
        {issues.length > 0 && <details className="mb-3 text-xs text-amber-700 dark:text-amber-400">
          <summary className="cursor-pointer">{refresh.data?.errors.length} failed steps · {refresh.data?.warnings.length} notices</summary>
          {issues.map((issue, i) => <p key={i}>{issue.journal} · {issue.message}</p>)}
        </details>}
        <details className="mb-3 text-sm">
          <summary className="cursor-pointer font-medium">Journal trash ({trash.data?.length ?? 0})</summary>
          {trash.isLoading && <p>Loading…</p>}
          {trash.error && <ErrorNote>{trash.error.message}</ErrorNote>}
          {trash.data?.length === 0 && <p>Trash is empty.</p>}
          {trash.data?.map(j => (
            <div key={j.id} className="flex items-center justify-between gap-2 py-2">
              <span>{j.name} ({j.id}) · Articles {j.article_count}</span>
              <button disabled={readOnly || move.isPending}
                className="text-blue-600 hover:underline disabled:opacity-40"
                onClick={() => move.mutate({id: j.id, restore: true})}>Restore</button>
            </div>
          ))}
        </details>
        <h2 className="font-medium">Journals ({journals.data?.length ?? 0})</h2>
        <div className="mt-2 divide-y divide-neutral-200 dark:divide-neutral-800">
          {(journals.data ?? []).map((j) => (
            <div key={j.id} className="py-2">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <button onClick={() => setExpanded(expanded === j.id ? null : j.id)} className="text-left text-sm">
                  <strong>{j.name}</strong>{!activeJournal(j) && " (Inactive)"}
                  <span className="ml-2 text-neutral-500">{j.publisher}</span>
                </button>
                <div className="flex flex-wrap items-center gap-2 text-xs text-neutral-400">
                  <JournalMetrics journal={j} />
                  {j.is_fully_oa ? "Fully OA" : j.is_hybrid_oa ? "Hybrid" : "Subscription"}
                  {j.last_corpus_refresh && <span>· corpus {j.last_corpus_refresh.slice(0, 10)}</span>}
                  <button type="button" disabled={readOnly || move.isPending}
                    aria-label={`Edit ${j.name}`}
                    className="text-blue-600 hover:underline disabled:opacity-40"
                    onClick={async () => {
                      const saved = await editJournal(j.id, window.__LABUI__?.token);
                      if (saved) {
                        setError("");
                        for (const key of ["journals", "journal-fit", "journal-stats", "submissions", "submission", "publications"]) {
                          qc.invalidateQueries({queryKey: [key]});
                        }
                      }
                    }}>Edit</button>
                  {activeJournal(j) && <button disabled={readOnly || refreshOne.isPending || refresh.data?.running}
                    onClick={() => refreshOne.mutate(j.id)}
                    className="text-blue-600 hover:underline disabled:opacity-40">Refresh articles{refresh.data?.jcr_configured && " & IF"}</button>}
                  <button
                    disabled={readOnly || move.isPending}
                    onClick={() => {
                      if (window.confirm(`Move “${j.name}” and its articles to Journal trash?`))
                        move.mutate({id: j.id, restore: false});
                    }}
                    className="rounded border border-neutral-300 px-1.5 py-0.5 disabled:opacity-40 dark:border-neutral-700"
                  >
                    Delete
                  </button>
                </div>
              </div>
              {expanded === j.id && (
                <div className="mt-2 rounded-lg bg-neutral-50 p-3 text-sm dark:bg-neutral-900">
                  {stats.isLoading && <p className="text-neutral-500">Loading corpus stats…</p>}
                  {stats.error && <p className="text-red-600">{(stats.error as Error).message}</p>}
                  {stats.data && (
                    <>
                      <p>
                        {stats.data.total} corpus articles
                        {stats.data.oldest && ` · ${stats.data.oldest} → ${stats.data.newest}`}
                        {stats.data.with_abstract != null && ` · ${stats.data.with_abstract} with abstracts`}
                      </p>
                      {stats.data.top_topics.length > 0 && (
                        <p className="mt-1 text-xs text-neutral-500">
                          Topics: {stats.data.top_topics.map(([t, n]) => `${t} (${n})`).join(", ")}
                        </p>
                      )}
                    </>
                  )}
                </div>
              )}
            </div>
          ))}
          {!journals.isLoading && (journals.data?.length ?? 0) === 0 && (
            <p className="py-3 text-sm text-neutral-500">No journals yet.</p>
          )}
        </div>
      </section>
    </div>
  );
}

// ── Page ────────────────────────────────────────────────────────────────────

type Tab = "active" | "all" | "published" | "journals";

function SubmissionRow({ sub, onOpen }: { sub: SubmissionSummary; onOpen: () => void }) {
  return (
    <button
      onClick={onOpen}
      className="flex w-full flex-wrap items-center justify-between gap-2 rounded-xl border border-neutral-200 px-4 py-3 text-left hover:border-blue-300 dark:border-neutral-800 dark:hover:border-blue-800"
    >
      <div>
        <p className="font-medium">{sub.manuscript_title ?? sub.manuscript_id}</p>
        <p className="text-sm text-neutral-500">{sub.journal_name ?? sub.journal_id}</p>
      </div>
      <div className="flex flex-wrap items-center gap-3 text-xs text-neutral-500">
        <StateChip state={sub.current_state} />
        <span>updated {sub.updated_at.slice(0, 10)}</span>
        {sub.publication_date && <span>published {sub.publication_date}</span>}
      </div>
    </button>
  );
}

export default function SubmissionsPage() {
  const params = new URLSearchParams(window.location.search);
  const historyId = window.location.pathname.startsWith("/submissions") ? params.get("ms") || "" : "";
  const tab: Tab = window.location.pathname === "/journals" ? "journals"
    : window.location.pathname === "/publications" ? "published"
    : (historyId || params.get("tab") === "all") ? "all" : "active";
  function setTab(next: Tab) {
    const href = { active: "/submissions", all: "/submissions?tab=all", published: "/publications", journals: "/journals" }[next];
    if (next !== tab || historyId) {
      window.history.pushState(null, "", href);
      window.dispatchEvent(new PopStateEvent("popstate"));
    }
  }
  const [selected] = useState<string | null>(() => {
    const match = window.location.pathname.match(/^\/submissions\/([^/]+)$/);
    return match ? decodeURIComponent(match[1]) : null;
  });
  const [creating, setCreating] = useState(false);
  const openSubmission = (id: string | null, manuscript = historyId) => {
    const filter = historyId ? "?ms=" + encodeURIComponent(manuscript) : "";
    window.history.pushState(null, "", (id ? `/submissions/${encodeURIComponent(id)}` : "/submissions") + filter);
    window.dispatchEvent(new PopStateEvent("popstate"));
  };

  const ready = useQuery({ queryKey: ["ready"], queryFn: () => api<ReadyResponse>("/ready") });
  const readOnly = ready.data?.allow_writes !== true;

  const active = useQuery({
    queryKey: ["submissions", "active"],
    queryFn: () => api<SubmissionSummary[]>("/submissions/active"),
    enabled: tab === "active" && !selected,
  });
  const all = useQuery({
    queryKey: ["submissions", "all"],
    queryFn: () => api<SubmissionSummary[]>("/submissions"),
    enabled: tab === "all",
  });
  const published = useQuery({
    queryKey: ["publications"],
    queryFn: () => api<SubmissionSummary[]>("/publications"),
    enabled: tab === "published",
  });

  const rows = useMemo(() => {
    if (tab === "active") return active.data ?? [];
    if (tab === "all") return (all.data ?? []).filter(row => !historyId || row.manuscript_id === historyId);
    if (tab === "published") return published.data ?? [];
    return [];
  }, [tab, active.data, all.data, published.data, historyId]);
  const current = tab === "all" ? all : tab === "published" ? published : active;

  if (selected) {
    return (
      <SubmissionDetailView id={selected} readOnly={!!readOnly} onBack={() => openSubmission(null)} />
    );
  }

  return (
    <div className="h-full overflow-y-auto p-6">
      <div className="mx-auto max-w-5xl">
        <div className="flex flex-wrap items-end justify-between gap-3">
          <div>
            <h1 className="text-2xl font-semibold">{tab === "published" ? "Published papers" : tab === "journals" ? "Journals" : "Submissions"}</h1>
            {(tab === "active" || tab === "all") && <PublicationPath />}
          </div>
          <button
            disabled={readOnly}
            onClick={() => setCreating(true)}
            className="rounded-lg bg-blue-600 px-4 py-2 text-sm font-medium text-white disabled:opacity-50"
          >
            Start submission
          </button>
        </div>

        <nav className="mt-4 flex gap-1 border-b border-neutral-200 text-sm dark:border-neutral-800">
          {([
            ["active", "Active"],
            ["all", "All attempts"],
            ["published", "Published"],
            ["journals", "Journals"],
          ] as [Tab, string][]).map(([id, label]) => (
            <button
              key={id}
              onClick={() => setTab(id)}
              className={`-mb-px border-b-2 px-3 py-2 ${
                tab === id
                  ? "border-blue-600 font-medium text-blue-700 dark:text-blue-400"
                  : "border-transparent text-neutral-500 hover:text-neutral-700 dark:hover:text-neutral-300"
              }`}
            >
              {label}
            </button>
          ))}
        </nav>

        <div className="mt-4">
          {historyId && <div className="mb-4 flex flex-wrap items-center gap-3 text-sm">
            <span>Submission history for <strong>{rows[0]?.manuscript_title || historyId}</strong></span>
            <button className="underline" onClick={() => setTab("all")}>Show all manuscripts</button>
          </div>}
          {tab === "journals" ? (
            <JournalsPanel readOnly={!!readOnly} />
          ) : (
            <div className="space-y-2">
              {current.isLoading && <p className="text-sm text-neutral-500">Loading…</p>}
              <ErrorNote>{current.error?.message}</ErrorNote>
              {rows.map((s) => (
                <SubmissionRow key={s.id} sub={s} onOpen={() => openSubmission(s.id)} />
              ))}
              {!rows.length && current.isSuccess && (
                <div className="rounded-xl border border-dashed border-neutral-300 p-8 text-center dark:border-neutral-700">
                  <p className="font-medium">
                    {tab === "active" ? "No active submissions" : tab === "published" ? "No published papers yet" : "No submissions yet"}
                  </p>
                  <p className="mt-1 text-sm text-neutral-500">
                    Start a submission to track its journal, review rounds, and decisions.
                  </p>
                </div>
              )}
            </div>
          )}
        </div>
      </div>

      {creating && (
        <NewSubmissionModal
          initialManuscript={historyId}
          onClose={() => setCreating(false)}
          onCreated={(id, manuscript) => {
            setCreating(false);
            openSubmission(id, manuscript);
          }}
        />
      )}
    </div>
  );
}
