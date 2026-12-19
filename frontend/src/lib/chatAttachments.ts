import { upload } from "../api";

export interface Attachment {
  filename: string;
  text: string;
}

export async function readAttachment(file: File): Promise<Attachment> {
  if (file.size > 50 * 1024 * 1024) throw new Error("Choose a file up to 50 MB.");
  if (!/\.(pdf|txt|md|csv|tsv|json)$/i.test(file.name)) throw new Error("Choose a PDF or text document.");
  const data = new FormData();
  data.append("file", file);
  const result = await upload<Attachment & { type: string }>("/rag/upload", data);
  if (result.type !== "document" || !result.text?.trim() || result.text.includes("\0")) {
    throw new Error("No readable text found. For a scanned paper, use Add papers to run OCR.");
  }
  return { filename: file.name, text: result.text };
}

export function attachmentContext(files: Attachment[], scoped: boolean) {
  if (!files.length) return undefined;
  if (scoped) throw new Error("Clear the graph scope before attaching documents.");
  return files.map(f => "[" + f.filename.replace(/[\r\n\[\]]/g, " ") + "]\n" + f.text).join("\n\n");
}
