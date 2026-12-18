import { expect, it } from "vitest";
import { paperReaderHref } from "./paperLinks";
it("encodes identifiers and carries the source page to the reader", () => {
  expect(paperReaderHref("paper_a", 3)).toBe("/research/paper/paper_a/view?page=3");
  expect(paperReaderHref("A / B?")).toBe("/research/paper/A%20%2F%20B%3F/view?page=1");
});
it("does not propagate invalid page numbers", () => {
  for (const page of [null, undefined, 0, -1, NaN, Infinity])
    expect(paperReaderHref("paper_a", page)).toBe("/research/paper/paper_a/view?page=1");
  expect(paperReaderHref("paper_a", 2.5)).toBe("/research/paper/paper_a/view?page=2");
});
