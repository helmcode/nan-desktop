import { describe, expect, it, vi } from "vitest";

const pdf = vi.hoisted(() => ({
  pages: 2,
  body: undefined as string | undefined,
  destroy: vi.fn(async () => {}),
  items: vi.fn((n: number) => [{ str: `Page ${n} line`, hasEOL: true }, { str: "end" }]),
}));
vi.mock("pdfjs-dist/legacy/build/pdf.mjs", () => ({
  GlobalWorkerOptions: {},
  getDocument: () => ({
    promise: Promise.resolve({
      numPages: pdf.pages,
      getPage: async (n: number) => ({
        getTextContent: async () => ({ items: pdf.body !== undefined ? [{ str: pdf.body }] : pdf.items(n) }),
      }),
    }),
    destroy: pdf.destroy,
  }),
}));
vi.mock("pdfjs-dist/legacy/build/pdf.worker.min.mjs?url", () => ({ default: "/pdf.worker.js" }));
vi.mock("mammoth", () => {
  const api = { extractRawText: async () => ({ value: "Word body text" }) };
  return { ...api, default: api };
});

import { wholePrefix } from "./textLimits";
import * as XLSX from "xlsx";
import {
  MAX_DOC_CHARS,
  stagedAsPending,
  attachmentPayload,
  pendingAsMessageAttachments,
  withTimeout,
  clipboardImages,
  extractDocument,
  fileToBase64,
  formatSize,
  pastedName,
} from "./attachments";

describe("attachment helpers", () => {
  async function extractFile(kind: "text" | "sheet", bytes: Uint8Array) {
    const extracted = await extractDocument(kind, bytes);
    const item = { id: "doc", name: "file", kind, size: bytes.length, previewPath: null, status: "ready", ...extracted } as const;
    return { payload: attachmentPayload([item])[0], chip: pendingAsMessageAttachments([item])[0] };
  }

  it("preserves sub-limit emoji and their tail through JSON and chip sizing", async () => {
    const source = "🌊".repeat(30_000) + "END";
    const { payload, chip } = await extractFile("text", new TextEncoder().encode(source));
    expect(JSON.stringify(payload)).not.toMatch(/\\u[dD][89a-fA-F][0-9a-fA-F]{2}/);
    expect(payload.text).toBe(source);
    expect(chip.truncated).toBe(false);
  });

  it("cuts at a whole grapheme within the scalar limit", () => {
    for (const cluster of ["e\u0301", "👩‍💻", "🇪🇸", "👍🏽", "\r\n"]) {
      expect(wholePrefix("🌊" + cluster + "x", [...cluster].length)).toBe("🌊");
    }
  });

  function chipFlags(texts: string[]) {
    const items = texts.map((text, i) => ({
      id: String(i), name: "file", kind: "text", size: text.length, previewPath: null, status: "ready", text,
    } as const));
    return pendingAsMessageAttachments(items).map((file) => file.truncated);
  }

  it("leaves unused message capacity for the next document when a grapheme cannot fit", () => {
    const texts = ["🌊".repeat(50_000), "a".repeat(50_000), "b".repeat(19_999) + "e\u0301", "x"];
    expect(chipFlags(texts)).toEqual([false, false, true, false]);
  });

  it("discounts only whole whitespace graphemes from the message budget", () => {
    const rest = ["b".repeat(50_000), "c".repeat(20_001)];
    const prefix = "a".repeat(49_998);
    expect(chipFlags([prefix + "  ", ...rest])).toEqual([false, false, false]);
    expect(chipFlags([prefix + "\u0600 ", ...rest])).toEqual([false, false, true]);
  });

  it("keeps spaces joined to graphemes at PDF page boundaries", async () => {
    pdf.items.mockReturnValueOnce([{ str: "  \u0301text\u0600  " }]);
    const result = await extractDocument("pdf", new Uint8Array([1]));
    expect(result.text).toBe(" \u0301text\u0600 \n\nPage 2 line\nend");
  });

  it("flags a cut even when the first omitted character is whitespace", async () => {
    const prefix = "a".repeat(MAX_DOC_CHARS);
    const { payload, chip } = await extractFile("text", new TextEncoder().encode(prefix + " END"));
    expect(chip.truncated).toBe(true);
    expect(payload.truncated).toBe(true);
    expect(payload.text).toBe(prefix);
  });

  it("flags an omitted XLSX row without flagging an exact fit", async () => {
    const rows = Array.from({ length: 5_000 }, () => ["item"]);
    for (const overflow of [false, true]) {
      const book = XLSX.utils.book_new();
      XLSX.utils.book_append_sheet(book, XLSX.utils.aoa_to_sheet(overflow ? [...rows, ["END"]] : rows), "Data");
      const bytes = new Uint8Array(XLSX.write(book, { type: "array", bookType: "xlsx" }));
      const { payload, chip } = await extractFile("sheet", bytes);
      expect(payload.text?.split("\n")).toHaveLength(5_000);
      expect(payload.text).not.toContain("END");
      expect(chip.truncated).toBe(overflow);
      expect(payload.truncated ?? false).toBe(overflow);
    }
  });

  it("keeps A5000 when the only cell in the omitted row is CV5001", async () => {
    const rows = Array.from({ length: 5_000 }, () => ["item"]);
    rows[4_999] = ["A5000"];
    const sheet = XLSX.utils.aoa_to_sheet(rows);
    XLSX.utils.sheet_add_aoa(sheet, [["END"]], { origin: "CV5001" });
    const book = XLSX.utils.book_new();
    XLSX.utils.book_append_sheet(book, sheet, "Data");
    const bytes = new Uint8Array(XLSX.write(book, { type: "array", bookType: "xlsx" }));
    const { payload, chip } = await extractFile("sheet", bytes);
    expect(chip.truncated).toBe(true);
    expect(payload.truncated).toBe(true);
    expect(payload.text?.endsWith("A5000")).toBe(true);
    expect(payload.text).toBe(rows.flat().join("\n"));
  });

  it("detects sparse XLSX overflow without a worksheet dimension", async () => {
    const rows = Array.from({ length: 5_000 }, () => ["item"]);
    for (const overflow of [false, true]) {
      const book = XLSX.utils.book_new();
      const sheet = XLSX.utils.aoa_to_sheet(overflow ? [...rows, [], ["END"]] : rows);
      XLSX.utils.book_append_sheet(book, sheet, "Data");
      const zip = XLSX.CFB.read(new Uint8Array(XLSX.write(book, { type: "array", bookType: "xlsx" })), { type: "array" });
      const file = XLSX.CFB.find(zip, "/xl/worksheets/sheet1.xml");
      const xml = new TextDecoder().decode(file.content);
      file.content = new TextEncoder().encode(xml.replace(/<dimension[^>]*\/>/, ""));
      file.size = file.content.length;
      const bytes = new Uint8Array(XLSX.CFB.write(zip, { type: "array", fileType: "zip" }));
      const { payload, chip } = await extractFile("sheet", bytes);
      expect(payload.text).toBe(rows.flat().join("\n"));
      expect(chip.truncated).toBe(overflow);
      expect(payload.truncated ?? false).toBe(overflow);
    }
  });

  it("reports a row beyond a gap on a later worksheet", async () => {
    const { sheetText } = await import("./extractCore");
    const book = XLSX.utils.book_new();
    XLSX.utils.book_append_sheet(book, XLSX.utils.aoa_to_sheet([["start"]]), "First");
    XLSX.utils.book_append_sheet(book, XLSX.utils.aoa_to_sheet([["item"], [], [], ["END"]]), "Last");
    const bytes = new Uint8Array(XLSX.write(book, { type: "array", bookType: "xlsx" }));
    expect(sheetText(bytes, MAX_DOC_CHARS, 2)).toEqual({
      text: "## Sheet: First\nstart\n\n## Sheet: Last\nitem",
      truncated: true,
    });
  });

  it("formats sizes in plain units with the locale's decimal separator", () => {
    expect(formatSize(512, "es")).toBe("512 B");
    expect(formatSize(820 * 1024, "es")).toBe("820 KB");
    expect(formatSize(3.4 * 1024 * 1024, "es")).toBe("3,4 MB");
    expect(formatSize(3.4 * 1024 * 1024, "en")).toBe("3.4 MB");
  });

  it("keeps up to the exact scalar cap", () => {
    expect(wholePrefix("abc", 5)).toBe("abc");
    expect(wholePrefix("abcdefgh", 5)).toBe("abcde");
  });

  it("extracts plain text, PDF pages, Word text and every sheet locally", async () => {
    const enc = new TextEncoder();
    expect((await extractDocument("text", enc.encode("hola\u0000 mundo"))).text).toBe("hola mundo");
    expect((await extractDocument("other", enc.encode("{\"a\":1}"))).text).toBe('{"a":1}');
    expect((await extractDocument("pdf", new Uint8Array([1]))).text).toBe("Page 1 line\nend\n\nPage 2 line\nend");
    expect(pdf.destroy).toHaveBeenCalled();
    expect((await extractDocument("docx", new Uint8Array([1]))).text).toBe("Word body text");
    expect((await extractDocument("image", new Uint8Array([1]))).text).toBe("");

    const book = XLSX.utils.book_new();
    XLSX.utils.book_append_sheet(book, XLSX.utils.aoa_to_sheet([["Mes", "Total"], ["Enero", 10]]), "Ventas");
    XLSX.utils.book_append_sheet(book, XLSX.utils.aoa_to_sheet([["x"]]), "Notas");
    const bytes = new Uint8Array(XLSX.write(book, { type: "array", bookType: "xlsx" }) as ArrayBuffer);
    expect((await extractDocument("sheet", bytes)).text).toBe("## Sheet: Ventas\nMes,Total\nEnero,10\n\n## Sheet: Notas\nx");
    expect((await extractDocument("sheet", enc.encode("a,b\n1,2"))).text).toBe("a,b\n1,2");
  });

  it.each([[11, 4540], [10, 4700]])("keeps all text and page offsets for a %i-page PDF", async (count, size) => {
    try {
      pdf.pages = count;
      pdf.body = "x".repeat(size - 1) + "!";
      const result = await extractDocument("pdf", new Uint8Array());
      const text = Array(count).fill(pdf.body).join("\n\n");
      const starts = Array.from({ length: count }, (_, n) => n * (size + 2));
      expect(result).toEqual({ text, truncated: false, pdf_pages: { count, starts } });
      const file = stagedAsPending({ id: "book", kind: "pdf", size: 1, name: "book.pdf", preview_path: null });
      expect(attachmentPayload([{ ...file, ...result }])).toEqual([{ id: "book", text, pdf_pages: { count, starts } }]);
    } finally {
      pdf.pages = 2;
      pdf.body = undefined;
    }
  });

  it("counts PDF offsets in Unicode characters and leaves blank documents empty", async () => {
    try {
      pdf.body = "📚\u0000";
      expect(await extractDocument("pdf", new Uint8Array())).toEqual({
        text: "📚\n\n📚", truncated: false, pdf_pages: { count: 2, starts: [0, 3] },
      });
      expect(await extractDocument("pdf", new Uint8Array(), 3)).toEqual({
        text: "📚\n\n", truncated: true, pdf_pages: { count: 2, starts: [0, 3] },
      });
      pdf.body = "";
      expect((await extractDocument("pdf", new Uint8Array())).text).toBe("");
    } finally {
      pdf.body = undefined;
    }
  });

  it("sends page offsets and a cut flag together when a PDF grapheme crosses the cap", async () => {
    pdf.items.mockReturnValueOnce([{ str: "📚" }]).mockReturnValueOnce([{ str: "Ae\u0301" }]);
    const result = await extractDocument("pdf", new Uint8Array(), 5);
    const file = stagedAsPending({ id: "doc", kind: "pdf", size: 1, name: "doc.pdf", preview_path: null });
    expect(attachmentPayload([{ ...file, ...result }])).toEqual([{
      id: "doc", text: "📚\n\nA", truncated: true, pdf_pages: { count: 2, starts: [0, 3] },
    }]);
  });

  it("caps long documents for the core", async () => {
    const long = new TextEncoder().encode("z".repeat(MAX_DOC_CHARS * 2));
    const result = await extractDocument("text", long);
    expect(result.text).toHaveLength(MAX_DOC_CHARS);
    expect(result.truncated).toBe(true);
  });

  it("finds pasted images and names them when the clipboard gives no name", async () => {
    const png = new File([new Uint8Array([137, 80, 78, 71])], "image.png", { type: "image/png" });
    const txt = new File(["hi"], "a.txt", { type: "text/plain" });
    const data = { files: [png, txt] } as unknown as DataTransfer;
    expect(clipboardImages(data)).toEqual([png]);
    expect(clipboardImages(null)).toEqual([]);
    expect(pastedName(png, "Imagen pegada")).toBe("Imagen pegada.png");
    const jpeg = new File([new Uint8Array([1])], "", { type: "image/jpeg" });
    expect(pastedName(jpeg, "Pasted image")).toBe("Pasted image.jpg");
    const named = new File([new Uint8Array([1])], "captura.png", { type: "image/png" });
    expect(pastedName(named, "x")).toBe("captura.png");
    expect(await fileToBase64(png)).toBe(btoa(String.fromCharCode(137, 80, 78, 71)));
  });

  it("gives up on an extraction that takes too long", async () => {
    vi.useFakeTimers();
    try {
      const never = new Promise<string>(() => {});
      const raced = withTimeout(never, 30_000);
      vi.advanceTimersByTime(30_001);
      await expect(raced).rejects.toThrow("timeout");
      await expect(withTimeout(Promise.resolve("ok"), 30_000)).resolves.toBe("ok");
    } finally {
      vi.useRealTimers();
    }
  });

  it("decodes CSV and text as UTF-8 without a BOM, or Windows-1252, never mojibake", async () => {
    const utf8 = new TextEncoder().encode("Nombre;Ciudad\nJosé;Cádiz\n");
    expect((await extractDocument("sheet", utf8)).text).toBe("Nombre,Ciudad\nJosé,Cádiz");
    // "José;Cádiz" in Windows-1252 (é = 0xE9, á = 0xE1).
    const cp1252 = new Uint8Array([0x4a, 0x6f, 0x73, 0xe9, 0x3b, 0x43, 0xe1, 0x64, 0x69, 0x7a]);
    expect((await extractDocument("sheet", cp1252)).text).toBe("José,Cádiz");
    expect((await extractDocument("text", cp1252)).text).toBe("José;Cádiz");
    const bom = new Uint8Array([0xef, 0xbb, 0xbf, ...new TextEncoder().encode("añadir")]);
    expect((await extractDocument("text", bom)).text).toBe("añadir");
  });

  it("reads only the first rows and columns of a huge sheet", async () => {
    // Small caps on a small fixture: the same code path, deterministic and
    // fast (the real caps are pinned below).
    const { MAX_SHEET_ROWS, MAX_SHEET_COLS, sheetText } = await import("./extractCore");
    expect([MAX_SHEET_ROWS, MAX_SHEET_COLS]).toEqual([5_000, 100]);
    const rows = Array.from({ length: 12 }, (_, r) => Array.from({ length: 6 }, (_, c) => (c === 0 ? `r${r}` : c)));
    const book = XLSX.utils.book_new();
    XLSX.utils.book_append_sheet(book, XLSX.utils.aoa_to_sheet(rows), "Big");
    const bytes = new Uint8Array(XLSX.write(book, { type: "array", bookType: "xlsx" }) as ArrayBuffer);
    const lines = sheetText(bytes, 1_000_000, 5, 3).text.split("\n");
    expect(lines).toEqual(["r0,1,2", "r1,1,2", "r2,1,2", "r3,1,2", "r4,1,2"]);
    // The same caps apply to CSV.
    const csv = new TextEncoder().encode(rows.map((r) => r.join(",")).join("\n"));
    expect(sheetText(csv, 1_000_000, 2, 2).text.split("\n")).toEqual(["r0,1", "r1,1"]);
  });
});

it("sends a ZIP by id without reading its contents into the renderer", () => {
  const item = stagedAsPending({ id: "kit", kind: "zip", size: 980265, name: "kit.zip", preview_path: null });
  expect(item.status).toBe("ready");
  expect(attachmentPayload([item])).toEqual([{ id: "kit" }]);
});
