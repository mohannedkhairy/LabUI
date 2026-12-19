import { afterEach, describe, expect, it, vi } from "vitest";
import { api, authHeaders, fileUrl, patch, post, upload } from "./api";

afterEach(() => vi.unstubAllGlobals());

function setup(token?: string) {
  vi.stubGlobal("window", { __LABUI__: token ? { token } : undefined });
  const fetch = vi.fn().mockResolvedValue(new Response('{"ok":true}', {
    headers: { "Content-Type": "application/json" },
  }));
  vi.stubGlobal("fetch", fetch);
  return fetch;
}

describe("shared API access", () => {
  it("sends the same bearer header for desktop reads and writes", async () => {
    const fetch = setup("per-launch-token");
    await api("/ready");
    expect(fetch.mock.calls[0][1].headers).toEqual(authHeaders());
    fetch.mockResolvedValueOnce(new Response("{}"));
    await patch("/equipment/id", { name: "Microscope" });
    expect(fetch.mock.calls[1]).toEqual(["/api/equipment/id", {
      method: "PATCH",
      headers: { Authorization: "Bearer per-launch-token", "Content-Type": "application/json" },
      body: '{"name":"Microscope"}',
    }]);
  });

  it("keeps server-mode requests free of fabricated credentials", async () => {
    const fetch = setup();
    await api("/scout/status");
    expect(fetch.mock.calls[0][1].headers).toEqual({});
  });

  it("does not override multipart boundaries", async () => {
    const fetch = setup("token");
    const form = new FormData();
    form.append("caption", "Service report");
    await upload("/equipment/id/files", form);
    expect(fetch.mock.calls[0][1]).toEqual({
      method: "POST", headers: { Authorization: "Bearer token" }, body: form,
    });
  });

  it("surfaces write-gate explanations", async () => {
    const fetch = setup();
    fetch.mockResolvedValueOnce(new Response('{"detail":"writes disabled: adopt the library first"}', { status: 409 }));
    await expect(post("/scout/run", {})).rejects.toThrow("writes disabled: adopt the library first");
  });

  it("surfaces read errors without hiding the server detail", async () => {
    const fetch = setup();
    fetch.mockResolvedValueOnce(new Response('{"detail":"Published PDF not found"}', { status: 404 }));
    await expect(api("/submissions/id")).rejects.toThrow("Published PDF not found");
  });

  it("encodes private file tokens and preserves existing query parameters", () => {
    setup("a+b /");
    expect(fileUrl("/equipment/id/files/photo")).toBe("/api/equipment/id/files/photo?token=a%2Bb%20%2F");
    expect(fileUrl("/file?download=1")).toBe("/api/file?download=1&token=a%2Bb%20%2F");
    setup();
    expect(fileUrl("/file")).toBe("/api/file");
  });
});
