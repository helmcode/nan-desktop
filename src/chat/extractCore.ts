// Document text extraction that may run inside a Web Worker
// (extractWorker.ts): DOCX through mammoth, spreadsheets through SheetJS,
// plain text through a UTF-8 / Windows-1252 decoder. No DOM access here.

import mammothModule from "mammoth";
import * as XLSX from "xlsx";
import { scalarLength, type ExtractedText } from "./textLimits";

/// Rows and columns read per sheet (bounds the work a huge or crafted
/// workbook can cause before the per-file character cap applies).
export const MAX_SHEET_ROWS = 5_000;
export const MAX_SHEET_COLS = 100;

interface MammothRaw {
  extractRawText: (input: { arrayBuffer: ArrayBuffer }) => Promise<{ value: string }>;
}

function toArrayBuffer(bytes: Uint8Array): ArrayBuffer {
  return bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) as ArrayBuffer;
}

/// Text bytes as a string: UTF-8 (BOM dropped) when the bytes are valid
/// UTF-8, otherwise Windows-1252 (Excel's "CSV" on Windows), so accents
/// never turn into mojibake or replacement characters.
export function decodeText(bytes: Uint8Array): string {
  const body = bytes[0] === 0xef && bytes[1] === 0xbb && bytes[2] === 0xbf ? bytes.subarray(3) : bytes;
  try {
    return new TextDecoder("utf-8", { fatal: true }).decode(body);
  } catch {
    return new TextDecoder("windows-1252").decode(body);
  }
}

/// A ZIP (xlsx, ods) or legacy OLE (xls) container, read as binary.
function isBinaryWorkbook(bytes: Uint8Array): boolean {
  const zip = bytes[0] === 0x50 && bytes[1] === 0x4b;
  const ole = bytes[0] === 0xd0 && bytes[1] === 0xcf && bytes[2] === 0x11 && bytes[3] === 0xe0;
  return zip || ole;
}

export async function docxText(bytes: Uint8Array): Promise<string> {
  const mod = mammothModule as unknown as MammothRaw & { default?: MammothRaw };
  const mammoth = mod.default ?? mod;
  const result = await mammoth.extractRawText({ arrayBuffer: toArrayBuffer(bytes) });
  return result.value;
}

// SheetJS exposes the original ZIP entries with bookFiles. Without a
// dimension, !ref covers only the rows parsed within sheetRows.
interface WorkbookWithFiles extends XLSX.WorkBook {
  Directory?: { sheets?: string[] };
  files?: Record<string, { content: Uint8Array }>;
}

function hasSparseOverflow(workbook: WorkbookWithFiles, maxRows: number): boolean {
  const decoder = new TextDecoder();
  for (const path of workbook.Directory?.sheets ?? []) {
    const bytes = workbook.files?.[path.replace(/^\//, "")]?.content;
    if (!bytes || !path.endsWith(".xml")) continue;
    // Scan row tags in chunks ending at '>' without materializing more cells.
    let start = 0;
    let row = 0;
    while (start < bytes.length) {
      const close = bytes.indexOf(0x3e, start + 64 * 1024);
      const end = close < 0 ? bytes.length : close + 1;
      const xml = decoder.decode(bytes.subarray(start, end));
      for (const tag of xml.matchAll(/<(?:\w+:)?row\b[^>]*>/g)) {
        const number = /\sr\s*=\s*["'](\d+)["']/.exec(tag[0]);
        row = number ? Number(number[1]) : row + 1;
        if (row > maxRows) return true;
      }
      start = end;
    }
  }
  return false;
}

// A cell in the probe row must not add empty columns to every retained row.
function retainedRange(sheet: XLSX.WorkSheet, maxRows: number): XLSX.Range | undefined {
  const start = { r: maxRows, c: Infinity };
  const end = { r: -1, c: -1 };
  for (const address in sheet) {
    if (address.startsWith("!")) continue;
    const cell = XLSX.utils.decode_cell(address);
    if (cell.r >= maxRows) continue;
    start.r = Math.min(start.r, cell.r);
    start.c = Math.min(start.c, cell.c);
    end.r = Math.max(end.r, cell.r);
    end.c = Math.max(end.c, cell.c);
  }
  return end.r < 0 ? undefined : { s: start, e: end };
}

export function sheetText(
  bytes: Uint8Array,
  max: number,
  maxRows = MAX_SHEET_ROWS,
  maxCols = MAX_SHEET_COLS,
): ExtractedText {
  // Probe one extra row for formats without worksheet metadata.
  const sheetRows = maxRows + 1;
  const workbook = isBinaryWorkbook(bytes)
    ? XLSX.read(bytes, { type: "array", sheetRows, bookFiles: true })
    : XLSX.read(decodeText(bytes), { type: "string", sheetRows });
  const blocks: string[] = [];
  let length = 0;
  let truncated = false;
  for (const name of workbook.SheetNames) {
    if (length > max) break;
    const sheet = workbook.Sheets[name];
    const ref: string | undefined = sheet["!fullref"] ?? sheet["!ref"];
    let range = ref ? XLSX.utils.decode_range(ref) : undefined;
    if (range && range.e.r >= maxRows) {
      truncated = true;
      range = retainedRange(sheet, maxRows);
    }
    if (range) {
      range.e.c = Math.min(range.e.c, range.s.c + maxCols - 1);
      sheet["!ref"] = XLSX.utils.encode_range(range);
    }
    const csv = range ? XLSX.utils.sheet_to_csv(sheet, { blankrows: false }) : "";
    const block = workbook.SheetNames.length > 1 ? `## Sheet: ${name}\n${csv}` : csv;
    blocks.push(block);
    length += scalarLength(block, max) + (blocks.length > 1 ? 2 : 0);
  }
  return { text: blocks.join("\n\n"), truncated: truncated || hasSparseOverflow(workbook, maxRows) };
}

/// Extraction of the kinds the worker handles.
export async function extractInWorkerKinds(kind: "docx" | "sheet", bytes: Uint8Array, max: number): Promise<ExtractedText> {
  return kind === "docx" ? { text: await docxText(bytes), truncated: false } : sheetText(bytes, max);
}
