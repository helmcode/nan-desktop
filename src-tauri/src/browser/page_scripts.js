// Page scripts shared by every browser backend (D07).
//
// nan-desktop embeds this file with include_str! (browser/page.rs) and
// evaluates one entry point per call in the in-app browser window; the
// browser extension vendors the same bytes as its content script (its CI
// compares the hash). Keep it ONE function declaration: no globals of its
// own, no imports, no access to any app bridge.
//
// Every entry point takes the JSON parameters P and returns a plain object,
// {ok:true,...} or {error:'<kind>'}; the caller serializes it. Everything
// the page hands back is untrusted: the core only uses it to add safety.
//
// Element ids are stable (D15): an element keeps its number across reads
// while it stays in the document; a number whose element is gone or no
// longer visible is 'stale' and nothing is dispatched. Values of secret
// fields are never read back (D10).
function nanPageScripts(d, w) {
  var LABEL_MAX = 80;
  function clip(t, n) { t = String(t == null ? '' : t).replace(/\s+/g, ' ').trim(); return t.length > n ? t.slice(0, n - 1) + '…' : t; }
  function vis(el) {
    if (!el || !el.getClientRects || el.getClientRects().length === 0) return false;
    var s = w.getComputedStyle(el);
    return !(s.visibility === 'hidden' || s.display === 'none' || parseFloat(s.opacity) === 0);
  }
  function labelOf(el) {
    var a = el.getAttribute('aria-label'); if (a && a.trim()) return a;
    var lb = el.getAttribute('aria-labelledby');
    if (lb) { var t = lb.split(/\s+/).map(function (i) { var x = d.getElementById(i); return x ? x.innerText : ''; }).join(' '); if (t.trim()) return t; }
    if (el.labels && el.labels.length) return el.labels[0].innerText;
    var tag = el.tagName;
    if (tag === 'INPUT' && (el.type === 'submit' || el.type === 'button' || el.type === 'reset')) return el.value;
    if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return el.placeholder || el.title || el.name || '';
    var it = el.innerText; if (it && it.trim()) return it;
    var img = el.querySelector && el.querySelector('img[alt]'); if (img) return img.alt;
    return el.title || el.getAttribute('alt') || '';
  }
  function fieldInfo(el) {
    return {
      tag: el.tagName.toLowerCase(), type: String(el.type || el.getAttribute('type') || '').toLowerCase(),
      autocomplete: String(el.getAttribute('autocomplete') || '').toLowerCase(),
      name: clip(el.getAttribute('name') || '', 60), id_attr: clip(el.id || '', 60), label: clip(labelOf(el), LABEL_MAX)
    };
  }
  // Secret fields (D10): never read back, never typed into.
  var SECRET_AUTOCOMPLETE = /password|one-time-code|^cc-|\bcc-/;
  function secret(el, f) {
    if (f.type === 'password' || f.type === 'hidden' || SECRET_AUTOCOMPLETE.test(f.autocomplete)) return true;
    var s = w.getComputedStyle(el), mask = s.getPropertyValue('-webkit-text-security') || s.webkitTextSecurity || '';
    return mask !== '' && mask !== 'none';
  }
  // Text inside a secret dropdown or text area (its options or default text).
  function secretText(el) { var c = el.closest('select,textarea'); return !!c && secret(c, fieldInfo(c)); }
  // The id registry of this document (D15), kept off the page's enumerable
  // globals. Elements are held weakly where the engine allows it.
  function registry() {
    var s = w.__nanAgent;
    if (!s || !s.refs) {
      s = { next: 0, ids: new WeakMap(), refs: new Map() };
      Object.defineProperty(w, '__nanAgent', { value: s, configurable: true, writable: true, enumerable: false });
    }
    return s;
  }
  function hold(el) { return typeof WeakRef === 'function' ? new WeakRef(el) : { deref: function () { return el; } }; }
  function idFor(s, el) {
    var id = s.ids.get(el);
    if (id === undefined) { id = s.next++; s.ids.set(el, id); }
    s.refs.set(id, hold(el));
    return id;
  }
  function forget(s) { s.refs.forEach(function (r, id) { var el = r.deref(); if (!el || !el.isConnected) s.refs.delete(id); }); }
  function pick(P) {
    var s = w.__nanAgent; if (!s || !s.refs) return null;
    var r = s.refs.get(P.id), el = r && r.deref();
    if (!el || !el.isConnected || !vis(el)) return null;
    return el;
  }
  // The label check (D16): P.label is the label the model saw and the core
  // approved (null: no check). A reused node with another label is stale.
  function relabeled(el, P) { return P.label !== null && P.label !== undefined && clip(labelOf(el), LABEL_MAX) !== P.label; }

  var BLOCK = 'p,div,li,h1,h2,h3,h4,h5,h6,tr,section,article,header,footer,nav,main,aside,td,th,dt,dd,pre,blockquote,form,label,figcaption,summary,button,a';
  var SEL = 'a[href],button,input,select,textarea,summary,[role=button],[role=link],[role=checkbox],[role=radio],[role=tab],[role=menuitem],[role=option],[role=switch],[role=combobox],[role=textbox],[role=searchbox],[contenteditable=""],[contenteditable=true],[onclick]';

  // Visible text from the scroll position down, plus the interactive
  // elements near the viewport.
  function read(P) {
    var vh = w.innerHeight || 800, maxT = P.max_text, maxE = P.max_elements;
    var parts = [], len = 0, truncated = false, lastBlock = null, cache = new Map(), seen = 0;
    var root = d.body || d.documentElement;
    var tw = d.createTreeWalker(root, NodeFilter.SHOW_TEXT, null), n;
    while ((n = tw.nextNode())) {
      if (++seen > 40000) { truncated = true; break; }
      var t = n.nodeValue; if (!t || !t.trim()) continue;
      var el = n.parentElement; if (!el) continue;
      var tag = el.tagName; if (tag === 'SCRIPT' || tag === 'STYLE' || tag === 'NOSCRIPT' || tag === 'TEMPLATE') continue;
      var v = cache.get(el);
      if (v === undefined) { v = vis(el) && el.getBoundingClientRect().bottom >= -20 && !secretText(el); cache.set(el, v); }
      if (!v) continue;
      var blk = el.closest(BLOCK);
      var piece = t.replace(/\s+/g, ' ');
      if (blk !== lastBlock) { piece = '\n' + piece.trim(); lastBlock = blk; }
      if (len + piece.length > maxT) { parts.push(piece.slice(0, Math.max(0, maxT - len))); truncated = true; break; }
      parts.push(piece); len += piece.length;
    }
    var s = registry(), all = d.querySelectorAll(SEL), count = 0, list = [], more = 0, typed = w.__nanTyped;
    forget(s);
    for (var i = 0; i < all.length; i++) {
      var e = all[i];
      if (e.tagName === 'INPUT' && String(e.type).toLowerCase() === 'hidden') continue;
      if (!vis(e)) continue;
      var r = e.getBoundingClientRect();
      if (r.width < 1 || r.height < 1 || r.bottom < 0 || r.top > vh * 2) continue;
      if (count >= maxE) { more++; continue; }
      var f = fieldInfo(e), hide = secret(e, f);
      var item = {
        id: idFor(s, e), tag: f.tag, type: f.type, role: String(e.getAttribute('role') || '').toLowerCase(), label: f.label,
        autocomplete: f.autocomplete, name: f.name, id_attr: f.id_attr, disabled: !!e.disabled, in_viewport: r.top < vh
      };
      if (f.tag === 'a') { try { var u = new URL(e.href); item.href = clip(u.host + u.pathname, 80); } catch (x) { } }
      if ((f.tag === 'input' || f.tag === 'textarea') && !hide) {
        if (f.type === 'checkbox' || f.type === 'radio') { item.checked = !!e.checked; }
        else if (typed && typed.has(e)) { item.value = clip(e.value, 40); }
      }
      if (f.tag === 'select' && !hide) { var o = e.options[e.selectedIndex]; item.value = clip(o ? o.text : '', 40); }
      if (e.isContentEditable && f.tag !== 'input' && f.tag !== 'textarea') { item.editable = true; }
      count++; list.push(item);
    }
    var docH = Math.max(root.scrollHeight || 0, d.documentElement.scrollHeight || 0);
    return {
      ok: true, url: String(w.location.href), title: clip(d.title, 200), text: parts.join('').trim(), truncated: truncated,
      scroll_y: Math.round(w.scrollY || 0), scroll_max: Math.max(0, Math.round(docH - vh)), elements: list, more: more
    };
  }

  // Element P.id and its form context, for the core's policy check.
  function describe(P) {
    var el = pick(P); if (!el) return { error: 'stale' };
    return describeElement(el);
  }
  function describeElement(el) {
    var f = fieldInfo(el); var form = el.form || el.closest('form');
    var fields = [];
    if (form) { var fe = form.querySelectorAll('input,select,textarea'); for (var i = 0; i < fe.length && i < 60; i++) { fields.push(fieldInfo(fe[i])); } }
    var t = f.type;
    var submit = (f.tag === 'button' && (t === '' || t === 'submit') && !!form) || (f.tag === 'input' && (t === 'submit' || t === 'image'));
    return {
      ok: true, field: f, role: String(el.getAttribute('role') || '').toLowerCase(), in_form: !!form,
      is_submit: submit, form_fields: fields, editable: !!el.isContentEditable, disabled: !!el.disabled,
      page_has_password: !!d.querySelector('input[type=password]'), submit_label: submitLabel(form)
    };
  }
  // What a submit of `form` presses (D11): its default (first) submit
  // control's label, else the form's name, id or address path. Attributes,
  // not form properties, which a field named "action" or "id" overrides.
  function submitLabel(form) {
    if (!form) return '';
    var controls = form.querySelectorAll('button,input[type=submit],input[type=image]');
    for (var i = 0; i < controls.length && i < 200; i++) {
      var c = controls[i], t = String(c.getAttribute('type') || '').toLowerCase();
      if (c.tagName.toLowerCase() === 'input' || t === '' || t === 'submit') return fieldInfo(c).label;
    }
    var path = '';
    var action = form.getAttribute('action');
    if (action) try { path = new URL(action, w.location.href).pathname; } catch (x) { }
    return clip(form.getAttribute('name') || form.getAttribute('id') || path, LABEL_MAX);
  }

  // Content embedded from another document: the scripts cannot see into
  // it, so a click there is never one the core checked.
  var FRAME = /^(IFRAME|FRAME|OBJECT|EMBED)$/;

  // The innermost element the page shows at viewport point x, y, looking
  // through open shadow roots (document.elementFromPoint stops at their
  // host). A closed shadow root cannot be looked into.
  function deepHit(x, y) {
    var hit = d.elementFromPoint(x, y);
    for (var depth = 0; hit && hit.shadowRoot && depth < 32; depth++) {
      var root = hit.shadowRoot, inner = root.elementFromPoint ? root.elementFromPoint(x, y) : null;
      if (!inner || inner === hit || !root.contains(inner)) break;
      hit = inner;
    }
    return hit;
  }

  // Why a click at viewport point x, y would not land on `el` (or
  // something inside it): 'covered' when another element is there,
  // 'embedded_frame' when what is there is a frame, even one inside
  // `el` or inside a shadow root; null when it would.
  function missAt(el, x, y) {
    var hit = d.elementFromPoint(x, y);
    if (!hit || !(hit === el || el.contains(hit))) return 'covered';
    var deep = deepHit(x, y);
    return deep && FRAME.test(deep.tagName) ? 'embedded_frame' : null;
  }

  // P.at (D21): the viewport CSS point of the last screenshot the model
  // pointed at, on element `el`. The page scrolls only if that point is
  // outside the viewport now (by the difference, at once), and the
  // element must still be the one there: never act somewhere else.
  function onPoint(el, at) {
    var x = at && at.x, y = at && at.y;
    if (typeof x !== 'number' || typeof y !== 'number' || !isFinite(x) || !isFinite(y)) return { error: 'bad_args' };
    var vw = w.innerWidth || 0, vh = w.innerHeight || 0;
    var outside = function () { return x < 0 || y < 0 || x >= vw || y >= vh; };
    if (outside()) {
      var bx = w.scrollX || 0, by = w.scrollY || 0;
      w.scrollBy(x < 0 || x >= vw ? x - vw / 2 : 0, y < 0 || y >= vh ? y - vh / 2 : 0);
      x -= (w.scrollX || 0) - bx; y -= (w.scrollY || 0) - by;
      if (outside()) return { error: 'covered' };
    }
    var miss = missAt(el, x, y); if (miss) return { error: miss };
    return { x: Math.round(x), y: Math.round(y) };
  }

  // Element P.id if it may be clicked: still there, still labelled as the
  // core approved (P.label, null: no check), enabled; scrolled into view
  // at once, never smoothly, so a point measured now is where it stays.
  // With P.at, that point of it instead (onPoint).
  function clickable(P) {
    var el = pick(P); if (!el) return { error: 'stale' };
    if (relabeled(el, P)) return { error: 'stale' };
    if (el.disabled) return { error: 'disabled' };
    if (P.at) { var at = onPoint(el, P.at); return at.error ? at : { el: el, at: at }; }
    el.scrollIntoView({ block: 'center', inline: 'center', behavior: 'instant' });
    return { el: el };
  }

  // Click element P.id; P.label is the label the core approved (null: no check).
  function click(P) {
    var c = clickable(P); if (c.error) return c;
    var el = c.el;
    if (el.focus) el.focus({ preventScroll: true });
    var r = el.getBoundingClientRect(), o = { bubbles: true, cancelable: true, view: w, clientX: c.at ? c.at.x : r.left + r.width / 2, clientY: c.at ? c.at.y : r.top + r.height / 2 };
    ['pointerdown', 'mousedown', 'pointerup', 'mouseup'].forEach(function (k) { try { el.dispatchEvent(k.indexOf('pointer') === 0 ? new PointerEvent(k, o) : new MouseEvent(k, o)); } catch (x) { } });
    el.click();
    return { ok: true };
  }

  // Where a trusted click on element P.id lands (D20): the same checks as
  // click, then the centre of its box in viewport CSS pixels (with P.at,
  // that point). Refused when another element (a banner, a dialog) would
  // get the click there.
  function aimClick(P) {
    var c = clickable(P); if (c.error) return c;
    if (c.at) return { ok: true, x: c.at.x, y: c.at.y };
    var r = c.el.getBoundingClientRect(), x = Math.round(r.left + r.width / 2), y = Math.round(r.top + r.height / 2);
    var miss = missAt(c.el, x, y); if (miss) return { error: miss };
    return { ok: true, x: x, y: y };
  }

  // Element P.id if text may be typed into it (the checks of click, plus
  // read-only, secret and non-text fields); scrolled into view (with P.at:
  // still at that point, onPoint), focused.
  function typable(P) {
    var el = pick(P); if (!el) return { error: 'stale' };
    if (relabeled(el, P)) return { error: 'stale' };
    if (el.disabled || el.readOnly) return { error: 'disabled' };
    var f = fieldInfo(el);
    if (secret(el, f)) return { error: 'sensitive' };
    if (f.type === 'checkbox' || f.type === 'radio' || f.type === 'file' || f.type === 'submit' || f.type === 'button') return { error: 'not_text' };
    if (f.tag !== 'select' && f.tag !== 'input' && f.tag !== 'textarea' && !el.isContentEditable) return { error: 'not_text' };
    if (P.at) { var at = onPoint(el, P.at); if (at.error) return at; }
    else el.scrollIntoView({ block: 'center', behavior: 'instant' });
    if (el.focus) el.focus({ preventScroll: true });
    return { el: el, f: f };
  }

  // The option of select `el` matching `text` (exact text or value, then
  // a part of the text); -1 when none does.
  function optionIndex(el, text) {
    var want = String(text).trim().toLowerCase();
    for (var i = 0; i < el.options.length; i++) { var o = el.options[i]; if (o.text.trim().toLowerCase() === want || String(o.value).toLowerCase() === want) return i; }
    for (var j = 0; j < el.options.length; j++) { if (el.options[j].text.toLowerCase().indexOf(want) >= 0) return j; }
    return -1;
  }

  // Select the option of `el` matching `text`.
  function choose(el, text) {
    var idx = optionIndex(el, text);
    if (idx < 0) return { error: 'no_option' };
    el.selectedIndex = idx; el.dispatchEvent(new Event('input', { bubbles: true })); el.dispatchEvent(new Event('change', { bubbles: true }));
    return { ok: true };
  }

  function markTyped(el) {
    if (!w.__nanTyped) Object.defineProperty(w, '__nanTyped', { value: new WeakSet(), configurable: true, enumerable: false });
    w.__nanTyped.add(el);
  }

  // Select everything in a text field, so typed text replaces it.
  function selectAll(el, f) {
    if (f.tag === 'input' || f.tag === 'textarea') { el.select(); return; }
    var sel = w.getSelection(), rg = d.createRange(); rg.selectNodeContents(el); sel.removeAllRanges(); sel.addRange(rg);
  }

  // Type P.text into element P.id (a select picks the matching option).
  function type(P) {
    var t = typable(P); if (t.error) return t;
    var el = t.el, f = t.f;
    if (f.tag === 'select') {
      var chosen = choose(el, P.text); if (chosen.error) return chosen;
    } else if (f.tag === 'input' || f.tag === 'textarea') {
      var proto = f.tag === 'textarea' ? w.HTMLTextAreaElement.prototype : w.HTMLInputElement.prototype;
      var setter = Object.getOwnPropertyDescriptor(proto, 'value').set;
      setter.call(el, P.text);
      el.dispatchEvent(new InputEvent('input', { bubbles: true, inputType: 'insertText', data: P.text }));
      el.dispatchEvent(new Event('change', { bubbles: true }));
    } else {
      selectAll(el, f);
      if (!d.execCommand('insertText', false, P.text)) { el.textContent = P.text; el.dispatchEvent(new InputEvent('input', { bubbles: true })); }
    }
    markTyped(el);
    if (P.submit) {
      var form = el.form || el.closest('form');
      if (form && form.requestSubmit) { form.requestSubmit(); }
      else if (form) { form.submit(); }
      else { ['keydown', 'keypress', 'keyup'].forEach(function (k) { el.dispatchEvent(new KeyboardEvent(k, { key: 'Enter', code: 'Enter', keyCode: 13, which: 13, bubbles: true, cancelable: true })); }); }
    }
    return { ok: true };
  }

  // Get element P.id ready for trusted typing (D20): the same checks as
  // type, then focus it and select its content, so the text the browser
  // inserts replaces it. A dropdown is never changed here: the answer
  // names the option matching P.text, whose text the browser types for
  // Chrome's own type-ahead to pick; a blur and a focus start a fresh
  // type-ahead, so earlier keys do not count.
  function aimType(P) {
    var t = typable(P); if (t.error) return t;
    if (t.f.tag === 'select') {
      var idx = optionIndex(t.el, P.text); if (idx < 0) return { error: 'no_option' };
      t.el.blur(); t.el.focus({ preventScroll: true });
      markTyped(t.el);
      return { ok: true, option: t.el.options[idx].text.trim(), index: idx };
    }
    selectAll(t.el, t.f);
    markTyped(t.el);
    return { ok: true };
  }

  // Whether select P.id now has option P.index selected: the trusted
  // typing aimType prepared landed there.
  function chosen(P) {
    var el = pick(P); if (!el || !el.options) return { error: 'stale' };
    return { ok: true, done: el.selectedIndex === P.index };
  }

  function scroll(P) {
    var vh = w.innerHeight || 800, before = Math.round(w.scrollY || 0);
    if (P.direction === 'down') w.scrollBy(0, vh * 0.85);
    else if (P.direction === 'up') w.scrollBy(0, -vh * 0.85);
    else if (P.direction === 'top') w.scrollTo(0, 0);
    else if (P.direction === 'bottom') w.scrollTo(0, (d.documentElement.scrollHeight || 0));
    return { ok: true, moved: Math.round(w.scrollY || 0) !== before };
  }

  function waitSelector(P) {
    var el = null; try { el = d.querySelector(P.selector); } catch (x) { return { error: 'bad_selector' }; }
    return { ok: true, found: !!el && vis(el) };
  }

  // The element at viewport point (P.x, P.y) of the last screenshot (D21):
  // the interactive element there (or the element itself), registered and
  // described, with the address and scroll the core compares with the
  // screenshot's. An embedded frame there (even inside an open shadow
  // root) is described as itself, never as an interactive ancestor or
  // shadow host, so the core sees it is a frame and refuses it.
  function point(P) {
    var hit = d.elementFromPoint(P.x, P.y); if (!hit) return { error: 'no_element' };
    var deep = deepHit(P.x, P.y);
    var el = deep && FRAME.test(deep.tagName) ? deep : (hit.closest(SEL) || hit);
    var out = describeElement(el);
    out.id = idFor(registry(), el);
    out.url = String(w.location.href);
    out.scroll_y = Math.round(w.scrollY || 0);
    return out;
  }

  function back() {
    var before = String(w.location.href); w.history.back(); return { ok: true, before: before };
  }

  return { read: read, describe: describe, click: click, aimClick: aimClick, type: type, aimType: aimType, chosen: chosen, scroll: scroll, waitSelector: waitSelector, point: point, back: back };
}
