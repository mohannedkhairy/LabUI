// Bundle PDF.js resources locally; the reader must never depend on a CDN.
import { cp, mkdir, copyFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { dirname, resolve } from "node:path";
const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const source = dirname(fileURLToPath(import.meta.resolve("pdfjs-dist/package.json")));
const target = resolve(root, "public/pdfjs");
await mkdir(target, { recursive: true });
for (const dir of ["cmaps", "standard_fonts", "wasm"])
  await cp(resolve(source, dir), resolve(target, dir), { recursive: true });
await copyFile(resolve(source, "LICENSE"), resolve(target, "LICENSE"));
