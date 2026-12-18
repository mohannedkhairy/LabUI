// Small display helpers shared by the M1 pages.

/** authors may be a JSON-list string ('["A","B"]') or a plain string. */
export function parseAuthors(raw?: string | null): string {
  const s = (raw ?? "").trim();
  if (!s) return "";
  if (s.startsWith("[")) {
    try {
      const arr: unknown = JSON.parse(s);
      if (Array.isArray(arr)) {
        const names = arr
          .map((a) =>
            typeof a === "string"
              ? a
              : a && typeof a === "object" && "name" in a
                ? String((a as { name: unknown }).name)
                : "",
          )
          .filter(Boolean);
        if (names.length) return names.join(", ");
      }
    } catch {
      /* not JSON — fall through to plain string */
    }
  }
  return s;
}

export function doiHref(doi?: string | null): string | null {
  const d = (doi ?? "").trim();
  if (!d) return null;
  return /^https?:\/\//i.test(d) ? d : `https://doi.org/${d}`;
}

export function dash(v?: string | number | null): string {
  return v == null || v === "" ? "—" : String(v);
}

export function pagesLabel(
  start?: number | null,
  end?: number | null,
): string {
  if (start != null && end != null && end !== start) return `pp. ${start}–${end}`;
  if (start != null) return `p. ${start}`;
  return "";
}

/** created_at/updated_at are unix epoch seconds. */
export function formatTime(ts?: number | null): string {
  if (ts == null || !Number.isFinite(ts)) return "";
  const d = new Date(ts * 1000);
  if (Number.isNaN(d.getTime())) return "";
  return d.toLocaleString(undefined, {
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });
}

export function truncate(s: string, n: number): string {
  return s.length > n ? `${s.slice(0, n - 1)}…` : s;
}