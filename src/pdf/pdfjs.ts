// pdf.js for the render thread: the preview paints pages on a canvas and
// the composer reads an attachment's text, while pdf.js parses in its own
// worker. The legacy build polyfills the recent JavaScript built-ins pdf.js
// relies on, which the system webviews of older macOS releases and of
// Linux (WebKitGTK) lack: with the modern build, no PDF opens there.

/** pdf.js (legacy build) with its worker configured. */
export async function loadPdfJs() {
  // guardrails-allow(render/heavy-lib): pdf.js paints on a canvas, which only the render thread has; parsing runs in pdf.js's own worker.
  const pdfjs = await import("pdfjs-dist/legacy/build/pdf.mjs");
  // guardrails-allow(render/heavy-lib): the URL of pdf.js's worker script, loaded in that worker.
  const worker = await import("pdfjs-dist/legacy/build/pdf.worker.min.mjs?url");
  pdfjs.GlobalWorkerOptions.workerSrc = worker.default;
  return pdfjs;
}
