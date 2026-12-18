import { fileUrl } from "../api";
/** Authenticate only our exact private image route, never an external URL.
 * Notes keep portable paths on disk, not ephemeral desktop credentials. */
export function privateClipImage(src: string): string {
  return /^\/api\/rag\/clips\/[\w-]+\/image$/.test(src) ? fileUrl(src.slice(4)) : src;
}
