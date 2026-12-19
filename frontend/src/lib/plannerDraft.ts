export type Fields = Record<string, string>;
export type PlannerDraft = { base: string; fields: Fields };
export type Recovery = { revision: string; draft: PlannerDraft | null };

// Serialize recovery requests, including the final cleanup after a save.
export function recoveryQueue(initial: Recovery, write: (value: Recovery) => Promise<{revision: string}>) {
  let current = initial;
  let pending = Promise.resolve();
  return (draft: PlannerDraft | null) => {
    const request = pending.then(async () => {
      if (current.draft === draft) return;
      const { revision } = await write({ revision: current.revision, draft });
      current = { revision, draft };
    });
    pending = request.catch(() => {});
    return request;
  };
}

export function recoverFields(initial: Fields, draft?: PlannerDraft | null): Fields {
  if (!draft) return initial;
  return Object.fromEntries(Object.keys(initial).map(key => [key, draft.fields[key] ?? initial[key]]));
}
