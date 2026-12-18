import { expect, it } from "vitest";
import { recoverFields, recoveryQueue, type Recovery } from "./plannerDraft";

it("restores only form fields and keeps deliberate blank values", () => {
  const draft = { base:"rev", fields: { notes_md:"", observations:"α", revision:"other" } };
  expect(recoverFields({name:"Run",notes_md:"old", observations:""},draft))
    .toEqual({name:"Run",notes_md:"",observations:"α"});
});

it("serializes pending edits before removal and uses acknowledged revisions", async () => {
  const writes: Recovery[] = [];
  const save = recoveryQueue({revision:"0",draft:null}, async value => {
    writes.push(value);
    return {revision:String(writes.length)};
  });
  await Promise.all([save({base:"a",fields:{text:"a"}}), save({base:"a",fields:{text:"b"}}), save(null)]);
  expect(writes.map(w=>[w.revision,w.draft?.fields.text])).toEqual([["0","a"],["1","b"],["2",undefined]]);
});

it("does not accept a failed write or erase another window's copy", async () => {
  let calls=0;
  const save = recoveryQueue({revision:"0",draft:null}, async () => { calls++; throw Error("Conflict"); });
  await expect(save({base:"a",fields:{text:"a"}})).rejects.toThrow("Conflict");
  await save(null);
  expect(calls).toBe(1);
});
