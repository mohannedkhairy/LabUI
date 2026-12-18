import { describe, expect, it, vi } from "vitest";
import { citationContext, citationIndex, completionQueue } from "./writingCitations";

describe("Manuscript citations", () => {
  it("replaces the full token at the cursor including a suffix", () => {
    expect(citationContext("@", 1)).toEqual({ query:"", start:0, end:1 });
    expect(citationContext("See @x-y_2.", 6)).toEqual({ query:"x", start:4, end:10 });
    expect(citationContext("(@研究)", 3)?.query).toBe("研");
    for (const s of ["x@y", "ü@y", "@@x", "`@ex", "\\@x", ".@no", "-@no"]) expect(citationContext(s, s.length)).toBeNull();
  });
  it("resolves exact aliases to one record without shadowing another paper ID", () => {
    const paper = { n:1, paper_id:"p", citation_key:"cai2024", aliases:["old_cai","p2"] };
    const index = citationIndex([paper,{ n:2, paper_id:"p2" }]);
    expect(index.get("old_cai")).toBe(paper);
    expect(index.get("cai2024")).toBe(paper);
    expect(index.get("old")).toBeUndefined();
    expect(index.get("p2")?.n).toBe(2);
  });
  it("debounces, aborts and ignores stale success and stale errors", async () => {
    vi.useFakeTimers();
    try {
      const load = vi.fn((_q:string, _s:AbortSignal) => new Promise<[]>(() => {}));
      let reject!: (e: Error) => void;
      const first = new Promise<[]>((_, r) => { reject = r; });
      const next = Promise.resolve<[]>([]);
      load.mockReturnValueOnce(first).mockReturnValueOnce(next);
      const queue = completionQueue(load);
      const show = vi.fn(), fail = vi.fn();
      queue.schedule("", show, fail);
      queue.schedule("c", show, fail);
      await vi.advanceTimersByTimeAsync(120);
      queue.schedule("ca", show, fail);
      expect(load.mock.calls[0][1].aborted).toBe(true);
      await vi.advanceTimersByTimeAsync(120);
      reject(new Error("late"));
      await vi.runAllTimersAsync();
      expect(show).toHaveBeenCalledTimes(1);
      expect(fail).not.toHaveBeenCalled();
    } finally { vi.useRealTimers(); }
  });
});
