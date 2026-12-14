// Composer attachments: pure helpers and LOCAL text extraction.
//
// The core stages every file (src-tauri/src/attachments.rs): images are
// prepared there (downscaled JPEG) and shown through the asset protocol;
// documents are read back once (`readAttachment`) and their TEXT is
// extracted here with the libraries the preview pane already ships (pdf.js,
// mammoth, SheetJS), loaded on first use. The extracted text goes to the
// core with `chat_send`, which caps it and stores it with the message, so
// history can inline it or refer to it by id. Nothing leaves the computer
// except, later, inside the chat request itself.

import type { AttachmentInput, StagedAttachment } from "../core";
import type { AttachmentKind, MessageAttachment } from "../types";
import { loadPdfJs } from "../pdf/pdfjs";
import { scalarLength, trimDocumentWhitespace, wholePrefix, type ExtractedText } from "./textLimits";

/// Most files per message (mirrors `MAX_FILES_PER_MESSAGE` in the core).
export const MAX_ATTACHMENTS = 10;
/// Unicode scalars kept per document (mirrors `MAX_DOC_CHARS`).
export const MAX_DOC_CHARS = 50_000;
/// Largest sum of a message's original files (mirrors `MAX_TOTAL_BYTES`).
export const MAX_TOTAL_BYTES = 50 * 1024 * 1024;
/// Extracted characters kept per message (mirrors `MAX_TOTAL_DOC_CHARS`).
export const MAX_DOC_CHARS_PER_MESSAGE = 120_000;

/// A composer chip: a staged file and, for documents, its extracted text.
export interface PendingAttachment extends AttachmentInput {
  kind: AttachmentKind;
  name: string;
  size: number;
  previewPath: string | null;
  /// `reading` while a document's text is being extracted.
  status: "reading" | "ready";
}

/// Longest a document's text extraction may take before it is given up.
export const EXTRACTION_TIMEOUT_MS = 30_000;

/// `promise`, or a rejection with "timeout" after `ms`.
export function withTimeout<T>(promise: Promise<T>, ms: number): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error("timeout")), ms);
    promise.then(
      (value) => {
        clearTimeout(timer);
        resolve(value);
      },
      (err: unknown) => {
        clearTimeout(timer);
        reject(err);
      },
    );
  });
}

/// The `chat_send` payload of composer chips: staged ids, plus the
/// extracted text of documents.
export function attachmentPayload(items: readonly PendingAttachment[]): AttachmentInput[] {
  return items.map(({ kind, id, text, truncated, pdf_pages }) => {
    if (kind === "image" || kind === "zip") return { id };
    return { id, text: text ?? "", ...(truncated && { truncated }), ...(pdf_pages && { pdf_pages }) };
  });
}

/// A file the core just staged, as a chip: images are ready, documents
/// still have their text to read.
export function stagedAsPending(staged: StagedAttachment): PendingAttachment {
  return {
    id: staged.id,
    kind: staged.kind,
    name: staged.name,
    size: staged.size,
    previewPath: staged.preview_path,
    status: staged.kind === "image" || staged.kind === "zip" ? "ready" : "reading",
  };
}

/// The reason of a send the core refused for its files
/// (`attachments:<reason>`), or null for any other failure.
export function attachRefusal(err: unknown): string | null {
  const text = String(err);
  return text.startsWith("attachments:") ? text.slice("attachments:".length) : null;
}

/// Composer chips as message attachments (the just-sent bubble). Mirrors
/// the core's caps (per file, then per message) so the bubble already says
/// when only the beginning of a document is used.
export function pendingAsMessageAttachments(items: readonly PendingAttachment[]): MessageAttachment[] {
  let budget = MAX_DOC_CHARS_PER_MESSAGE;
  return items.map((item) => {
    let truncated = false;
    if (item.kind !== "image" && item.kind !== "zip") {
      const text = item.text ?? "";
      const limit = Math.min(MAX_DOC_CHARS, budget);
      const kept = wholePrefix(text, limit);
      truncated = !!item.truncated || kept.length < text.length;
      budget -= scalarLength(trimDocumentWhitespace(kept, "end"));
    }
    return { id: item.id, kind: item.kind, name: item.name, size: item.size, path: item.previewPath, truncated };
  });
}

/// Human size, e.g. "820 KB", "3,4 MB" (locale decimal separator).
export function formatSize(bytes: number, locale: string): string {
  if (bytes < 1024) return `${bytes} B`;
  const kb = bytes / 1024;
  if (kb < 1024) return `${Math.round(kb)} KB`;
  const mb = kb / 1024;
  return `${mb.toLocaleString(locale, { maximumFractionDigits: 1 })} MB`;
}

type ExtractedDocument = ExtractedText & Pick<AttachmentInput, "pdf_pages">;

async function pdfText(bytes: Uint8Array, max: number): Promise<ExtractedDocument> {
  const pdfjs = await loadPdfJs();
  const task = pdfjs.getDocument({ data: bytes.slice() });
  try {
    const doc = await task.promise;
    const pages: string[] = [];
    const starts: number[] = [];
    let length = 0;
    for (let n = 1; n <= doc.numPages && length <= max; n += 1) {
      const page = await doc.getPage(n);
      const content = await page.getTextContent();
      const pageText = content.items
        .map((item) => ("str" in item ? item.str + (item.hasEOL ? "\n" : "") : ""))
        .join("")
        .replace(/\u0000/g, "");
      const text = trimDocumentWhitespace(pageText, "both");
      // read_attachment counts Unicode scalars, including the two newlines between pages.
      if (n > 1) length += 2;
      starts.push(length);
      pages.push(text);
      length += scalarLength(text, max);
    }
    const raw = pages.some(Boolean) ? pages.join("\n\n") : "";
    const text = wholePrefix(raw, max);
    const kept = scalarLength(text);
    return {
      text,
      truncated: text.length < raw.length || pages.length < doc.numPages,
      pdf_pages: { count: doc.numPages, starts: starts.filter((start) => start < kept) },
    };
  } finally {
    void Promise.resolve(task.destroy()).catch(() => {});
  }
}

/// DOCX and spreadsheets are parsed in a Web Worker that is terminated
/// after `timeoutMs` (a zip bomb cannot hang the window). Without Worker
/// support (tests) they run inline.
async function inWorker(kind: "docx" | "sheet", bytes: Uint8Array, max: number, timeoutMs: number): Promise<ExtractedText> {
  if (typeof Worker === "undefined") {
    const core = await import("./extractCore");
    return withTimeout(core.extractInWorkerKinds(kind, bytes, max), timeoutMs);
  }
  const worker = new Worker(new URL("./extractWorker.ts", import.meta.url), { type: "module" });
  try {
    const reply = new Promise<ExtractedText>((resolve, reject) => {
      worker.onmessage = (event: MessageEvent<ExtractedText | null>) =>
        event.data ? resolve(event.data) : reject(new Error("extract"));
      worker.onerror = () => reject(new Error("extract"));
    });
    worker.postMessage({ kind, bytes, max });
    return await withTimeout(reply, timeoutMs);
  } finally {
    worker.terminate();
  }
}

/// The text of a staged document, extracted locally and capped for the core.
export async function extractDocument(
  kind: AttachmentKind,
  bytes: Uint8Array,
  max = MAX_DOC_CHARS,
  timeoutMs = EXTRACTION_TIMEOUT_MS,
): Promise<ExtractedDocument> {
  let text: string;
  let truncated = false;
  switch (kind) {
    case "pdf":
      return withTimeout(pdfText(bytes, max), timeoutMs);
    case "docx":
    case "sheet":
      ({ text, truncated } = await inWorker(kind, bytes, max, timeoutMs));
      break;
    case "zip":
    case "image":
      return { text: "", truncated: false };
    default:
      text = (await import("./extractCore")).decodeText(bytes);
  }
  const clean = text.replace(/\u0000/g, "");
  const kept = wholePrefix(clean, max);
  return { text: kept, truncated: truncated || kept.length < clean.length };
}

/// Image files on the clipboard (pasting a screenshot into the composer).
/// Only when the clipboard carries no meaningful text: Office and Excel put
/// both the text and a picture of it, and the text is what the user means.
export function clipboardImages(data: DataTransfer | null): File[] {
  if (!data) return [];
  const text = typeof data.getData === "function" ? data.getData("text/plain") : "";
  if (text.trim().length > 0) return [];
  return Array.from(data.files ?? []).filter((file) => file.type.startsWith("image/"));
}

function blobBytes(file: Blob): Promise<ArrayBuffer> {
  if (typeof file.arrayBuffer === "function") return file.arrayBuffer();
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(reader.result as ArrayBuffer);
    reader.onerror = () => reject(reader.error);
    reader.readAsArrayBuffer(file);
  });
}

/// Base64 of a file's bytes (pasted images travel to the core this way).
export async function fileToBase64(file: Blob): Promise<string> {
  const bytes = new Uint8Array(await blobBytes(file));
  let binary = "";
  const chunk = 0x8000;
  for (let i = 0; i < bytes.length; i += chunk) {
    binary += String.fromCharCode(...bytes.subarray(i, i + chunk));
  }
  return btoa(binary);
}

/// A name for a pasted image without one ("Pasted image.png").
export function pastedName(file: File, fallback: string): string {
  const name = file.name?.trim();
  if (name && name !== "image.png") return name;
  const ext = file.type.split("/")[1]?.replace("jpeg", "jpg") || "png";
  return `${fallback}.${ext}`;
}
