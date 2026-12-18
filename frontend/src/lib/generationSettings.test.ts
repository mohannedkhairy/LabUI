import { expect, it } from "vitest";
import { alibabaEndpoints, generationRequest, type GenerationProfile } from "./generationSettings";
const profile: GenerationProfile = { provider: "openai", base_url: "https://api.openai.com/v1",
  model: "fixture-model", max_output_tokens: 4096, structured_output: "json_schema",
  send_sampling: false, allow_cloud_context: false, allow_background: false };
it("does not invent credentials or cloud/background consent when constructing settings", () => {
  const value = generationRequest(profile, "", false, false);
  expect(value.api_key).toBeNull();
  expect(value.remember_key).toBe(false);
  expect(value.profile.allow_cloud_context).toBe(false);
  expect(value.profile.allow_background).toBe(false);
});
it("uses a newly entered key only in the explicit request, without mutating the profile", () => {
  const original = JSON.stringify(profile);
  expect(generationRequest(profile, " fixture-key ", false, true).api_key).toBe("fixture-key");
  expect(JSON.stringify(profile)).toBe(original);
  expect(original).not.toContain("fixture-key");
});
it("offers regular Alibaba region APIs, not coding-tool-only subscription endpoints", () => {
  for (const [, url] of alibabaEndpoints) {
    expect(url).toMatch(/^https:\/\/dashscope(?:-intl|-us)?\.aliyuncs\.com\/compatible-mode\/v1$/);
    expect(url).not.toContain("token-plan");
    expect(url).not.toContain("coding");
  }
});
