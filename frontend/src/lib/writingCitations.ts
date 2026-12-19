export interface Citation {
  paper_id: string | null;
  citation_key?: string | null;
  aliases?: string[];
  title?: string | null;
  authors?: string | null;
  year?: number | null;
  doi?: string | null;
  journal?: string | null;
}
export type Reference = Citation & { n: number };
export const citationKey = (c: Citation) => c.citation_key || c.paper_id || "";

export function citationIndex(rows: Reference[]) {
  const index = new Map<string, Reference>();
  // Exact keys take precedence over legacy spellings. Paper IDs are stable.
  for (const row of rows) for (const alias of row.aliases ?? []) index.set(alias, row);
  for (const row of rows) if (row.citation_key) index.set(row.citation_key, row);
  for (const row of rows) if (row.paper_id) index.set(row.paper_id, row);
  return index;
}

export function citationContext(line: string, ch: number) {
  const before = line.slice(0, ch);
  const match = before.match(/(?:^|[^\p{L}\p{M}\p{N}_.@\\-])@([\p{L}\p{M}\p{N}_-]*)$/u);
  if (!match || (before.match(/`/g)?.length ?? 0) % 2) return null;
  const suffix = line.slice(ch).match(/^[\p{L}\p{M}\p{N}_-]*/u)![0];
  return { query: match[1], start: ch - match[1].length - 1, end: ch + suffix.length };
}

// Abort work on every edit, blur or unmount. Ignore late responses even if
// the transport has already completed when abort() runs.
export function completionQueue(load: (query: string, signal: AbortSignal) => Promise<Citation[]>) {
  let timer: ReturnType<typeof setTimeout>;
  let active: AbortController | undefined;
  function cancel() {
    clearTimeout(timer);
    active?.abort();
  }
  function schedule(query: string, show: (rows: Citation[]) => void, fail: () => void) {
    cancel();
    const request = active = new AbortController();
    timer = setTimeout(async () => {
      try {
        const rows = await load(query, request.signal);
        if (!request.signal.aborted) show(rows);
      } catch {
        if (!request.signal.aborted) fail();
      }
    }, 120);
  }
  return { cancel, schedule };
}
