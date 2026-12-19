import { expect, it } from "vitest";
import { maintenanceRequest } from "./UploadPage";

it("routes maintenance actions separately and confirms only repair or rebuild", () => {
  expect(maintenanceRequest("retry")).toEqual({ path: "/rag/ingest/run", body: { retry_failed: true }, confirmation: "" });
  expect(maintenanceRequest("scan")).toEqual({ path: "/rag/ingest/run", body: {}, confirmation: "" });
  expect(maintenanceRequest("rebuild", 12)).toEqual({
    path: "/rag/ingest/run?force=true", body: {}, confirmation: expect.stringContaining("Recompute all 12 passage embeddings"),
  });
  const ocr = maintenanceRequest("ocr");
  expect(ocr.path).toBe("/rag/reprocess-garbled");
  expect(ocr.body).toEqual({});
  expect(ocr.confirmation).toContain("original PDFs, metadata and saved clips will be kept");
});
