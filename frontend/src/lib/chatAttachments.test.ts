import { afterEach, expect, it, vi } from "vitest";
import { attachmentContext, readAttachment } from "./chatAttachments";

afterEach(() => vi.unstubAllGlobals());

it("extracts ephemeral text using the authenticated attachment route only", async () => {
  const fetch = vi.fn().mockResolvedValue(Response.json({ type:"document", text:"evidence" }));
  vi.stubGlobal("window", { __LABUI__: { token:"fixture" } });
  vi.stubGlobal("fetch", fetch);
  const doc = await readAttachment(new File(["evidence"], "one.md"));
  expect(fetch).toHaveBeenCalledTimes(1);
  expect(fetch.mock.calls[0][0]).toBe("/api/rag/upload");
  expect(fetch.mock.calls[0][1].headers.Authorization).toBe("Bearer fixture");
  expect(attachmentContext([doc, { filename:"two.txt", text:"more" }], false)).toBe("[one.md]\nevidence\n\n[two.txt]\nmore");
  expect(() => attachmentContext([doc], true)).toThrow("graph scope");
  expect(attachmentContext([], true)).toBeUndefined();
});

it("rejects blank extraction and unsupported formats before generation", async () => {
  vi.stubGlobal("window", {});
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(Response.json({ type:"document", text:"  " })));
  await expect(readAttachment(new File([], "scan.pdf"))).rejects.toThrow("OCR");
  await expect(readAttachment(new File([], "image.png"))).rejects.toThrow("PDF or text");
  expect(fetch).toHaveBeenCalledTimes(1);
});
