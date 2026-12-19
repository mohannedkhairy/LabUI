export type GenerationProvider = "lmstudio" | "openai" | "anthropic" | "alibaba" | "openai_compatible";
export interface GenerationProfile {
  provider: GenerationProvider;
  base_url: string;
  model: string;
  max_output_tokens: number;
  send_sampling: boolean;
  structured_output: "json_schema" | "json_object";
  allow_cloud_context: boolean;
  allow_background: boolean;
}
export interface PublicProfile {
  profile: GenerationProfile;
  label: string;
  key_present: boolean;
  credential_storage: "none" | "session" | "local_file";
  remember_key: boolean;
}
export interface GenerationSettingsResponse {
  active_provider: GenerationProvider;
  editable: boolean;
  profiles: PublicProfile[];
  credential_note: string;
}
export function generationRequest(profile: GenerationProfile, apiKey: string, clear: boolean, remember: boolean) {
  return { profile, api_key: apiKey.trim() || null, clear_key: clear, remember_key: remember, activate: true };
}
export const alibabaEndpoints = [
  ["Singapore", "https://dashscope-intl.aliyuncs.com/compatible-mode/v1"],
  ["China (Beijing)", "https://dashscope.aliyuncs.com/compatible-mode/v1"],
  ["US (Virginia)", "https://dashscope-us.aliyuncs.com/compatible-mode/v1"],
] as const;
