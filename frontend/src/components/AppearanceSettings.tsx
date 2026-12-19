import { fonts, palettes, setAppearance, useAppearance, type Appearance } from "../appearance";
import { useState } from "react";

export default function AppearanceSettings() {
  const state = useAppearance();
  const [warning, setWarning] = useState("");
  async function choose(change: Partial<Appearance>) {
    setWarning(await setAppearance(change) ? "" : "Applied for this session, but preference storage is unavailable; this choice may not survive a restart.");
  }
  return <section className="settings-section" aria-labelledby="appearance-heading">
    <h2 id="appearance-heading">Appearance</h2>
    <p className="settings-muted text-sm">LabUI’s themes, fonts and backgrounds. Changes apply immediately and are saved in this app, separately from the web edition.</p>
    <div className="settings-eyebrow">Mode</div>
    <div className="flex flex-wrap gap-2" role="group" aria-label="Mode">
      {(["light", "dark", "system"] as const).map((mode) => <button key={mode} className="settings-choice capitalize"
        aria-pressed={state.mode === mode} onClick={() => choose({ mode })}>{mode}</button>)}
    </div>
    <div className="settings-eyebrow">Theme</div>
    <div className="grid gap-2 sm:grid-cols-2" role="group" aria-label="Theme">
      {Object.entries(palettes).map(([key, palette]) => <button key={key} className="settings-choice flex items-center gap-3"
        aria-pressed={state.palette === key} onClick={() => choose({ palette: key as Appearance["palette"] })}>
        <span className="flex shrink-0 overflow-hidden rounded border border-neutral-300" aria-hidden="true">
          {palette.swatch.map((color, index) => <i key={index} style={{ background: color }} className="h-7 w-3" />)}
        </span>
        <span><span className="block text-sm font-semibold">{palette.label}</span><span className="settings-muted block text-xs">{palette.blurb}</span></span>
      </button>)}
    </div>
    <div className="settings-eyebrow">Fonts</div>
    <div className="grid gap-2 sm:grid-cols-2" role="group" aria-label="Fonts">
      {Object.entries(fonts).map(([key, font]) => <button key={key} className="settings-choice flex items-center gap-3"
        aria-pressed={state.font === key} onClick={() => choose({ font: key as Appearance["font"] })}>
        <span className="w-10 shrink-0 text-3xl" style={{ fontFamily: font.display }} aria-hidden="true">Aa</span>
        <span className="min-w-0"><span className="block text-sm font-semibold" style={{ fontFamily: font.sans }}>{font.label}</span>
          <span className="settings-muted block text-xs">{font.blurb}</span></span>
      </button>)}
    </div>
    <div className="settings-eyebrow">Background</div>
    <div className="flex flex-wrap gap-2" role="group" aria-label="Background">
      {([["grid", "Graph paper"], ["dots", "Dots"], ["plain", "Plain"]] as const).map(([bg, label]) => <button
        key={bg} className="settings-choice" aria-pressed={state.bg === bg} onClick={() => choose({ bg })}>{label}</button>)}
    </div>
    {warning && <p role="status" className="mt-3 text-sm">{warning}</p>}
  </section>;
}
