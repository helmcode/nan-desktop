// The page scripts every browser backend runs in the page
// (src-tauri/src/browser/page_scripts.js), exercised in jsdom. jsdom has
// no layout, so the harness gives every connected element a box (an
// element with data-off has none) and plain-text innerText.
import { readFileSync } from "node:fs";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

type Result = Record<string, unknown> & { ok?: boolean; error?: string };
type Entry = (params: Record<string, unknown>) => Result;
type Scripts = Record<string, Entry>;

const source = readFileSync("src-tauri/src/browser/page_scripts.js", "utf8");
const factory = new Function(`${source}\nreturn nanPageScripts;`)() as (
  d: Document,
  w: Window,
) => Scripts;

/** One call as the core makes it: fresh factory, JSON round trip. */
function run(entry: string, params: Record<string, unknown> = {}): Result {
  return JSON.parse(JSON.stringify(factory(document, window)[entry](params))) as Result;
}

type Item = { id: number; label: string; value?: string; checked?: boolean; tag: string };

function read(snap = "s1"): Result & { elements: Item[]; text: string } {
  return run("read", { snap, max_text: 12_000, max_elements: 120 }) as Result & {
    elements: Item[];
    text: string;
  };
}

function idOf(snapshot: { elements: Item[] }, label: string): number {
  const item = snapshot.elements.find((e) => e.label === label);
  if (!item) throw new Error(`no element labelled ${label}`);
  return item.id;
}

const box = { top: 10, bottom: 30, left: 10, right: 110, width: 100, height: 20, x: 10, y: 10 };
const saved: Array<[object, string, PropertyDescriptor | undefined]> = [];

function stub(target: object, key: string, descriptor: PropertyDescriptor) {
  saved.push([target, key, Object.getOwnPropertyDescriptor(target, key)]);
  Object.defineProperty(target, key, { configurable: true, ...descriptor });
}

beforeEach(() => {
  const off = (el: Element) => !el.isConnected || !!el.closest("[data-off]");
  stub(Element.prototype, "getClientRects", {
    value(this: Element) {
      return off(this) ? [] : [box];
    },
  });
  stub(Element.prototype, "getBoundingClientRect", {
    value(this: Element) {
      return off(this) ? { ...box, width: 0, height: 0 } : box;
    },
  });
  stub(Element.prototype, "scrollIntoView", { value() {} });
  stub(HTMLElement.prototype, "innerText", {
    get(this: HTMLElement) {
      return this.textContent ?? "";
    },
  });
});

afterEach(() => {
  while (saved.length) {
    const [target, key, descriptor] = saved.pop()!;
    if (descriptor) Object.defineProperty(target, key, descriptor);
    else delete (target as Record<string, unknown>)[key];
  }
  document.body.innerHTML = "";
  delete (window as unknown as Record<string, unknown>).__nanAgent;
  delete (window as unknown as Record<string, unknown>).__nanTyped;
});

describe("page scripts: read", () => {
  it("lists the visible interactive elements with their labels and the visible text", () => {
    document.body.innerHTML = `
      <p>Welcome to the shop</p>
      <button>Buy</button>
      <a href="https://shop.example/about">About</a>
      <input type="hidden" name="csrf" value="t0ken">
      <button data-off>Ghost</button>`;
    const page = read();
    expect(page.ok).toBe(true);
    expect(page.text).toContain("Welcome to the shop");
    expect(page.elements.map((e) => e.label)).toEqual(["Buy", "About"]);
    expect(JSON.stringify(page)).not.toContain("t0ken");
  });

  it("reports only values the agent typed itself, and never a password", () => {
    document.body.innerHTML = `
      <input aria-label="Search" value="prefilled">
      <input aria-label="Password" type="password" value="hunter2">`;
    let page = read();
    expect(JSON.stringify(page)).not.toContain("prefilled");
    expect(run("type", { snap: "s1", id: idOf(page, "Search"), text: "pizza", submit: false }).ok).toBe(true);
    page = read("s2");
    expect(page.elements.find((e) => e.label === "Search")?.value).toBe("pizza");
    expect(JSON.stringify(page)).not.toContain("hunter2");
  });
});

describe("page scripts: act", () => {
  it("clicks only an element of the latest read whose label still matches", () => {
    document.body.innerHTML = `<button>Archive</button>`;
    let clicks = 0;
    document.querySelector("button")!.addEventListener("click", () => clicks++);
    const id = idOf(read("s1"), "Archive");
    expect(run("click", { snap: "other", id, label: null }).error).toBe("stale");
    document.querySelector("button")!.textContent = "Delete";
    expect(run("click", { snap: "s1", id, label: "Archive" }).error).toBe("stale");
    expect(clicks).toBe(0);
    expect(run("click", { snap: "s1", id, label: "Delete" }).ok).toBe(true);
    expect(clicks).toBe(1);
  });

  it("refuses to type into a password, one-time-code or card field", () => {
    document.body.innerHTML = `
      <input aria-label="Pass" type="password">
      <input aria-label="Code" autocomplete="one-time-code">
      <input aria-label="Card" autocomplete="cc-number">`;
    const page = read();
    for (const label of ["Pass", "Code", "Card"]) {
      const result = run("type", { snap: "s1", id: idOf(page, label), text: "1234", submit: false });
      expect(result.error, label).toBe("sensitive");
    }
  });

  it("describes the form around an element and reports a bad selector", () => {
    document.body.innerHTML = `
      <form><input aria-label="User" name="user"><input type="password" aria-label="Pw"><button>Sign in</button></form>`;
    const description = run("describe", { snap: "s1", id: idOf(read(), "Sign in") });
    expect(description).toMatchObject({ ok: true, in_form: true, is_submit: true, page_has_password: true });
    expect(run("waitSelector", { selector: "((" }).error).toBe("bad_selector");
    expect(run("waitSelector", { selector: "form button" })).toMatchObject({ ok: true, found: true });
  });
});
