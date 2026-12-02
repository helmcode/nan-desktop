// The Web Store link in Settings > Browser must open the listing of the
// extension the native host lets in (STORE_EXTENSION_ID in Rust): read
// from the Rust source so the two can never drift apart.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { EXTENSION_STORE_URL } from "./communityLinks";

const nativeHost = readFileSync("src-tauri/src/native_host/mod.rs", "utf8");

describe("community links", () => {
  it("links the Web Store listing of the extension the native host allows", () => {
    const id = /pub const STORE_EXTENSION_ID: &str = "([a-p]{32})";/.exec(nativeHost)?.[1];
    expect(id, "STORE_EXTENSION_ID in native_host/mod.rs").toBeDefined();
    expect(EXTENSION_STORE_URL).toBe(`https://chromewebstore.google.com/detail/${id}`);
  });
});
