/** Canonical reader links preserve provenance pages and safely encode IDs. */
export function paperReaderHref(id: string, page?: number | null): string {
  const p = page != null && Number.isFinite(page) && page >= 1 ? Math.floor(page) : 1;
  return `/research/paper/${encodeURIComponent(id)}/view?page=${p}`;
}
