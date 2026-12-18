import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { api, fetchModels, post, put } from "../api";
import { setGenerationModel, useGenerationModel } from "../modelPreference";
import { useDraftGuard } from "../lib/navigationGuard";

interface Configuration {
  lm_studio_url: string;
  gen_model: string;
  embed_model: string;
  embed_dim: number;
  embed_instruction: string;
  rerank_provider: "off" | "lmstudio";
  rerank_model: string;
  rerank_concurrency: number;
  temperature: number;
  top_p: number;
}
interface Settings {
  editable: boolean;
  running: Configuration;
  saved: Configuration;
  restart_required: boolean;
  embedding_locked: boolean;
  journal_embedding: { model: string; dimensions: number; provider: string };
}

export default function ModelSettings() {
  const client = useQueryClient();
  const models = useQuery({ queryKey: ["rag-models"], queryFn: fetchModels });
  const selected = useGenerationModel(models.data?.selection_scope);
  const settings = useQuery({ queryKey: ["model-settings"], queryFn: () => api<Settings>("/settings/models") });
  const [localDraft, setDraft] = useState<Configuration | null>(null);
  const draft = localDraft ?? settings.data?.saved;
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const dirty = !!localDraft && JSON.stringify(localDraft) !== JSON.stringify(settings.data?.saved);
  useDraftGuard(dirty, busy, "Discard unsaved model and retrieval settings?");
  const unavailable = !!selected && !models.data?.models.some((m) => m.name === selected);
  return <section className="settings-section space-y-3" aria-labelledby="models-heading">
    <h2 id="models-heading">Models</h2>
    <p className="settings-muted text-sm">Choose a model from the active generation provider{models.data?.provider_label ? ` (${models.data.provider_label})` : ""}. This choice is shared with Chat &amp; agents. Configure local/cloud providers above.</p>
    <label className="block text-sm">Generation model
      <select className="settings-field mt-1 font-mono text-xs" aria-label="Generation model preference" value={selected}
        onChange={async (e) => setNotice(await setGenerationModel(e.target.value, models.data?.selection_scope) ? "Generation model selected." : "Selected for this session only; storage is unavailable.")}>
        <option value="">Auto-selected{models.data?.default ? ` — ${models.data.default}` : ""}</option>
        {unavailable && <option value={selected}>{selected} — unavailable</option>}
        {models.data?.models.map((model) => <option key={model.name} value={model.name}>{model.name}{model.is_default ? " (default)" : ""}</option>)}
      </select>
    </label>
    <div className="flex flex-wrap items-center gap-3 text-xs">
      <button className="settings-button" disabled={models.isFetching} onClick={() => void models.refetch()}>{models.isFetching ? "Refreshing…" : "Refresh models"}</button>
      <button className="settings-button" disabled={!selected} onClick={async () => { setNotice(await setGenerationModel("", models.data?.selection_scope) ? "Using the engine default model." : "Using the default for this session only; storage is unavailable."); }}>Use default</button>
    </div>
    {models.isError || models.data?.error ? <p role="alert" className="text-sm" style={{ color: "var(--danger)" }}>Model list unavailable. Check the active provider connection and refresh.</p>
      : models.isSuccess && !models.data?.models.length && <p className="settings-muted text-sm">No models available. Load a local model or configure a cloud provider above.</p>}
    {models.data?.discovery_warning && <p className="text-xs" style={{ color: "var(--warn)" }}>Catalogue unavailable: {models.data.discovery_warning} The configured model remains selectable; it has not been verified by discovery.</p>}
    {unavailable && <p className="text-sm" style={{ color: "var(--warn)" }}>The selected model is not in this provider’s current catalogue. Choose its configured default or another available model.</p>}
    {settings.isError && <p role="alert" className="text-sm">{String(settings.error)}</p>}
    {settings.isPending && <p className="settings-muted text-sm">Loading engine configuration…</p>}
    {draft && settings.data && <>
      <details className="border-t pt-3" style={{ borderColor: "var(--line)" }}>
        <summary className="cursor-pointer text-sm font-semibold">Model server &amp; retrieval configuration</summary>
        <p className="settings-muted my-3 text-xs">Native configuration for this independent workspace. Save, then quit and reopen LabUI to apply it. Refreshing this page does not restart the engine. No models are downloaded automatically.</p>
        {!settings.data.editable && <p className="my-3 text-sm">Read-only here. An existing library keeps its original configuration; these controls never edit the web app’s environment file.</p>}
        {settings.data.restart_required && <div role="status" className="my-3 rounded border p-3 text-sm" style={{ borderColor: "var(--warn)" }}>
          Saved configuration is pending restart. Running server: <span className="break-all font-mono">{settings.data.running.lm_studio_url}</span>.
          Running embedding model: <span className="break-all font-mono">{settings.data.running.embed_model}</span> ({settings.data.running.embed_dim} dimensions).
          <button className="settings-button mt-2 block" disabled={busy || !settings.data.editable} onClick={async () => {
            if (dirty && !window.confirm("Discard your edits and revert the saved configuration to the running settings?")) return;
            setBusy(true); setError(""); setNotice("");
            try {
              await put("/settings/models", settings.data!.running);
              await client.invalidateQueries({ queryKey: ["model-settings"] });
              setDraft(null);
              setNotice("Pending configuration discarded. The running engine is unchanged.");
            } catch (e) { setError(String(e)); } finally { setBusy(false); }
          }}>Discard pending configuration</button>
        </div>}
        <form onSubmit={async (event) => {
          event.preventDefault(); setBusy(true); setError(""); setNotice("");
          try {
            const result = await put<{ restart_required: boolean }>("/settings/models", draft);
            await client.invalidateQueries({ queryKey: ["model-settings"] });
            setDraft(null);
            setNotice(result.restart_required ? "Model configuration saved. Quit and reopen LabUI to apply it; the running engine is unchanged." : "Model configuration saved.");
          } catch (e) { setError(String(e)); } finally { setBusy(false); }
        }}>
          <fieldset disabled={!settings.data.editable || busy} className="space-y-3 disabled:opacity-70">
            <label className="block text-sm">LM Studio URL<input required type="url" className="settings-field mt-1" value={draft.lm_studio_url}
              onChange={(e) => setDraft({ ...draft, lm_studio_url: e.target.value })} placeholder="http://localhost:1234/v1" /></label>
            <label className="block text-sm">Legacy LM Studio default model (local provider only)<input className="settings-field mt-1" value={draft.gen_model}
              onChange={(e) => setDraft({ ...draft, gen_model: e.target.value })} placeholder="Auto-select from available models" /></label>
            <div className="grid gap-3 sm:grid-cols-2">
              <label className="block text-sm">Temperature<input type="number" min="0" max="2" step="0.05" required className="settings-field mt-1" value={draft.temperature}
                onChange={(e) => setDraft({ ...draft, temperature: Number(e.target.value) })} /></label>
              <label className="block text-sm">Top-p<input type="number" min="0.01" max="1" step="0.01" required className="settings-field mt-1" value={draft.top_p}
                onChange={(e) => setDraft({ ...draft, top_p: Number(e.target.value) })} /></label>
            </div>
            <fieldset disabled={settings.data.embedding_locked} className="space-y-3">
              <legend className="settings-eyebrow">Paper retrieval embeddings</legend>
              <label className="block text-sm">Embedding model<input required className="settings-field mt-1" value={draft.embed_model}
                onChange={(e) => setDraft({ ...draft, embed_model: e.target.value })} /></label>
              <label className="block text-sm">Embedding dimensions<input type="number" min="1" max="16384" required className="settings-field mt-1" value={draft.embed_dim}
                onChange={(e) => setDraft({ ...draft, embed_dim: Number(e.target.value) })} /></label>
              <label className="block text-sm">Query instruction<textarea rows={3} className="settings-field mt-1" value={draft.embed_instruction}
                onChange={(e) => setDraft({ ...draft, embed_instruction: e.target.value })} /></label>
            </fieldset>
            <p className="settings-muted text-xs">{settings.data.embedding_locked
              ? "Embedding identity is locked for this index. A different model/dimension/instruction needs a separate index or explicit rebuild; existing vectors will not be silently mixed."
              : "Set the model’s actual output dimensions before indexing. Once initialized, the index’s embedding identity is locked."}</p>
            <label className="block text-sm">Reranking<select className="settings-field mt-1" value={draft.rerank_provider}
              onChange={(e) => setDraft({ ...draft, rerank_provider: e.target.value as Configuration["rerank_provider"] })}>
              <option value="off">Off — no native local reranker configured</option><option value="lmstudio">LM Studio</option>
            </select></label>
             {draft.rerank_provider === "lmstudio" && <>
               <label className="block text-sm">Reranking model<input required className="settings-field mt-1" value={draft.rerank_model}
                 onChange={(e) => setDraft({ ...draft, rerank_model: e.target.value })} /></label>
               <label className="block text-sm">Reranking concurrency<select className="settings-field mt-1" aria-label="Reranking concurrency" value={draft.rerank_concurrency}
                 onChange={(e) => setDraft({ ...draft, rerank_concurrency: Number(e.target.value) })}>
                 <option value={2}>2 parallel requests (original default)</option><option value={1}>1 request — serial compatibility mode</option>
               </select></label>
               <p className="settings-muted text-xs">Use serial mode if your LM Studio server rejects simultaneous reranking requests. This does not disable reranking or change the embedding index.</p>
             </>}
            <button type="submit" className="settings-button">{busy ? "Saving…" : "Save model configuration"}</button>
            {dirty && <button type="button" className="settings-button ml-2" onClick={() => { setDraft(null); setError(""); setNotice(""); }}>Discard unsaved edits</button>}
          </fieldset>
        </form>
       </details>
       <div className="space-y-2 text-xs">
         <p className="settings-muted">Explicit retrieval tests use the <strong>running</strong> configuration and fixed short text, not library passages. Model discovery alone does not verify inference. Pending saved configuration still needs a restart.</p>
         <div className="flex flex-wrap gap-2">{(["embeddings", "reranker"] as const).map((target) =>
           <button key={target} className="settings-button" disabled={busy || !settings.data!.editable || (target === "reranker" && settings.data!.running.rerank_provider !== "lmstudio")}
             onClick={async () => {
               if (!window.confirm(`Send a small fixed-text ${target} inference test to the running model server?`)) return;
               setBusy(true); setError(""); setNotice("");
               try {
                 const result = await post<{ message: string }>("/settings/models/test", { target, confirmed: true });
                 setNotice(result.message);
               } catch (e) { setError(e instanceof Error ? e.message : String(e)); }
               finally { setBusy(false); }
             }}>Test {target === "embeddings" ? "retrieval embeddings" : "retrieval reranker"}</button>)}</div>
       </div>
      <p className="settings-muted text-xs">Journal matching uses its separate {settings.data.journal_embedding.model} encoder ({settings.data.journal_embedding.dimensions} dimensions, {settings.data.journal_embedding.provider}). Paper-retrieval models never replace it.</p>
    </>}
    {error && <p role="alert" className="text-sm" style={{ color: "var(--danger)" }}>{error}</p>}
    {notice && <p role="status" className="text-sm">{notice}</p>}
  </section>;
}
