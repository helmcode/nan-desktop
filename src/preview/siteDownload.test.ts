import { readFileSync } from "node:fs";
import { afterEach, expect, it, vi } from "vitest";

// Execute the actual helper in a new document for each test.
function fixture() {
  const frame = document.createElement("iframe");
  document.body.append(frame);
  const win = frame.contentWindow! as Window & typeof globalThis;
  const post = vi.fn();
  win.URL.createObjectURL = () => "blob:null/fixture";
  win.URL.revokeObjectURL = () => {};
  const run = new Function("document", "parent", "URL", "Blob", "FileReader", "HTMLAnchorElement",
    readFileSync("src-tauri/src/site_download.js", "utf8"));
  run(win.document, { postMessage: post }, win.URL, win.Blob, win.FileReader, win.HTMLAnchorElement);
  const link = win.document.createElement("a");
  link.download = "kit.zip";
  return { win, post, link };
}

afterEach(() => {
  vi.restoreAllMocks();
  document.body.replaceChildren();
});

it("offers the exact bytes for an embedded download with a nested click target", async () => {
  const { win, post, link } = fixture();
  link.href = "data:application/zip;base64,UEsDBA==";
  link.innerHTML = "<span>Download</span>";
  win.document.body.append(link);
  link.querySelector("span")!.click();
  await vi.waitFor(() => expect(post).toHaveBeenCalledWith(
    { type: "site-download", name: "kit.zip", bytesB64: "UEsDBA==" }, "*"));
  expect(post).toHaveBeenCalledTimes(1);
});

it("handles detached links and immediate revocation of a generated blob", async () => {
  const { win, post, link } = fixture();
  link.href = win.URL.createObjectURL(new win.Blob(["zip"]));
  link.click();
  win.URL.revokeObjectURL(link.href);
  await vi.waitFor(() => expect(post).toHaveBeenCalledWith(
    { type: "site-download", name: "kit.zip", bytesB64: "emlw" }, "*"));
});

it("never fetches a remote file or offers a normal navigation", () => {
  const { win, post, link } = fixture();
  win.document.body.append(link);
  link.href = "https://example.test/file";
  link.onclick = e => e.preventDefault();
  link.click();
  link.removeAttribute("download");
  link.href = "#contents";
  link.click();
  expect(post).not.toHaveBeenCalled();
});
