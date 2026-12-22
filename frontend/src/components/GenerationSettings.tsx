import { useEffect, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { api, post, put } from "../api";
import { setGenerationModel } from "../modelPreference";
import { alibabaEndpoints, generationRequest, type GenerationProfile, type GenerationSettingsResponse } from "../lib/generationSettings";
import { NAVIGATION_REQUEST } from "../lib/navigationGuard";

export default function GenerationSettings({hosted = false}: {hosted?: boolean} = {}) {
  const client = useQueryClient();
  const settings = useQuery({ queryKey: ["generation-settings"], queryFn: () => api<GenerationSettingsResponse>("/settings/generation") });
  const [draft, setDraft] = useState<GenerationProfile | null>(null);
  const [key, setKey] = useState("");
  const [clear, setClear] = useState(false);
  const [remember, setRemember] = useState(false);
  const [dirty, setDirty] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [models, setModels] = useState<string[]>([]);
  useEffect(() => {
    if (dirty || !settings.data) return;
    const selected = settings.data.profiles.find((p) => p.profile.provider === (draft?.provider ?? settings.data.active_provider));
    if (selected) { setDraft(selected.profile); setRemember(selected.remember_key); }
  }, [settings.data, dirty, draft?.provider]);
  useEffect(() => {
    if (!dirty && !busy) return;
    const leave = (event: Event) => { if (busy || !window.confirm("Discard unsaved generation-provider settings?")) event.preventDefault(); };
    const unload = (event: BeforeUnloadEvent) => event.preventDefault();
    window.addEventListener(NAVIGATION_REQUEST, leave); window.addEventListener("beforeunload", unload);
    return () => { window.removeEventListener(NAVIGATION_REQUEST, leave); window.removeEventListener("beforeunload", unload); };
  }, [dirty, busy]);
  const selected = settings.data?.profiles.find((p) => p.profile.provider === draft?.provider);
  const cloud = draft?.provider !== "lmstudio";
  const editable = settings.data?.editable === true;
  function change(part: Partial<GenerationProfile>) { setDraft((old) => old && { ...old, ...part }); setDirty(true); setNotice(""); }
  async function act(work: () => Promise<void>) {
    setBusy(true); setError(""); setNotice("");
    try { await work(); } catch (e) { setError(e instanceof Error ? e.message : String(e)); }
    finally { setBusy(false); }
  }
  return <section className="settings-section space-y-3" aria-labelledby="generation-heading">
    <h2 id="generation-heading">Generation provider &amp; Cloud APIs</h2>
    <p className="settings-muted text-sm">Choose where answers are generated. Cloud generation does not change your paper embedding index, LM Studio retrieval connection, or journal encoder.</p>
    {settings.isPending && <p role="status" className="text-sm">Loading generation providers…</p>}
    {settings.isError && <p role="alert" className="text-sm">{settings.error.message}</p>}
    {settings.data && draft && <form onSubmit={(e) => {
      e.preventDefault();
      void act(async () => {
        const result = await put<GenerationSettingsResponse>("/settings/generation", generationRequest(draft, key, clear, remember));
        setKey(""); setClear(false); setDirty(false);
        const persisted = await setGenerationModel("");
        client.setQueryData(["generation-settings"], result);
        await client.invalidateQueries({ queryKey: ["rag-models"] });
        setNotice(`Provider saved and applied. New requests use ${selected?.label ?? draft.provider}. Any running findings batch stops after the current passage.${persisted ? "" : " The model override could only be cleared for this session."}`);
      });
    }}>
      {hosted && <p className="mb-3 text-sm">Your plan uses {draft.model} on Altare. Choose when LabUI may send research context below.</p>}
      <p className="mb-3 text-xs" hidden={hosted}>Active provider: <strong>{settings.data.profiles.find((p) => p.profile.provider === settings.data!.active_provider)?.label}</strong></p>
      {!editable && <p className="mb-3 text-xs">Read-only: API credentials are configured only in an independent writable workspace, never in the live web installation.</p>}
      <fieldset disabled={!editable || busy} className="space-y-3 disabled:opacity-60">
        <div hidden={hosted}><label className="block text-sm">Generation provider
          <select className="settings-field mt-1" aria-label="Generation provider" value={draft.provider} onChange={(e) => {
            if (dirty && !window.confirm("Discard unsaved generation-provider settings?")) return;
            const next = settings.data!.profiles.find((p) => p.profile.provider === e.target.value)!;
            setDraft(next.profile); setRemember(next.remember_key); setKey(""); setClear(false); setDirty(false); setModels([]); setNotice(""); setError("");
          }}>
            {settings.data.profiles.map((p) => <option key={p.profile.provider} value={p.profile.provider}>{p.label}{p.profile.provider === "alibaba" ? " — regular API" : ""}</option>)}
          </select>
        </label>
        <label className="block text-sm">{cloud ? "API base URL" : "LM Studio generation endpoint"}
          <input className="settings-field mt-1" type="url" required aria-label="Generation API base URL" value={draft.base_url} readOnly={!cloud}
            onChange={(e) => change({ base_url: e.target.value })} placeholder="https://your-provider.example/v1" />
        </label>
        {!cloud && <p className="settings-muted text-xs">The local endpoint follows the LM Studio/retrieval configuration below. Changing that connection still requires reopening the app.</p>}
        {draft.provider === "alibaba" && <div className="space-y-2 text-xs">
          <div className="flex flex-wrap gap-2">{alibabaEndpoints.map(([label, url]) => <button key={url} type="button" className="settings-button" onClick={() => change({ base_url: url })}>{label}</button>)}</div>
          <p className="settings-muted">Your API key, workspace, region and billing plan must match the endpoint. Workspace-dedicated regular API endpoints may be entered directly.</p>
          <p style={{ color: "var(--warn)" }}>Alibaba Token Plan / Coding Plan subscriptions support coding tools and approved agents, but explicitly exclude custom application backends such as LabUI. Use regular DashScope API billing here.</p>
          <a className="underline" href="https://www.alibabacloud.com/help/en/model-studio/base-url" target="_blank" rel="noreferrer">Alibaba endpoint and plan documentation ↗</a>
        </div>}
        {cloud && <>
          <p className="settings-muted text-xs">{draft.provider === "openai" ? "OpenAI API billing and API keys are separate from ChatGPT subscriptions." :
            draft.provider === "anthropic" ? "Anthropic API billing and API keys are separate from Claude chat subscriptions." :
            "Use a provider API key, not a chat-product login or subscription cookie. HTTPS is required except for explicit loopback gateways."}</p>
          <label className="block text-sm">API key
            <input className="settings-field mt-1 font-mono" type="password" aria-label="Cloud API key" autoComplete="off" spellCheck={false}
              value={key} onChange={(e) => { setKey(e.target.value); setClear(false); setDirty(true); setNotice(""); }}
              placeholder={selected?.key_present ? "Key already configured — leave blank to keep it" : "Enter your provider API key"} />
          </label>
          <p className="settings-muted text-xs">Key status: {selected?.credential_storage === "local_file" ? "remembered in the local private credential file" :
            selected?.credential_storage === "session" ? "available for this engine session only" : "not configured"}. Existing keys are never sent back to this form.</p>
          <label className="flex items-start gap-2 text-xs"><input className="mt-0.5" type="checkbox" checked={remember} onChange={(e) => { setRemember(e.target.checked); setDirty(true); }} />
            Remember API key on this device. The local credential file is not encrypted; protect app data and backups. Otherwise re-enter it after quitting.</label>
          {selected?.key_present && <label className="flex items-center gap-2 text-xs"><input type="checkbox" aria-label="Clear saved API key" checked={clear}
            onChange={(e) => { setClear(e.target.checked); setKey(""); setDirty(true); }} />Clear this provider’s key when saving (disconnects it; no silent fallback).</label>}
        </>}
        <label className="block text-sm">Default model ID
          <input className="settings-field mt-1 font-mono" aria-label="Provider model ID" required={cloud && !clear} value={draft.model} list="provider-model-ids"
            onChange={(e) => change({ model: e.target.value })} placeholder={cloud ? "Enter an exact text-generation model ID" : "Auto-select a local model"} />
          <datalist id="provider-model-ids">{models.map((id) => <option key={id} value={id} />)}</datalist>
        </label>
        <div className="flex flex-wrap gap-2 text-xs">
          <button type="button" className="settings-button" onClick={() => void act(async () => {
            const result = await post<{ models: string[]; note: string }>("/settings/generation/models", generationRequest(draft, key, clear, remember));
            setModels(result.models); setNotice(`${result.models.length} model IDs returned. ${result.note}`);
          })}>Discover provider models</button>
          <button type="button" className="settings-button" disabled={!draft.model.trim() || clear} onClick={() => {
            if (!window.confirm("Send the fixed prompt “Reply with OK.” to this model? This may incur a small API charge. No library text is included.")) return;
            void act(async () => {
              const result = await post<{ message: string }>("/settings/generation/test", { settings: generationRequest(draft, key, clear, remember), confirmed: true });
              setNotice(result.message);
            });
          }}>Test model (may incur a charge)</button>
        </div>
        <p className="settings-muted text-xs">Discovery is optional; enter a model ID manually if the service has no catalogue. A successful list/test does not prove every model feature or structured-output format works.</p>
        </div>
        {!cloud && <label className="block text-sm">Maximum output tokens
          <input type="number" min="64" max="65536" required className="settings-field mt-1" value={draft.max_output_tokens}
            onChange={(e) => change({ max_output_tokens: Number(e.target.value) })} />
          <span className="settings-muted text-xs">Allow room for the question and retrieved passages within the model’s context window.</span>
        </label>}
        {cloud && <>
          <label className="flex items-start gap-2 text-sm"><input className="mt-1" type="checkbox" aria-label="Allow cloud research context" checked={draft.allow_cloud_context}
            onChange={(e) => change({ allow_cloud_context: e.target.checked })} />
            I allow prompts, retrieved paper excerpts and active document context to be sent to this provider when I ask a question. Its billing and data-retention policies apply.</label>
          <label className="flex items-start gap-2 text-sm"><input className="mt-1" type="checkbox" aria-label="Allow cloud findings extraction" checked={draft.allow_background}
            onChange={(e) => change({ allow_background: e.target.checked })} />
            Also allow manually started findings-extraction batches to send passages to this provider (potentially many billed requests). Off by default.</label>
          <details className="text-xs">
            <summary className="cursor-pointer">Cloud generation limits &amp; compatibility</summary>
            <div className="mt-3 space-y-3">
              <label className="block">Maximum output tokens<input type="number" min="64" max="65536" required className="settings-field mt-1" value={draft.max_output_tokens}
                onChange={(e) => change({ max_output_tokens: Number(e.target.value) })} /></label>
              <label className="flex gap-2"><input type="checkbox" checked={draft.send_sampling} onChange={(e) => change({ send_sampling: e.target.checked })} />
                Send custom sampling settings from retrieval configuration. Leave off for models that reject temperature/top-p.</label>
              {draft.provider !== "anthropic" && <label className="block">Structured findings output<select className="settings-field mt-1" value={draft.structured_output}
                onChange={(e) => change({ structured_output: e.target.value as GenerationProfile["structured_output"] })}>
                <option value="json_schema">Strict JSON schema (model support required)</option>
                <option value="json_object">JSON object with schema in prompt (locally validated)</option>
              </select></label>}
            </div>
          </details>
        </>}
        <div className="flex flex-wrap gap-2 pt-2">
          <button className="settings-button" type="submit">{busy ? "Working…" : "Save and use provider"}</button>
          <button className="settings-button" type="button" disabled={!dirty} onClick={() => {
            if (selected) { setDraft(selected.profile); setRemember(selected.remember_key); }
            setKey(""); setClear(false); setDirty(false); setError(""); setNotice("Unsaved provider changes discarded.");
          }}>Discard provider changes</button>
        </div>
      </fieldset>
    </form>}
    {error && <p role="alert" className="text-sm" style={{ color: "var(--danger)" }}>{error}</p>}
    {notice && <p role="status" className="text-sm">{notice}</p>}
  </section>;
}
