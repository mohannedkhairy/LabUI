// Shared by the WebUI and desktop. Only matched IFs leave the browser.
function rows(text) {
  const result = [];
  let row = [], field = "", quoted = false;
  for (let i = 0; i <= text.length; i++) {
    const c = text[i] ?? "\n";
    if (c === '"') {
      if (quoted && text[i + 1] === '"') { field += '"'; i++; }
      else quoted = !quoted;
    } else if (!quoted && (c === "," || c === "\n")) {
      row.push(field.trim());
      field = "";
      if (c === "\n") { result.push(row); row = []; }
    } else field += c;
  }
  if (quoted) throw Error("The JCR CSV has an unfinished quoted field.");
  return result;
}

function issn(value) {
  const id = (value || "").trim().toUpperCase();
  return /^\d{4}-?\d{3}[\dX]$/.test(id) ? id.replace("-", "") : "";
}

export function jcrChanges(text, journals) {
  const data = rows(text);
  const annual = /^(\d{4})\s+JIF$/i;
  const index = data.findIndex(r => r.some(c => annual.test(c)) && r.some(c => /^e?issn$/i.test(c)));
  if (index < 0) throw Error("Use a JCR CSV with ISSN or eISSN and a year-labeled JIF column such as 2025 JIF.");
  const header = data[index];
  const ids = header.flatMap((c, i) => /^e?issn$/i.test(c) ? [i] : []);
  const metrics = header.flatMap((c, i) => annual.test(c) ? [i] : []);
  if (metrics.length !== 1) throw Error("Export one JCR reporting year at a time.");
  const year = Number(header[metrics[0]].match(annual)[1]);
  if (year < 1997 || year >= new Date().getUTCFullYear()) throw Error("Invalid JCR reporting year.");
  const values = new Map();
  for (const row of data.slice(index + 1)) {
    if (row.length !== header.length) continue;
    const raw = row[metrics[0]];
    if (!/^\d+(\.\d+)?$/.test(raw) || !Number.isFinite(Number(raw))) continue;
    for (const column of ids) {
      const id = issn(row[column]);
      if (!id) continue;
      if (!values.has(id)) values.set(id, new Set());
      values.get(id).add(Number(raw));
    }
  }
  const changes = [];
  for (const j of journals) {
    const meta = JSON.parse(j.metadata_json || "{}");
    if (meta.active === false || meta.jcr_year > year) continue;
    const matches = new Set([j.issn_print, j.issn_electronic].flatMap(v => [...(values.get(issn(v)) || [])]));
    if (matches.size !== 1) continue;
    const [value] = matches;
    if (meta.jcr_year !== year || j.impact_factor !== value) changes.push({journal:j, value});
  }
  return {year, changes};
}

export async function importJcr(file, token) {
  const headers = token ? {Authorization: "Bearer " + token} : {};
  async function request(path, patch) {
    const response = await fetch(path, patch ? {
      method:"PATCH", headers:{...headers, "Content-Type":"application/json"}, body:JSON.stringify(patch),
    } : {headers, cache:"no-store"});
    if (!response.ok) throw Error("Could not access the journal registry.");
    return response.json();
  }
  const {year, changes} = jcrChanges(await file.text(), await request("/api/journals"));
  if (!changes.length) return "No new, unambiguous JIF values matched active journals by ISSN.";
  const preview = changes.map(({journal:j, value}) => j.name + "   " + (j.impact_factor ?? "—") + " → " + value);
  if (!window.confirm("Apply " + changes.length + " Journal Impact Factors from JCR " + year + "?\n\n" +
      preview.join("\n") + "\n\nOnly import an official Clarivate export.")) return "Import canceled.";
  const failed = [];
  for (const {journal:j, value} of changes) {
    const path = "/api/journals/" + encodeURIComponent(j.id) + "/edit";
    try {
      const live = await request(path);
      if (live.inactive || live.impact_factor !== j.impact_factor || live.issn_print !== j.issn_print ||
          live.issn_electronic !== j.issn_electronic || live.name !== j.name) {
        failed.push(j.name);
        continue;
      }
      await request(path, {base_revision:live.revision, impact_factor:value, jcr_year:year});
    } catch { failed.push(j.name); }
  }
  return "JCR " + year + " · Updated " + (changes.length - failed.length) + " of " + changes.length +
    " matches." + (failed.length ? " Check and retry these journals – " + failed.join(", ") : "");
}
