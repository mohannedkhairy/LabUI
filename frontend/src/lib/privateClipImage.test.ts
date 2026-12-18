import { afterEach, expect, it, vi } from "vitest";
import { privateClipImage } from "./privateClipImage";
afterEach(() => vi.unstubAllGlobals());
it("adds the launch token only to the exact local clip image endpoint", () => {
  vi.stubGlobal("window", { __LABUI__: { token: "private launch token" } });
  expect(privateClipImage("/api/rag/clips/20261211_test/image")).toBe("/api/rag/clips/20261211_test/image?token=private%20launch%20token");
  for (const url of ["https://other.example/api/rag/clips/test/image", "//other.example/api/rag/clips/test/image",
    "/api/rag/clips/test/image/../../other", "javascript:alert(1)", "/ordinary.png"])
    expect(privateClipImage(url)).toBe(url);
});
it("keeps browser/server clip links credential-free when there is no launch token", () => {
  vi.stubGlobal("window", {});
  expect(privateClipImage("/api/rag/clips/test/image")).toBe("/api/rag/clips/test/image");
});
