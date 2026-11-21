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

/**
 * jsdom drops the vendor property `-webkit-text-security`: when `el` asks
 * for it in its inline style, report the computed value a browser gives.
 */
function maskWithTextSecurity(el: HTMLElement) {
  if (!el.getAttribute("style")?.includes("-webkit-text-security")) return;
  if (getComputedStyle(el).getPropertyValue("-webkit-text-security") !== "") return;
  const real = window.getComputedStyle.bind(window);
  stub(window, "getComputedStyle", {
    value: (target: Element) => {
      const style = real(target);
      if (target !== el) return style;
      return new Proxy(style, {
        get: (inner, key) =>
          key === "getPropertyValue"
            ? (name: string) => (name === "-webkit-text-security" ? "disc" : inner.getPropertyValue(name))
            : Reflect.get(inner, key),
      });
    },
  });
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
    expect(run("type", { id: idOf(page, "Search"), label: null, text: "pizza", submit: false }).ok).toBe(true);
    page = read("s2");
    expect(page.elements.find((e) => e.label === "Search")?.value).toBe("pizza");
    expect(JSON.stringify(page)).not.toContain("hunter2");
  });
});

describe("page scripts: act", () => {
  it("does not click a reused node whose label changed (D16)", () => {
    document.body.innerHTML = `<button>Archive</button>`;
    const events: string[] = [];
    for (const kind of ["pointerdown", "mousedown", "click"]) {
      document.querySelector("button")!.addEventListener(kind, () => events.push(kind));
    }
    const id = idOf(read(), "Archive");
    document.querySelector("button")!.textContent = "Delete";
    expect(run("click", { id, label: "Archive" }).error).toBe("stale");
    expect(events).toEqual([]);
    expect(run("click", { id, label: "Delete" }).ok).toBe(true);
    expect(events).toContain("click");
  });

  it("does not type into a reused field whose label changed (D16)", () => {
    document.body.innerHTML = `<input aria-label="Note">`;
    const input = document.querySelector("input")!;
    const id = idOf(read(), "Note");
    input.setAttribute("aria-label", "Recipient");
    expect(run("type", { id, label: "Note", text: "hi", submit: false }).error).toBe("stale");
    expect(input.value).toBe("");
    expect(run("type", { id, label: "Recipient", text: "hi", submit: false }).ok).toBe(true);
    expect(input.value).toBe("hi");
  });

  it("refuses to type into a password, one-time-code or card field", () => {
    document.body.innerHTML = `
      <input aria-label="Pass" type="password">
      <input aria-label="Code" autocomplete="one-time-code">
      <input aria-label="Card" autocomplete="cc-number">`;
    const page = read();
    for (const label of ["Pass", "Code", "Card"]) {
      const result = run("type", { id: idOf(page, label), label, text: "1234", submit: false });
      expect(result.error, label).toBe("sensitive");
    }
  });

  it("describes the form around an element and reports a bad selector", () => {
    document.body.innerHTML = `
      <form><input aria-label="User" name="user"><input type="password" aria-label="Pw"><button>Sign in</button></form>`;
    const description = run("describe", { id: idOf(read(), "Sign in") });
    expect(description).toMatchObject({ ok: true, in_form: true, is_submit: true, page_has_password: true });
    expect(run("waitSelector", { selector: "((" }).error).toBe("bad_selector");
    expect(run("waitSelector", { selector: "form button" })).toMatchObject({ ok: true, found: true });
  });
});

describe("page scripts: stable ids (D15)", () => {
  it("keeps an element's number across reads while it stays on the page", () => {
    document.body.innerHTML = `<button>One</button><button>Two</button>`;
    const first = read("s1");
    const two = idOf(first, "Two");
    const added = document.createElement("button");
    added.textContent = "Zero";
    document.body.prepend(added);
    const second = read("s2");
    expect(idOf(second, "Two")).toBe(two);
    expect(idOf(second, "One")).toBe(idOf(first, "One"));
    expect(new Set(second.elements.map((e) => e.id)).size).toBe(3);
  });

  it("answers stale, with no event, for an element that is gone or hidden", () => {
    document.body.innerHTML = `<button id="gone">Gone</button><button id="hid">Hidden</button>`;
    const events: string[] = [];
    for (const button of document.querySelectorAll("button")) {
      for (const kind of ["pointerdown", "mousedown", "click", "focus"]) {
        button.addEventListener(kind, () => events.push(`${button.id}:${kind}`));
      }
    }
    const page = read();
    const gone = idOf(page, "Gone");
    const hidden = idOf(page, "Hidden");
    document.getElementById("gone")!.remove();
    document.getElementById("hid")!.setAttribute("data-off", "");
    expect(run("click", { id: gone, label: "Gone" }).error).toBe("stale");
    expect(run("click", { id: hidden, label: "Hidden" }).error).toBe("stale");
    expect(run("describe", { id: gone }).error).toBe("stale");
    expect(events).toEqual([]);
  });

  it("never reuses a number for another element", () => {
    document.body.innerHTML = `<button>Old</button>`;
    const old = idOf(read("s1"), "Old");
    document.body.innerHTML = `<button>New</button>`;
    expect(idOf(read("s2"), "New")).not.toBe(old);
    expect(run("click", { id: old, label: "Old" }).error).toBe("stale");
  });
});

describe("page scripts: secret values are never read back (D10)", () => {
  it("hides passwords, hidden fields, one-time codes, cards and masked fields", () => {
    document.body.innerHTML = `
      <input aria-label="Pw" type="password" value="hunter2">
      <input aria-label="New pw" autocomplete="new-password" value="s3cret-new">
      <input aria-label="Code" autocomplete="one-time-code" value="424242">
      <input aria-label="Card" autocomplete="cc-number" value="4111111111111111">
      <select aria-label="Exp" autocomplete="cc-exp-month"><option>07</option><option selected>12-secret</option></select>
      <input aria-label="Pin" style="-webkit-text-security: disc" value="9876">
      <input type="hidden" value="hidden-token">
      <select aria-label="Size"><option selected>Large</option></select>`;
    const page = read();
    const text = JSON.stringify(page);
    for (const secret of ["hunter2", "s3cret-new", "424242", "4111111111111111", "12-secret", "hidden-token"]) {
      expect(text, secret).not.toContain(secret);
    }
    expect(page.elements.find((e) => e.label === "Size")?.value).toBe("Large");
    expect(page.elements.find((e) => e.label === "Exp")?.value).toBeUndefined();
  });

  it.each([
    ["one-time code", `<input aria-label="Field" autocomplete="one-time-code" value="424242">`],
    ["card", `<input aria-label="Field" autocomplete="cc-number" value="4111111111111111">`],
    ["masked", `<input aria-label="Field" style="-webkit-text-security: disc" value="9876">`],
  ])("never reads back a %s field, even one the agent typed into", (_kind, html) => {
    document.body.innerHTML = html;
    const input = document.querySelector("input")!;
    maskWithTextSecurity(input);
    // As if typed by the agent: phase 1 reported the value of such fields.
    Object.defineProperty(window, "__nanTyped", { value: new WeakSet([input]), configurable: true });
    const page = read();
    expect(page.elements.find((e) => e.label === "Field")?.value).toBeUndefined();
    expect(JSON.stringify(page)).not.toContain(input.value);
  });

  it("refuses to type into a field masked by -webkit-text-security", () => {
    document.body.innerHTML = `<input aria-label="Pin" style="-webkit-text-security: disc">`;
    const masked = document.querySelector("input")!;
    maskWithTextSecurity(masked);
    const result = run("type", { id: idOf(read(), "Pin"), label: "Pin", text: "1234", submit: false });
    expect(result.error).toBe("sensitive");
    expect(masked.value).toBe("");
  });
});

describe("page scripts: pointing at a screenshot point (D21)", () => {
  it("resolves the interactive element at the point, registered with a usable id", () => {
    document.body.innerHTML = `<form><button type="submit"><span id="icon">Pay</span></button></form>`;
    const span = document.getElementById("icon")!;
    stub(document, "elementFromPoint", { value: (x: number, y: number) => (x === 40 && y === 20 ? span : null) });
    const hit = run("point", { x: 40, y: 20 }) as Result & { id: number; field: { tag: string; label: string } };
    expect(hit).toMatchObject({ ok: true, is_submit: true, in_form: true, scroll_y: 0 });
    expect(hit.field).toMatchObject({ tag: "button", label: "Pay" });
    expect(hit.url).toBe(String(window.location.href));
    expect(idOf(read(), "Pay")).toBe(hit.id);
    expect(run("point", { x: 1, y: 1 }).error).toBe("no_element");
  });
});
