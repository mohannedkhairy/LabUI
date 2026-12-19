import { expect, it } from "vitest";
import { initialSelection } from "./PlannerPage";

it("opens a specific saved task or experiment even when the ID contains a colon", () => {
  for (const kind of ["task", "experiment"]) {
    expect(initialSelection(new URLSearchParams("?open=" + kind + "%3Asample%3A1%26a")))
      .toEqual({kind, id:"sample:1&a"});
  }
});

it("does not turn a malformed open link into a new record", () => {
  for (const open of ["experiment:", "task: ", "other:42", "task"]) {
    expect(initialSelection(new URLSearchParams({open, new:"task"}))).toBeNull();
  }
  expect(initialSelection(new URLSearchParams("?new=experiment&date=2026-12-01")))
    .toEqual({kind:"experiment", date:"2026-12-01"});
});
