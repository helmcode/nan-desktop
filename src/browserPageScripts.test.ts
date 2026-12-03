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

function read(): Result & { elements: Item[]; text: string } {
  return run("read", { max_text: 12_000, max_elements: 120 }) as Result & {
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
    page = read();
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

describe("page scripts: the control a form submits with (D11)", () => {
  it("names the form's default submit button, else the form's name or address path", () => {
    document.body.innerHTML = `
      <form name="compose"><textarea aria-label="Message"></textarea><button type="button">Attach</button><button>Send</button></form>
      <form><input aria-label="Query"><input type="submit" value="Search"><button>Delete all</button></form>
      <form name="publish_form"><input aria-label="Title"></form>
      <form action="/comments/delete?id=4"><input aria-label="Reason"></form>
      <input aria-label="Loose">`;
    const page = read();
    const submitLabel = (label: string) => run("describe", { id: idOf(page, label) }).submit_label;
    expect(submitLabel("Message")).toBe("Send");
    expect(submitLabel("Query"), "the first submit control is the default").toBe("Search");
    expect(submitLabel("Title")).toBe("publish_form");
    expect(submitLabel("Reason")).toBe("/comments/delete");
    expect(submitLabel("Loose")).toBe("");
  });
});

describe("page scripts: aiming trusted input (D20)", () => {
  it("aims a click at the element's centre after the same checks as a click", () => {
    document.body.innerHTML = `<button>Archive</button><button disabled>Locked</button>`;
    const button = document.querySelector("button")!;
    const clicks: string[] = [];
    button.addEventListener("click", () => clicks.push("click"));
    stub(document, "elementFromPoint", { value: () => button });
    const page = read();
    const id = idOf(page, "Archive");
    expect(run("aimClick", { id, label: "Archive" })).toEqual({ ok: true, x: 60, y: 20 });
    expect(clicks, "aiming never clicks").toEqual([]);
    button.textContent = "Delete";
    expect(run("aimClick", { id, label: "Archive" }).error).toBe("stale");
    expect(run("aimClick", { id: idOf(page, "Locked"), label: null }).error).toBe("disabled");
  });

  it("refuses to aim at a point where another element would get the click", () => {
    document.body.innerHTML = `<button><span>Buy</span></button><div id="banner">Cookies</div>`;
    let hit: Element = document.getElementById("banner")!;
    stub(document, "elementFromPoint", { value: () => hit });
    const id = idOf(read(), "Buy");
    expect(run("aimClick", { id, label: "Buy" }).error).toBe("covered");
    hit = document.querySelector("span")!;
    expect(run("aimClick", { id, label: "Buy" }).ok).toBe(true);
  });

  it("scrolls instantly, so the aimed point is where the element already is", () => {
    // A page with `scroll-behavior: smooth` would still be scrolling when the
    // trusted click lands; the extension's browser test checks the real scroll.
    document.body.innerHTML = `<button>Archive</button><input aria-label="Note">`;
    const scrolls: unknown[] = [];
    stub(Element.prototype, "scrollIntoView", {
      value(options: unknown) {
        scrolls.push(options);
      },
    });
    stub(document, "elementFromPoint", { value: () => document.querySelector("button") });
    const page = read();
    expect(run("aimClick", { id: idOf(page, "Archive"), label: "Archive" }).ok).toBe(true);
    expect(run("aimType", { id: idOf(page, "Note"), label: "Note" }).ok).toBe(true);
    expect(scrolls).toEqual([
      { block: "center", inline: "center", behavior: "instant" },
      { block: "center", behavior: "instant" },
    ]);
  });

  it("aims typing by focusing and selecting the field, without changing it", () => {
    document.body.innerHTML = `<input aria-label="Note" value="old"><div aria-label="Body" contenteditable="true" role="textbox">draft</div>`;
    const input = document.querySelector("input")!;
    const page = read();
    expect(run("aimType", { id: idOf(page, "Note"), label: "Note" })).toEqual({ ok: true });
    expect(document.activeElement).toBe(input);
    expect([input.selectionStart, input.selectionEnd]).toEqual([0, 3]);
    expect(input.value).toBe("old");
    expect(read().elements.find((e) => e.label === "Note")?.value).toBe("old");
    const body = document.querySelector("div")!;
    // jsdom has no editing: report what a browser does for contenteditable.
    stub(HTMLElement.prototype, "isContentEditable", {
      get(this: HTMLElement) {
        return this.getAttribute("contenteditable") === "true";
      },
    });
    expect(run("aimType", { id: idOf(page, "Body"), label: "Body" })).toEqual({ ok: true });
    expect(window.getSelection()?.toString()).toBe("draft");
    expect(body.textContent).toBe("draft");
  });

  it("refuses to aim at a secret, relabelled, disabled or non-text field", () => {
    document.body.innerHTML = `
      <input aria-label="Pass" type="password">
      <input aria-label="Ro" readonly>
      <input aria-label="Agree" type="checkbox">
      <input aria-label="Note">`;
    const page = read();
    expect(run("aimType", { id: idOf(page, "Pass"), label: "Pass" }).error).toBe("sensitive");
    expect(run("aimType", { id: idOf(page, "Ro"), label: "Ro" }).error).toBe("disabled");
    expect(run("aimType", { id: idOf(page, "Agree"), label: "Agree" }).error).toBe("not_text");
    document.querySelector("[aria-label=Note]")!.setAttribute("aria-label", "To");
    expect(run("aimType", { id: idOf(page, "Note"), label: "Note" }).error).toBe("stale");
  });

  it("aims at a dropdown option without picking it: Chrome picks it from trusted typing", () => {
    document.body.innerHTML = `<select aria-label="Size"><option value="s">Small</option><option value="l"> Large </option></select>`;
    const select = document.querySelector("select")!;
    const events: string[] = [];
    for (const kind of ["input", "change", "blur", "focus"]) {
      select.addEventListener(kind, () => events.push(kind));
    }
    const id = idOf(read(), "Size");
    expect(run("aimType", { id, label: "Size", text: "l" })).toEqual({ ok: true, option: "Large", index: 1 });
    expect(select.value, "aiming never selects").toBe("s");
    expect(document.activeElement).toBe(select);
    // A blur and a focus start a fresh type-ahead, even on a focused select.
    run("aimType", { id, label: "Size", text: "large" });
    expect(events.slice(-2)).toEqual(["blur", "focus"]);
    expect(events.filter((kind) => kind === "input" || kind === "change")).toEqual([]);
    expect(run("aimType", { id, label: "Size", text: "huge" }).error).toBe("no_option");
    // The in-app backend's `type` still picks the option itself.
    expect(run("type", { id, label: "Size", text: "large", submit: false }).ok).toBe(true);
    expect(select.value).toBe("l");
  });

  it("tells whether the trusted typing landed on the aimed option", () => {
    document.body.innerHTML = `<select aria-label="Size"><option>Small</option><option>Large</option></select><button>Go</button>`;
    const select = document.querySelector("select")!;
    const page = read();
    const id = idOf(page, "Size");
    expect(run("chosen", { id, index: 1 })).toEqual({ ok: true, done: false });
    // What Chrome's type-ahead does with the trusted keys.
    select.selectedIndex = 1;
    expect(run("chosen", { id, index: 1 })).toEqual({ ok: true, done: true });
    expect(run("chosen", { id: idOf(page, "Go"), index: 1 }).error).toBe("stale");
    select.remove();
    expect(run("chosen", { id, index: 1 }).error).toBe("stale");
  });
});

describe("page scripts: stable ids (D15)", () => {
  it("keeps an element's number across reads while it stays on the page", () => {
    document.body.innerHTML = `<button>One</button><button>Two</button>`;
    const first = read();
    const two = idOf(first, "Two");
    const added = document.createElement("button");
    added.textContent = "Zero";
    document.body.prepend(added);
    const second = read();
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
    const old = idOf(read(), "Old");
    document.body.innerHTML = `<button>New</button>`;
    expect(idOf(read(), "New")).not.toBe(old);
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
  it("describes an embedded frame as itself, even inside an interactive element", () => {
    // The core refuses frames by tag; a wrapper's label must not hide one.
    document.body.innerHTML = `<div role="button" aria-label="Continue"><iframe title="PayPal"></iframe></div>`;
    const frame = document.querySelector("iframe")!;
    stub(document, "elementFromPoint", { value: () => frame });
    const hit = run("point", { x: 5, y: 5 }) as Result & { field: { tag: string } };
    expect(hit.field.tag).toBe("iframe");
  });
  it("describes a frame inside an open shadow root as the frame, not its host", () => {
    document.body.innerHTML = `<x-pay aria-label="Pay with card" role="button"></x-pay>`;
    const host = document.querySelector("x-pay")!;
    const frame = host.attachShadow({ mode: "open" }).appendChild(document.createElement("iframe"));
    stub(document, "elementFromPoint", { value: () => host });
    stub(host.shadowRoot!, "elementFromPoint", { value: () => frame });
    const hit = run("point", { x: 5, y: 5 }) as Result & { field: { tag: string } };
    expect(hit.field.tag).toBe("iframe");
  });
  it("refuses a trusted click that would land in a frame inside the element or a shadow root", () => {
    // The wrapper is what gets numbered and labelled; the click at its
    // centre (or at a pointed spot) would land in the frame inside it.
    document.body.innerHTML = `<div role="button" aria-label="Continue"><iframe title="Pay"></iframe></div><x-pay role="button" aria-label="Checkout"></x-pay>`;
    const frame = document.querySelector("iframe")!;
    const host = document.querySelector("x-pay")!;
    const inner = host.attachShadow({ mode: "open" }).appendChild(document.createElement("iframe"));
    let hit: Element = frame;
    stub(document, "elementFromPoint", { value: () => hit });
    stub(host.shadowRoot!, "elementFromPoint", { value: () => inner });
    const page = read();
    const wrapper = idOf(page, "Continue");
    expect(run("aimClick", { id: wrapper, label: "Continue" }).error).toBe("embedded_frame");
    expect(run("aimClick", { id: wrapper, label: "Continue", at: { x: 40, y: 20 } }).error).toBe("embedded_frame");
    hit = host;
    const shadowed = idOf(page, "Checkout");
    expect(run("aimClick", { id: shadowed, label: "Checkout" }).error).toBe("embedded_frame");
    expect(run("aimClick", { id: shadowed, label: "Checkout", at: { x: 40, y: 20 } }).error).toBe("embedded_frame");
    // An ordinary element inside the wrapper is still clicked.
    const span = document.createElement("span");
    document.querySelector("div")!.appendChild(span);
    hit = span;
    expect(run("aimClick", { id: wrapper, label: "Continue" }).ok).toBe(true);
  });
  it("aims at the pointed spot of the element, without scrolling it to its centre", () => {
    document.body.innerHTML = `<canvas aria-label="Map" role="img"></canvas><input aria-label="Note"><div id="banner">Cookies</div>`;
    const canvas = document.querySelector("canvas")!;
    const note = document.querySelector("input")!;
    let hit: Element = canvas;
    stub(document, "elementFromPoint", { value: () => hit });
    const scrolls: unknown[] = [];
    stub(Element.prototype, "scrollIntoView", {
      value(options: unknown) {
        scrolls.push(options);
      },
    });
    const id = run("point", { x: 70, y: 15 }).id as number;
    expect(run("aimClick", { id, label: "Map", at: { x: 70, y: 15 } })).toEqual({ ok: true, x: 70, y: 15 });
    hit = note;
    const noteId = run("point", { x: 300, y: 12 }).id as number;
    expect(run("aimType", { id: noteId, label: "Note", text: "hi", at: { x: 300, y: 12 } }).ok).toBe(true);
    expect(scrolls, "a point is never scrolled to the element's centre").toEqual([]);
    hit = document.getElementById("banner")!;
    expect(run("aimClick", { id, label: "Map", at: { x: 70, y: 15 } }).error).toBe("covered");
    expect(run("aimType", { id: noteId, label: "Note", text: "hi", at: { x: 300, y: 12 } }).error).toBe("covered");
    expect(run("aimClick", { id, label: "Map", at: { x: "a", y: 15 } }).error).toBe("bad_args");
  });

  it("scrolls only when the point left the viewport, then finds the same element there", () => {
    document.body.innerHTML = `<button>Far</button><div id="other">Other</div>`;
    const button = document.querySelector("button")!;
    let scrollY = 0;
    stub(window, "scrollY", { get: () => scrollY });
    stub(window, "scrollX", { get: () => 0 });
    stub(window, "innerWidth", { get: () => 800 });
    stub(window, "innerHeight", { get: () => 600 });
    stub(window, "scrollBy", {
      value: (_x: number, y: number) => {
        scrollY += y;
      },
    });
    let other = false;
    stub(document, "elementFromPoint", {
      value: (x: number, y: number) =>
        other ? document.getElementById("other") : x === 60 && (y === 900 || y === 300) ? button : null,
    });
    const id = run("point", { x: 60, y: 900 }).id as number;
    expect(run("aimClick", { id, label: "Far", at: { x: 60, y: 900 } })).toEqual({ ok: true, x: 60, y: 300 });
    expect(scrollY).toBe(600);
    other = true;
    expect(run("aimClick", { id, label: "Far", at: { x: 60, y: 900 } }).error).toBe("covered");
  });
});
