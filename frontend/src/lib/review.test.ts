import { expect, it } from "vitest";
import { reviewContent, reviewRect, type ReviewSnapshot } from "./review";
it("uses bottom-left normalized coordinates regardless of drawing direction", () => {
  const result = reviewRect({ x: .1, y: .2 }, { x: .5, y: .7 });
  expect(result.x).toBeCloseTo(.1); expect(result.y).toBeCloseTo(.3);
  expect(result.width).toBeCloseTo(.4); expect(result.height).toBeCloseTo(.5);
  expect(reviewRect({ x: .5, y: .7 }, { x: .1, y: .2 })).toEqual(reviewRect({ x: .1, y: .2 }, { x: .5, y: .7 }));
  expect(reviewRect({ x: -1, y: -1 }, { x: 3, y: 3 })).toEqual({ x: 0, y: 0, width: 1, height: 1 });
});
it("does not let server timestamps make a just-loaded snapshot dirty", () => {
  const snapshot = { paper_id: "paper", title: "Paper", revision: 4, opened_at: null, updated_at: null,
    marks: [{ id: "m", type: "rectangle", page: 1, rects: [], color: "#f4d75e", note: "caption", created_at: "server time" }],
    notes: [{ id: "n", page: 1, text: "Question", created_at: "server time" }] } as ReviewSnapshot;
  const content = reviewContent(snapshot);
  expect(JSON.stringify(content)).not.toContain("server time");
  expect(content.notes[0].id).toBe("n");
  expect(content.marks[0].id).toBe("m");
});
