import { useEffect, useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  api,
  del,
  fileUrl,
  patch,
  post,
  upload,
  type ReadyResponse,
} from "../api";
import { ErrorNote, Field, Modal, Select, TextArea, TextInput, inputClass } from "../components/labForm";
import type {
  EquipmentDetail,
  EquipmentFile,
  EquipmentInput,
  EquipmentItem,
  EquipmentListResponse,
  EquipmentStatus,
} from "../types";

const STATUS_LABELS: Record<EquipmentStatus, string> = {
  operational: "Operational",
  in_use: "In use",
  maintenance: "Under maintenance",
  out_of_service: "Out of service",
  retired: "Retired",
};

type DueItem = Pick<EquipmentItem, "status" | "due_on" | "calibration_due_on" | "next_maintenance_on">;

export function EquipmentDates({ item, today }: { item: DueItem; today: string }) {
  if (item.status === "retired") return null;
  const other = [item.calibration_due_on, item.next_maintenance_on].includes(item.due_on) ? null : item.due_on;
  const dates = [
    ["Next action", other],
    ["Calibration due", item.calibration_due_on],
    ["Maintenance due", item.next_maintenance_on],
  ] as const;
  return <>{dates.map(([label, day]) => day && (
    <p key={label} className={`mt-1 text-xs ${day < today ? "font-medium text-red-600 dark:text-red-400" : "text-amber-600 dark:text-amber-400"}`}>
      {label} <time dateTime={day}>{day}</time>{day < today ? " · Overdue" : day === today ? " · Today" : ""}
    </p>
  ))}</>;
}

const MAINTENANCE_KINDS = {
  service: "Service",
  repair: "Repair",
  calibration: "Calibration",
  inspection: "Inspection",
} as const;

const MAINTENANCE_STATUSES = {
  planned: "Planned",
  in_progress: "In progress",
  completed: "Completed",
  cancelled: "Cancelled",
} as const;

const CHANNELS = {
  email: "Email",
  phone: "Phone",
  meeting: "Meeting",
  visit: "Service visit",
  portal: "Vendor portal",
  other: "Other",
} as const;

type EquipDateKey = "purchased_on" | "commissioned_on" | "warranty_until" | "calibration_due_on" | "next_maintenance_on";

const DATE_FIELDS: [EquipDateKey, string][] = [
  ["purchased_on", "Purchased"],
  ["commissioned_on", "Commissioned"],
  ["warranty_until", "Warranty ends"],
  ["calibration_due_on", "Calibration due"],
  ["next_maintenance_on", "Maintenance due"],
];

const TABS = ["overview", "maintenance", "interaction", "files"] as const;
type Tab = (typeof TABS)[number];

function StatusChip({ status }: { status: EquipmentStatus }) {
  const tone =
    status === "out_of_service"
      ? "bg-red-100 text-red-700 dark:bg-red-950 dark:text-red-300"
      : status === "maintenance"
        ? "bg-amber-100 text-amber-800 dark:bg-amber-950 dark:text-amber-300"
        : status === "retired"
          ? "bg-neutral-200 text-neutral-600 dark:bg-neutral-800 dark:text-neutral-400"
          : "bg-emerald-100 text-emerald-700 dark:bg-emerald-950 dark:text-emerald-300";
  return (
    <span className={`rounded-full px-2 py-0.5 text-xs font-medium ${tone}`}>
      {STATUS_LABELS[status]}
    </span>
  );
}

function bytes(n: number) {
  if (n >= 1024 * 1024) return `${(n / 1024 / 1024).toFixed(1)} MB`;
  return `${Math.max(1, Math.round(n / 1024))} KB`;
}

// ── Equipment editor ────────────────────────────────────────────────────────

const EMPTY: EquipmentInput = {
  name: "",
  description: "",
  category: "",
  manufacturer: "",
  model: "",
  serial_number: "",
  asset_tag: "",
  location: "",
  owner: "",
  status: "operational",
  purchased_on: "",
  commissioned_on: "",
  warranty_until: "",
  calibration_due_on: "",
  next_maintenance_on: "",
  vendor_name: "",
  vendor_contact: "",
  vendor_email: "",
  vendor_phone: "",
  vendor_url: "",
  notes: "",
};

function EquipmentForm({
  initial,
  readOnly,
  onCancel,
  onSaved,
}: {
  initial?: EquipmentDetail | null;
  readOnly: boolean;
  onCancel: () => void;
  onSaved: (item: EquipmentItem) => void;
}) {
  const [values, setValues] = useState<EquipmentInput>(() => ({
    ...EMPTY,
    ...(initial ?? {}),
  }));
  const [error, setError] = useState("");
  const set = (key: keyof EquipmentInput, value: string) =>
    setValues((v) => ({ ...v, [key]: value }));

  const save = useMutation({
    mutationFn: () =>
      initial
        ? patch<EquipmentItem>(`/equipment/${initial.id}`, values)
        : post<EquipmentItem>("/equipment", values),
    onSuccess: (item) => onSaved(item),
    onError: (e: Error) => setError(e.message),
  });

  return (
    <Modal title={initial ? `Edit ${initial.name}` : "Add equipment"} onClose={onCancel} wide>
      <ErrorNote>{error}</ErrorNote>
        <div className="grid gap-3 sm:grid-cols-2">
          <Field label="Name *">
            <TextInput value={values.name ?? ""} maxLength={300} onChange={(e) => set("name", e.target.value)} />
          </Field>
          <Field label="Status">
            <Select
              value={values.status ?? "operational"}
              onChange={(v) => set("status", v)}
              options={STATUS_LABELS}
            />
          </Field>
          <Field label="Category">
            <TextInput value={values.category ?? ""} maxLength={300} onChange={(e) => set("category", e.target.value)} />
          </Field>
          <Field label="Location">
            <TextInput value={values.location ?? ""} maxLength={300} onChange={(e) => set("location", e.target.value)} />
          </Field>
          <Field label="Manufacturer">
            <TextInput value={values.manufacturer ?? ""} maxLength={300} onChange={(e) => set("manufacturer", e.target.value)} />
          </Field>
          <Field label="Model">
            <TextInput value={values.model ?? ""} maxLength={300} onChange={(e) => set("model", e.target.value)} />
          </Field>
          <Field label="Serial number">
            <TextInput value={values.serial_number ?? ""} maxLength={300} onChange={(e) => set("serial_number", e.target.value)} />
          </Field>
          <Field label="Asset tag">
            <TextInput value={values.asset_tag ?? ""} maxLength={300} onChange={(e) => set("asset_tag", e.target.value)} />
          </Field>
          <Field label="Responsible person">
            <TextInput value={values.owner ?? ""} maxLength={300} onChange={(e) => set("owner", e.target.value)} />
          </Field>
          {DATE_FIELDS.filter(([k]) => k !== "next_maintenance_on" && k !== "calibration_due_on").map(
            ([key, label]) => (
              <Field key={key} label={label}>
                <TextInput
                  type="date"
                  value={(values[key] as string) ?? ""}
                  onChange={(e) => set(key, e.target.value)}
                />
              </Field>
            ),
          )}
          <Field label="Calibration due">
            <TextInput
              type="date"
              value={values.calibration_due_on ?? ""}
              onChange={(e) => set("calibration_due_on", e.target.value)}
            />
          </Field>
          <Field label="Maintenance due">
            <TextInput
              type="date"
              value={values.next_maintenance_on ?? ""}
              onChange={(e) => set("next_maintenance_on", e.target.value)}
            />
          </Field>
        </div>
        <div className="mt-4 grid gap-3 sm:grid-cols-2">
          <Field label="Vendor company">
            <TextInput value={values.vendor_name ?? ""} onChange={(e) => set("vendor_name", e.target.value)} />
          </Field>
          <Field label="Vendor contact">
            <TextInput value={values.vendor_contact ?? ""} onChange={(e) => set("vendor_contact", e.target.value)} />
          </Field>
          <Field label="Vendor email">
            <TextInput type="email" value={values.vendor_email ?? ""} onChange={(e) => set("vendor_email", e.target.value)} />
          </Field>
          <Field label="Vendor phone">
            <TextInput value={values.vendor_phone ?? ""} onChange={(e) => set("vendor_phone", e.target.value)} />
          </Field>
          <Field label="Vendor website">
            <TextInput type="url" placeholder="https://" value={values.vendor_url ?? ""} onChange={(e) => set("vendor_url", e.target.value)} />
          </Field>
        </div>
        <div className="mt-3 grid gap-3">
          <Field label="Description">
            <TextArea rows={3} maxLength={30000} value={values.description ?? ""} onChange={(e) => set("description", e.target.value)} />
          </Field>
          <Field label="Notes">
            <TextArea rows={3} maxLength={30000} value={values.notes ?? ""} onChange={(e) => set("notes", e.target.value)} />
          </Field>
        </div>
        <div className="mt-5 flex justify-end gap-2">
          <button onClick={onCancel} className="rounded-lg border border-neutral-300 px-3 py-1.5 text-sm dark:border-neutral-700">
            Cancel
          </button>
          <button
            disabled={readOnly || save.isPending}
            onClick={() => save.mutate()}
            className="rounded-lg bg-blue-600 px-4 py-1.5 text-sm font-medium text-white disabled:opacity-50"
          >
            {initial ? "Save changes" : "Add equipment"}
          </button>
        </div>
        {readOnly && (
          <p className="mt-3 text-xs text-amber-600 dark:text-amber-400">
            Read-only mode: adopt the library in the setup wizard to make changes.
          </p>
        )}
    </Modal>
  );
}

// ── Record editors ──────────────────────────────────────────────────────────

type RecordKind = "maintenance" | "interaction" | "milestone";

const RECORD_DEFAULTS: Record<RecordKind, Record<string, string>> = {
  maintenance: { title: "", kind: "service", status: "planned", scheduled_for: "", completed_on: "", performed_by: "", next_due_on: "", notes: "" },
  interaction: { subject: "", occurred_on: "", channel: "email", contact: "", reference: "", follow_up_on: "", status: "open", notes: "" },
  milestone: { title: "", occurs_on: "", notes: "" },
};

function RecordForm({
  equipmentId,
  kind,
  initial,
  readOnly,
  editing,
  onDone,
}: {
  equipmentId: string;
  kind: RecordKind;
  initial?: object | null;
  readOnly: boolean;
  editing: boolean;
  onDone: () => void;
}) {
  const qc = useQueryClient();
  const [open, setOpen] = useState(false);
  const [values, setValues] = useState<Record<string, string>>(() => {
    const base = { ...RECORD_DEFAULTS[kind] };
    if (initial) {
      for (const key of Object.keys(base)) {
        const value = (initial as Record<string, unknown>)[key];
        if (value != null) base[key] = String(value);
      }
    }
    return base;
  });
  const initialObj = initial as { id?: unknown } | null | undefined;
  const recordId = typeof initialObj?.id === "string" ? initialObj.id : null;
  const [error, setError] = useState("");
  const set = (key: string, value: string) => setValues((v) => ({ ...v, [key]: value }));

  useEffect(() => {
    if (editing) setOpen(true);
  }, [editing]);

  const save = useMutation({
    mutationFn: () =>
      recordId
        ? patch(`/equipment/${equipmentId}/records/${kind}/${recordId}`, values)
        : post(`/equipment/${equipmentId}/records/${kind}`, values),
    onSuccess: () => {
      setOpen(false);
      setError("");
      if (!recordId) setValues({ ...RECORD_DEFAULTS[kind] });
      qc.invalidateQueries({ queryKey: ["equipment-detail", equipmentId] });
      qc.invalidateQueries({ queryKey: ["equipment-list"] });
      onDone();
    },
    onError: (e: Error) => setError(e.message),
  });

  if (!open) {
    return (
      <button
        disabled={readOnly}
        onClick={() => setOpen(true)}
        className="rounded-lg bg-blue-600 px-3 py-1.5 text-sm font-medium text-white disabled:opacity-50"
      >
        {recordId ? "Edit record" : kind === "maintenance" ? "Add maintenance record" : kind === "interaction" ? "Log vendor interaction" : "Add important date"}
      </button>
    );
  }

  return (
    <div className="mt-3 rounded-xl border border-neutral-200 bg-neutral-50 p-4 dark:border-neutral-800 dark:bg-neutral-950">
      {error && (
        <p className="mb-3 rounded-lg bg-red-50 px-3 py-2 text-sm text-red-700 dark:bg-red-950 dark:text-red-300">
          {error}
        </p>
      )}
      <div className="grid gap-3 sm:grid-cols-2">
        {kind === "maintenance" && (
          <>
            <Field label="Service / work title *">
              <TextInput value={values.title} maxLength={300} onChange={(e) => set("title", e.target.value)} />
            </Field>
            <Field label="Type">
              <Select value={values.kind} onChange={(v) => set("kind", v)} options={MAINTENANCE_KINDS} />
            </Field>
            <Field label="Scheduled / due date *">
              <TextInput type="date" value={values.scheduled_for} onChange={(e) => set("scheduled_for", e.target.value)} />
            </Field>
            <Field label="Status">
              <Select value={values.status} onChange={(v) => set("status", v)} options={MAINTENANCE_STATUSES} />
            </Field>
            <Field label="Completion date">
              <TextInput type="date" value={values.completed_on} onChange={(e) => set("completed_on", e.target.value)} />
            </Field>
            <Field label="Performed by / service provider">
              <TextInput value={values.performed_by} maxLength={300} onChange={(e) => set("performed_by", e.target.value)} />
            </Field>
            <Field label="Next service / calibration due">
              <TextInput type="date" value={values.next_due_on} onChange={(e) => set("next_due_on", e.target.value)} />
            </Field>
          </>
        )}
        {kind === "interaction" && (
          <>
            <Field label="Subject *">
              <TextInput value={values.subject} maxLength={300} onChange={(e) => set("subject", e.target.value)} />
            </Field>
            <Field label="Interaction date *">
              <TextInput type="date" value={values.occurred_on} onChange={(e) => set("occurred_on", e.target.value)} />
            </Field>
            <Field label="Channel">
              <Select value={values.channel} onChange={(v) => set("channel", v)} options={CHANNELS} />
            </Field>
            <Field label="Contact">
              <TextInput value={values.contact} maxLength={300} onChange={(e) => set("contact", e.target.value)} />
            </Field>
            <Field label="Quote / ticket / email reference">
              <TextInput value={values.reference} maxLength={300} onChange={(e) => set("reference", e.target.value)} />
            </Field>
            <Field label="Follow-up date">
              <TextInput type="date" value={values.follow_up_on} onChange={(e) => set("follow_up_on", e.target.value)} />
            </Field>
            <Field label="Follow-up status">
              <Select value={values.status} onChange={(v) => set("status", v)} options={{ open: "Open", closed: "Closed" }} />
            </Field>
          </>
        )}
        {kind === "milestone" && (
          <>
            <Field label="Date label *">
              <TextInput value={values.title} maxLength={300} onChange={(e) => set("title", e.target.value)} />
            </Field>
            <Field label="Date *">
              <TextInput type="date" value={values.occurs_on} onChange={(e) => set("occurs_on", e.target.value)} />
            </Field>
          </>
        )}
      </div>
      <div className="mt-3">
        <Field label="Notes / details">
          <TextArea rows={3} maxLength={50000} value={values.notes} onChange={(e) => set("notes", e.target.value)} />
        </Field>
      </div>
      <div className="mt-3 flex gap-2">
        <button
          disabled={readOnly || save.isPending}
          onClick={() => save.mutate()}
          className="rounded-lg bg-blue-600 px-3 py-1.5 text-sm font-medium text-white disabled:opacity-50"
        >
          Save record
        </button>
        <button
          onClick={() => {
            setOpen(false);
            setError("");
          }}
          className="rounded-lg border border-neutral-300 px-3 py-1.5 text-sm dark:border-neutral-700"
        >
          Cancel
        </button>
      </div>
    </div>
  );
}

// ── Detail view ─────────────────────────────────────────────────────────────

function EquipmentDetailView({
  id,
  readOnly,
  onBack,
  onEdit,
}: {
  id: string;
  readOnly: boolean;
  onBack: () => void;
  onEdit: (e: EquipmentDetail) => void;
}) {
  const qc = useQueryClient();
  const [tab, setTab] = useState<Tab>("overview");
  const [error, setError] = useState("");
  const [caption, setCaption] = useState("");
  const [related, setRelated] = useState("");
  const [file, setFile] = useState<File | null>(null);

  const detail = useQuery({
    queryKey: ["equipment-detail", id],
    queryFn: () => api<EquipmentDetail>(`/equipment/${id}`),
  });

  const removeFile = useMutation({
    mutationFn: (fileId: string) => del(`/equipment/${id}/files/${fileId}`),
    onSuccess: () => {
      setError("");
      qc.invalidateQueries({ queryKey: ["equipment-detail", id] });
      qc.invalidateQueries({ queryKey: ["equipment-list"] });
    },
    onError: (e: Error) => setError(e.message),
  });

  const uploadFile = useMutation({
    mutationFn: async () => {
      if (!file) throw new Error("Choose a photo or PDF first.");
      const form = new FormData();
      form.append("file", file);
      form.append("caption", caption);
      form.append("related", related);
      return upload<EquipmentFile>(`/equipment/${id}/files`, form);
    },
    onSuccess: () => {
      setFile(null);
      setCaption("");
      setRelated("");
      setError("");
      qc.invalidateQueries({ queryKey: ["equipment-detail", id] });
      qc.invalidateQueries({ queryKey: ["equipment-list"] });
    },
    onError: (e: Error) => setError(e.message),
  });

  if (detail.isLoading) return <p className="p-8 text-sm text-neutral-500">Loading equipment…</p>;
  if (detail.error) return <div className="p-8 text-sm"><button onClick={onBack}>← Inventory</button>
    <p role="alert" className="mt-3 text-red-600">{detail.error.message}</p></div>;
  const e = detail.data!;
  const photos = e.files.filter((f) => f.kind === "photo");

  return (
    <div className="h-full overflow-y-auto p-6">
      <div className="mx-auto max-w-5xl">
        <div className="mb-4 flex flex-wrap items-start justify-between gap-3">
          <div>
            <button onClick={onBack} className="mb-2 text-sm text-blue-600 hover:underline">
              ← Inventory
            </button>
            <h1 className="text-2xl font-semibold">{e.name}</h1>
            <p className="mt-1 text-sm text-neutral-500 dark:text-neutral-400">
              {[e.manufacturer, e.model, e.location].filter(Boolean).join(" · ") || "Equipment record"}
            </p>
          </div>
          <div className="flex items-center gap-2">
            <StatusChip status={e.status} />
            <button
              disabled={readOnly}
              onClick={() => onEdit(e)}
              className="rounded-lg border border-neutral-300 px-3 py-1.5 text-sm disabled:opacity-50 dark:border-neutral-700"
            >
              Edit equipment
            </button>
          </div>
        </div>

        <div className="mb-4 flex flex-wrap gap-3 text-sm text-neutral-500 dark:text-neutral-400">
          {e.asset_tag && <span>Asset {e.asset_tag}</span>}
          {e.serial_number && <span>Serial {e.serial_number}</span>}
          {e.due_on && e.status !== "retired" && (
            <span className={e.overdue ? "font-medium text-red-600 dark:text-red-400" : "text-amber-600 dark:text-amber-400"}>
              {e.overdue ? "Overdue since" : "Next action"} {e.due_on}
            </span>
          )}
        </div>

        {error && (
          <p className="mb-4 rounded-lg bg-red-50 px-3 py-2 text-sm text-red-700 dark:bg-red-950 dark:text-red-300">
            {error}
          </p>
        )}

        <nav className="mb-4 flex gap-1 border-b border-neutral-200 text-sm dark:border-neutral-800">
          {TABS.map((t) => {
            const count =
              t === "maintenance" ? e.maintenance.length : t === "interaction" ? e.interactions.length : t === "files" ? e.files.length : 0;
            return (
              <button
                key={t}
                onClick={() => setTab(t)}
                className={`-mb-px border-b-2 px-3 py-2 ${
                  tab === t
                    ? "border-blue-600 font-medium text-blue-700 dark:text-blue-400"
                    : "border-transparent text-neutral-500 hover:text-neutral-700 dark:hover:text-neutral-300"
                }`}
              >
                {t === "overview" ? "Overview" : t === "maintenance" ? "Maintenance" : t === "interaction" ? "Vendor log" : "Photos & documents"}
                {count > 0 && <span className="ml-1.5 text-xs text-neutral-400">{count}</span>}
              </button>
            );
          })}
        </nav>

        {tab === "overview" && (
          <div className="grid gap-4 lg:grid-cols-[2fr_1fr]">
            <section className="rounded-xl border border-neutral-200 p-4 dark:border-neutral-800">
              <h2 className="mb-2 font-medium">About this equipment</h2>
              {photos[0] ? (
                <img
                  src={fileUrl(`/equipment/${e.id}/files/${photos[0].id}`)}
                  alt={photos[0].caption || e.name}
                  className="mb-3 max-h-72 w-full rounded-lg object-cover"
                />
              ) : null}
              <p className="whitespace-pre-wrap text-sm text-neutral-700 dark:text-neutral-300">
                {e.description || "Add a description, capabilities, and relevant specifications using Edit equipment."}
              </p>
              <dl className="mt-4 grid gap-2 text-sm sm:grid-cols-2">
                {[
                  ["Category", e.category],
                  ["Manufacturer", e.manufacturer],
                  ["Model", e.model],
                  ["Location", e.location],
                  ["Responsible person", e.owner],
                ].map(([label, value]) => (
                  <div key={label}>
                    <dt className="text-xs uppercase tracking-wide text-neutral-400">{label}</dt>
                    <dd>{value || "Not recorded"}</dd>
                  </div>
                ))}
              </dl>
              {e.notes && (
                <>
                  <h3 className="mt-4 font-medium">Equipment notes</h3>
                  <p className="whitespace-pre-wrap text-sm text-neutral-700 dark:text-neutral-300">{e.notes}</p>
                </>
              )}
            </section>
            <div className="space-y-4">
              <section className="rounded-xl border border-neutral-200 p-4 dark:border-neutral-800">
                <h2 className="mb-2 font-medium">Important dates</h2>
                {e.dates.length === 0 && <p className="text-sm text-neutral-500">No dates recorded yet.</p>}
                <dl className="space-y-2 text-sm">
                  {e.dates.map((d) => (
                    <div key={`${d.title}-${d.date}`}>
                      <dt className="text-xs uppercase tracking-wide text-neutral-400">{d.title}</dt>
                      <dd>{d.date}</dd>
                      {d.notes && <p className="text-xs text-neutral-500">{d.notes}</p>}
                    </div>
                  ))}
                </dl>
                <div className="mt-3 space-y-2">
                  <RecordForm equipmentId={e.id} kind="milestone" readOnly={readOnly} editing={false} onDone={() => undefined} />
                  {e.milestones.map((m) => (
                    <RecordForm key={m.id} equipmentId={e.id} kind="milestone" initial={m} readOnly={readOnly} editing={false} onDone={() => undefined} />
                  ))}
                </div>
              </section>
              <section className="rounded-xl border border-neutral-200 p-4 dark:border-neutral-800">
                <h2 className="mb-2 font-medium">Vendor and support</h2>
                <dl className="space-y-1 text-sm">
                  {([
                    ["Company", e.vendor_name],
                    ["Contact", e.vendor_contact],
                    ["Email", e.vendor_email],
                    ["Phone", e.vendor_phone],
                  ] as [string, string][]).filter(([, v]) => v).map(([k, v]) => (
                    <div key={k}>
                      <dt className="text-xs uppercase tracking-wide text-neutral-400">{k}</dt>
                      <dd>{v}</dd>
                    </div>
                  ))}
                </dl>
                {e.vendor_url && (
                  <a href={e.vendor_url} target="_blank" rel="noreferrer" className="mt-2 inline-block text-sm text-blue-600 hover:underline">
                    Vendor website ↗
                  </a>
                )}
                <button onClick={() => setTab("interaction")} className="mt-2 block text-sm text-blue-600 hover:underline">
                  View vendor interaction history →
                </button>
              </section>
            </div>
          </div>
        )}

        {tab === "maintenance" && (
          <section className="rounded-xl border border-neutral-200 p-4 dark:border-neutral-800">
            <h2 className="font-medium">Maintenance and calibration</h2>
            <p className="mt-1 text-sm text-neutral-500">
              Plan service, record completed work, and keep the next due date with its history.
            </p>
            <RecordForm equipmentId={e.id} kind="maintenance" readOnly={readOnly} editing={false} onDone={() => undefined} />
            <div className="mt-4 space-y-3">
              {e.maintenance.length === 0 && <p className="text-sm text-neutral-500">No maintenance history yet.</p>}
              {e.maintenance.map((m) => (
                <article key={m.id} className="rounded-lg border border-neutral-200 p-3 dark:border-neutral-800">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <h3 className="font-medium">{m.title}</h3>
                    <span className="text-xs text-neutral-500">{MAINTENANCE_STATUSES[m.status]}</span>
                  </div>
                  <p className="mt-1 text-xs text-neutral-500">
                    {MAINTENANCE_KINDS[m.kind]} · Scheduled {m.scheduled_for}
                    {m.completed_on && ` · Completed ${m.completed_on}`}
                  </p>
                  {m.performed_by && <p className="text-xs text-neutral-500">Performed by {m.performed_by}</p>}
                  {m.next_due_on && <p className="text-xs text-amber-600 dark:text-amber-400">Next due {m.next_due_on}</p>}
                  {m.notes && <p className="mt-1 whitespace-pre-wrap text-sm">{m.notes}</p>}
                  <div className="mt-2 flex flex-wrap items-center gap-2">
                    <RecordForm equipmentId={e.id} kind="maintenance" initial={m} readOnly={readOnly} editing={false} onDone={() => undefined} />
                    {e.files.filter((f) => f.maintenance_id === m.id).map((f) => (
                      <a key={f.id} href={fileUrl(`/equipment/${e.id}/files/${f.id}`)} target="_blank" rel="noreferrer" className="text-sm text-blue-600 hover:underline">
                        {f.caption || f.original_name} ↗
                      </a>
                    ))}
                  </div>
                </article>
              ))}
            </div>
          </section>
        )}

        {tab === "interaction" && (
          <section className="rounded-xl border border-neutral-200 p-4 dark:border-neutral-800">
            <h2 className="font-medium">Vendor interactions</h2>
            <p className="mt-1 text-sm text-neutral-500">A dated log of emails, calls, visits, quotes, and support tickets.</p>
            <RecordForm equipmentId={e.id} kind="interaction" readOnly={readOnly} editing={false} onDone={() => undefined} />
            <div className="mt-4 space-y-3">
              {e.interactions.length === 0 && <p className="text-sm text-neutral-500">No vendor interactions recorded yet.</p>}
              {e.interactions.map((i) => (
                <article key={i.id} className="rounded-lg border border-neutral-200 p-3 dark:border-neutral-800">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <h3 className="font-medium">{i.subject}</h3>
                    <span className="text-xs text-neutral-500">{i.status}</span>
                  </div>
                  <p className="mt-1 text-xs text-neutral-500">
                    {i.occurred_on} · {CHANNELS[i.channel]}
                    {i.contact && ` · ${i.contact}`}
                  </p>
                  {i.reference && <p className="text-xs text-neutral-500">Reference: {i.reference}</p>}
                  {i.follow_up_on && <p className="text-xs text-amber-600 dark:text-amber-400">Follow up {i.follow_up_on}</p>}
                  {i.notes && <p className="mt-1 whitespace-pre-wrap text-sm">{i.notes}</p>}
                  <div className="mt-2 flex flex-wrap items-center gap-2">
                    <RecordForm equipmentId={e.id} kind="interaction" initial={i} readOnly={readOnly} editing={false} onDone={() => undefined} />
                    {e.files.filter((f) => f.interaction_id === i.id).map((f) => (
                      <a key={f.id} href={fileUrl(`/equipment/${e.id}/files/${f.id}`)} target="_blank" rel="noreferrer" className="text-sm text-blue-600 hover:underline">
                        {f.caption || f.original_name} ↗
                      </a>
                    ))}
                  </div>
                </article>
              ))}
            </div>
          </section>
        )}

        {tab === "files" && (
          <section className="rounded-xl border border-neutral-200 p-4 dark:border-neutral-800">
            <h2 className="font-medium">Photos and documents</h2>
            <div className="mt-3 grid gap-3 sm:grid-cols-2">
              <Field label="Photo or PDF *">
                <input
                  type="file"
                  accept="image/jpeg,image/png,image/webp,image/gif,application/pdf"
                  className="text-sm"
                  onChange={(ev) => setFile(ev.target.files?.[0] ?? null)}
                />
              </Field>
              <Field label="Caption / document title">
                <TextInput value={caption} maxLength={2000} onChange={(ev) => setCaption(ev.target.value)} />
              </Field>
              <Field label="Related record">
                <select className={inputClass} value={related} onChange={(ev) => setRelated(ev.target.value)}>
                  <option value="">General equipment file</option>
                  {e.maintenance.map((m) => (
                    <option key={m.id} value={`maintenance:${m.id}`}>
                      Maintenance: {m.title}
                    </option>
                  ))}
                  {e.interactions.map((i) => (
                    <option key={i.id} value={`interaction:${i.id}`}>
                      Vendor: {i.subject}
                    </option>
                  ))}
                </select>
              </Field>
            </div>
            <button
              disabled={readOnly || uploadFile.isPending}
              onClick={() => uploadFile.mutate()}
              className="mt-3 rounded-lg bg-blue-600 px-3 py-1.5 text-sm font-medium text-white disabled:opacity-50"
            >
              Upload file
            </button>
            <div className="mt-5 grid gap-3 sm:grid-cols-2 lg:grid-cols-3">
              {e.files.length === 0 && <p className="text-sm text-neutral-500">Add photos, manuals, quotations, or service reports.</p>}
              {e.files.map((f) => (
                <article key={f.id} className="rounded-lg border border-neutral-200 p-3 dark:border-neutral-800">
                  <a href={fileUrl(`/equipment/${e.id}/files/${f.id}`)} target="_blank" rel="noreferrer" className="block">
                    {f.kind === "photo" ? (
                      <img
                        src={fileUrl(`/equipment/${e.id}/files/${f.id}`)}
                        alt={f.caption || f.original_name}
                        loading="lazy"
                        className="mb-2 h-32 w-full rounded object-cover"
                      />
                    ) : (
                      <div className="mb-2 flex h-32 items-center justify-center rounded bg-neutral-100 text-sm font-semibold text-neutral-500 dark:bg-neutral-800">
                        PDF
                      </div>
                    )}
                    <strong className="text-sm">{f.caption || f.original_name}</strong>
                  </a>
                  <p className="mt-1 text-xs text-neutral-500">
                    {f.original_name} · {bytes(f.byte_size)}
                  </p>
                  <button
                    disabled={readOnly}
                    onClick={() => removeFile.mutate(f.id)}
                    className="mt-2 rounded-lg border border-neutral-300 px-2 py-1 text-xs disabled:opacity-50 dark:border-neutral-700"
                  >
                    Remove attachment
                  </button>
                </article>
              ))}
            </div>
          </section>
        )}
      </div>
    </div>
  );
}

// ── Page ────────────────────────────────────────────────────────────────────

export default function EquipmentPage({ navigate }: { navigate: (href: string) => void }) {
  const directId = window.location.pathname.match(/^\/equipment\/([^/]+)$/)?.[1];
  const qc = useQueryClient();
  const [q, setQ] = useState("");
  const [status, setStatus] = useState("");
  const [due, setDue] = useState("");
  const [offset, setOffset] = useState(0);
  const [selected, setSelected] = useState<string | null>(null);
  const [editing, setEditing] = useState<EquipmentDetail | null>(null);
  const [creating, setCreating] = useState(false);
  const limit = 24;

  const ready = useQuery({ queryKey: ["ready"], queryFn: () => api<ReadyResponse>("/ready") });
  const readOnly = ready.data?.allow_writes !== true;

  const list = useQuery({
    queryKey: ["equipment-list", q, status, due, offset],
    enabled: !directId,
    queryFn: () =>
      api<EquipmentListResponse>(
        `/equipment?${new URLSearchParams({
          q,
          status,
          due,
          limit: String(limit),
          offset: String(offset),
        }).toString()}`,
      ),
  });

  useEffect(() => setOffset(0), [q, status, due]);
  useEffect(() => setSelected(null), [q, status, due]);

  const summary = useMemo(() => list.data?.summary, [list.data]);
  const items = list.data?.items ?? [];

  const detailId = directId || selected;
  if (detailId) {
    return (
      <>
        <EquipmentDetailView
          id={detailId}
          readOnly={!!readOnly}
          onBack={() => directId ? navigate("/equipment") : setSelected(null)}
          onEdit={(e) => setEditing(e)}
        />
        {editing && (
          <EquipmentForm
            initial={editing}
            readOnly={!!readOnly}
            onCancel={() => setEditing(null)}
            onSaved={(item) => {
              setEditing(null);
              setSelected(item.id);
              qc.invalidateQueries({ queryKey: ["equipment-list"] });
              qc.invalidateQueries({ queryKey: ["equipment-detail", item.id] });
            }}
          />
        )}
      </>
    );
  }

  return (
    <div className="h-full overflow-y-auto p-6">
      <div className="mx-auto max-w-6xl">
        <div className="flex flex-wrap items-end justify-between gap-3">
          <div>
            <h1 className="text-2xl font-semibold">Equipment inventory</h1>
            <p className="mt-1 text-sm text-neutral-500 dark:text-neutral-400">
              Your instruments, service dates, and vendor history
            </p>
          </div>
          <button
            disabled={readOnly}
            onClick={() => setCreating(true)}
            className="rounded-lg bg-blue-600 px-4 py-2 text-sm font-medium text-white disabled:opacity-50"
          >
            Add equipment
          </button>
        </div>

        {readOnly && (
          <p className="mt-3 rounded-lg bg-amber-50 px-3 py-2 text-sm text-amber-800 dark:bg-amber-950 dark:text-amber-300">
            Read-only mode — the live library belongs to the Python service. Adopt it to edit the inventory.
          </p>
        )}

        {summary && (
          <div className="mt-4 grid gap-2 sm:grid-cols-3">
            <button onClick={() => { setStatus(""); setDue(""); }} className="rounded-xl border border-neutral-200 px-4 py-3 text-left text-sm hover:bg-neutral-50 dark:border-neutral-800 dark:hover:bg-neutral-900">
              <span className="block text-xl font-semibold">{summary.total}</span>
              equipment records
            </button>
            <button onClick={() => { setStatus(""); setDue("now"); }} className="rounded-xl border border-neutral-200 px-4 py-3 text-left text-sm hover:bg-neutral-50 dark:border-neutral-800 dark:hover:bg-neutral-900">
              <span className={`block text-xl font-semibold ${summary.attention ? "text-red-600 dark:text-red-400" : ""}`}>{summary.attention}</span>
              due today or overdue
            </button>
            <button onClick={() => { setStatus(""); setDue("soon"); }} className="rounded-xl border border-neutral-200 px-4 py-3 text-left text-sm hover:bg-neutral-50 dark:border-neutral-800 dark:hover:bg-neutral-900">
              <span className="block text-xl font-semibold text-amber-600 dark:text-amber-400">{summary.due_soon}</span>
              due within 30 days
            </button>
          </div>
        )}

        <div className="mt-4 flex flex-wrap gap-2">
          <input
            type="search"
            value={q}
            onChange={(e) => setQ(e.target.value)}
            placeholder="Search name, model, serial, asset tag, or vendor…"
            maxLength={200}
            className={`${inputClass} sm:max-w-xs`}
          />
          <select className={`${inputClass} sm:w-44`} value={status} onChange={(e) => setStatus(e.target.value)}>
            <option value="">All statuses</option>
            {Object.entries(STATUS_LABELS).map(([k, label]) => (
              <option key={k} value={k}>{label}</option>
            ))}
          </select>
          <select className={`${inputClass} sm:w-52`} value={due} onChange={(e) => setDue(e.target.value)}>
            <option value="">All dates</option>
            <option value="now">Due today or overdue</option>
            <option value="overdue">Overdue</option>
            <option value="soon">Due within 30 days</option>
          </select>
          {(q || status || due) && (
            <button onClick={() => { setQ(""); setStatus(""); setDue(""); }} className="rounded-lg border border-neutral-300 px-3 py-1.5 text-sm dark:border-neutral-700">
              Clear
            </button>
          )}
        </div>

        {list.error && <p className="mt-4 text-sm text-red-600">{(list.error as Error).message}</p>}

        <div className="mt-5 grid gap-3 sm:grid-cols-2 lg:grid-cols-3">
          {items.map((item) => (
            <button
              key={item.id}
              onClick={() => setSelected(item.id)}
              className="overflow-hidden rounded-xl border border-neutral-200 text-left transition hover:border-blue-300 hover:shadow-sm dark:border-neutral-800 dark:hover:border-blue-800"
            >
              {item.photo_id ? (
                <img
                  src={fileUrl(`/equipment/${item.id}/files/${item.photo_id}`)}
                  alt={item.name}
                  loading="lazy"
                  className="h-36 w-full object-cover"
                />
              ) : (
                <div className="flex h-36 w-full items-center justify-center bg-neutral-100 text-3xl text-neutral-300 dark:bg-neutral-900 dark:text-neutral-700">
                  ⚙︎
                </div>
              )}
              <div className="p-3">
                <div className="flex items-start justify-between gap-2">
                  <h2 className="font-medium">{item.name}</h2>
                  <StatusChip status={item.status} />
                </div>
                <p className="mt-1 text-xs text-neutral-500">
                  {[item.manufacturer, item.model].filter(Boolean).join(" · ") || "Manufacturer/model not recorded"}
                </p>
                <p className="text-xs text-neutral-500">
                  {item.asset_tag ? `Asset ${item.asset_tag}` : item.serial_number ? `Serial ${item.serial_number}` : "No asset tag"}
                </p>
                <p className="text-xs text-neutral-500">{item.location || "Location not recorded"}</p>
                {list.data && <EquipmentDates item={item} today={list.data.today} />}
              </div>
            </button>
          ))}
          {!list.isLoading && items.length === 0 && (
            <div className="col-span-full rounded-xl border border-dashed border-neutral-300 p-8 text-center dark:border-neutral-700">
              <h2 className="font-medium">{q || status || due ? "No matching equipment" : "Start your equipment inventory"}</h2>
              <p className="mt-1 text-sm text-neutral-500">
                {q || status || due
                  ? "Try a different search or clear the filters."
                  : "Add an instrument to keep its details, photos, maintenance, and vendor conversations together."}
              </p>
            </div>
          )}
        </div>

        <div className="mt-5 flex items-center justify-between text-sm text-neutral-500">
          <span>{list.data ? `${list.data.total} matching records` : ""}</span>
          <div className="flex gap-2">
            <button
              disabled={offset === 0}
              onClick={() => setOffset(Math.max(0, offset - limit))}
              className="rounded-lg border border-neutral-300 px-3 py-1.5 disabled:opacity-40 dark:border-neutral-700"
            >
              ← Previous
            </button>
            <button
              disabled={!list.data || offset + limit >= list.data.total}
              onClick={() => setOffset(offset + limit)}
              className="rounded-lg border border-neutral-300 px-3 py-1.5 disabled:opacity-40 dark:border-neutral-700"
            >
              Next →
            </button>
          </div>
        </div>
      </div>

      {creating && (
        <EquipmentForm
          readOnly={!!readOnly}
          onCancel={() => setCreating(false)}
          onSaved={(item) => {
            setCreating(false);
            setSelected(item.id);
            qc.invalidateQueries({ queryKey: ["equipment-list"] });
          }}
        />
      )}
    </div>
  );
}
