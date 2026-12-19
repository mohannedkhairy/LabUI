import { useEffect, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { fetchModels } from "../api";
import { setGenerationModel, useGenerationModel } from "../modelPreference";

// GitHub main@4e97651 base.html: global active-model label, refresh,
// installed models and persisted override. Kept in our user-requested top bar.
export default function GlobalModelPicker() {
  const [open, setOpen] = useState(false);
  const [notice, setNotice] = useState("");
  const models = useQuery({ queryKey: ["rag-models"], queryFn: fetchModels, staleTime: 5 * 60_000 });
  const selected = useGenerationModel(models.data?.selection_scope);
  const root = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const active = selected || models.data?.default || "";
  const provider = models.data?.provider_label || "Generator";
  const description = [provider, active || "Auto-selected"].join(" · ");
  const failed = models.isError || !!models.data?.error;
  const activeEntry = models.data?.models.find((m) => m.name === active);
  const available = !!activeEntry && !activeEntry.configured_only;
  useEffect(() => {
    if (!open) return;
    const outside = (event: PointerEvent) => {
      if (!root.current?.contains(event.target as Node)) setOpen(false);
    };
    const escape = (event: KeyboardEvent) => {
      if (event.key === "Escape") { setOpen(false); trigger.current?.focus(); }
    };
    document.addEventListener("pointerdown", outside);
    document.addEventListener("keydown", escape);
    return () => {
      document.removeEventListener("pointerdown", outside);
      document.removeEventListener("keydown", escape);
    };
  }, [open]);
  async function pick(model: string) {
    const saved = await setGenerationModel(model, models.data?.selection_scope);
    setNotice(saved ? model ? "Generation model selected." : "Using the default model." : "Selected for this session only; preference storage is unavailable.");
  }
  return <div ref={root} className="global-model-picker">
    <button ref={trigger} type="button" className="global-model-trigger" aria-label={`Generation model · ${description}`}
      aria-expanded={open} aria-controls="global-model-popover" title={description}
      onClick={() => { setOpen(!open); if (!open) void models.refetch(); }}>
      <span className="model-dot" data-ready={available && !failed ? "true" : "false"} aria-hidden="true" />
      <span className="hidden text-xs sm:inline">{provider}</span>
      <span className="max-w-28 truncate font-mono text-xs lg:max-w-48">{active || (models.isPending ? "Connecting…" : "Auto-selected")}</span>
      <span aria-hidden="true">⌄</span>
    </button>
    {open && <div id="global-model-popover" className="global-model-popover" role="dialog" aria-label="Generator models">
      <div className="flex items-center justify-between gap-3 p-3">
        <span className="settings-eyebrow !m-0">{provider} models</span>
        <button className="settings-button text-xs" disabled={models.isFetching} onClick={() => void models.refetch()}>
          {models.isFetching ? "Refreshing…" : "Refresh"}</button>
      </div>
      <div className="max-h-64 overflow-y-auto p-1.5" role="group" aria-label="Available generation models">
        {failed ? <p role="alert" className="p-3 text-xs" style={{ color: "var(--danger)" }}>Model list unavailable. Check the connection to {models.data?.provider_label || "the generation provider"} in Settings and refresh.</p>
          : models.isPending ? <p role="status" className="settings-muted p-3 text-xs">Loading…</p>
          : !models.data?.models.length ? <p className="settings-muted p-3 text-xs">No models found. Load a chat model on your configured server and refresh.</p>
          : models.data.models.map((model) => <button key={model.name} className="model-option" aria-pressed={model.name === active}
            onClick={() => void pick(model.name)}>
            <span className="min-w-0 flex-1 break-words font-mono text-xs">{model.name}</span>
            <span className="settings-muted shrink-0 text-[10px]">{model.configured_only ? "configured" : model.parameter_size || (model.size_gb ? `${model.size_gb} GB` : model.is_default ? "default" : "")}</span>
          </button>)}
      </div>
      {models.data?.discovery_warning && <p className="px-3 pb-2 text-xs" style={{ color: "var(--warn)" }}>{models.data.discovery_warning} A configured model is not catalogue-verified.</p>}
      {selected && !available && !activeEntry?.configured_only && <p className="px-3 pb-2 text-xs" style={{ color: "var(--warn)" }}>The selected model is currently unavailable.</p>}
      <div className="space-y-2 border-t p-3 text-xs" style={{ borderColor: "var(--line)" }}>
        <button className="settings-button" onClick={() => void pick("")} disabled={!selected}>Use default</button>
        <p className="settings-muted">Applies to chat. Saved in this app.{models.data?.cloud ? " Cloud requests may be billed and send research context to the selected provider." : ""}</p>
        {notice && <p role="status">{notice}</p>}
      </div>
    </div>}
  </div>;
}
