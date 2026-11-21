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
// longer visible is 'stale' and nothing is dispatched. The read nonce
// P.snap only identifies the read. Values of secret fields are never read
// back (D10).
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
  // elements near the viewport, tagged with the read nonce P.snap.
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
      page_has_password: !!d.querySelector('input[type=password]')
    };
  }

  // Click element P.id; P.label is the label the core approved (null: no check).
  function click(P) {
    var el = pick(P); if (!el) return { error: 'stale' };
    if (relabeled(el, P)) return { error: 'stale' };
    if (el.disabled) return { error: 'disabled' };
    el.scrollIntoView({ block: 'center', inline: 'center' });
    if (el.focus) el.focus({ preventScroll: true });
    var r = el.getBoundingClientRect(), o = { bubbles: true, cancelable: true, view: w, clientX: r.left + r.width / 2, clientY: r.top + r.height / 2 };
    ['pointerdown', 'mousedown', 'pointerup', 'mouseup'].forEach(function (k) { try { el.dispatchEvent(k.indexOf('pointer') === 0 ? new PointerEvent(k, o) : new MouseEvent(k, o)); } catch (x) { } });
    el.click();
    return { ok: true };
  }

  // Type P.text into element P.id (a select picks the matching option).
  function type(P) {
    var el = pick(P); if (!el) return { error: 'stale' };
    if (relabeled(el, P)) return { error: 'stale' };
    if (el.disabled || el.readOnly) return { error: 'disabled' };
    var f = fieldInfo(el);
    if (secret(el, f)) return { error: 'sensitive' };
    if (f.type === 'checkbox' || f.type === 'radio' || f.type === 'file' || f.type === 'submit' || f.type === 'button') return { error: 'not_text' };
    el.scrollIntoView({ block: 'center' });
    if (el.focus) el.focus({ preventScroll: true });
    if (f.tag === 'select') {
      var want = String(P.text).trim().toLowerCase(), idx = -1;
      for (var i = 0; i < el.options.length; i++) { var o = el.options[i]; if (o.text.trim().toLowerCase() === want || String(o.value).toLowerCase() === want) { idx = i; break; } }
      if (idx < 0) for (var j = 0; j < el.options.length; j++) { if (el.options[j].text.toLowerCase().indexOf(want) >= 0) { idx = j; break; } }
      if (idx < 0) return { error: 'no_option' };
      el.selectedIndex = idx; el.dispatchEvent(new Event('input', { bubbles: true })); el.dispatchEvent(new Event('change', { bubbles: true }));
    } else if (f.tag === 'input' || f.tag === 'textarea') {
      var proto = f.tag === 'textarea' ? w.HTMLTextAreaElement.prototype : w.HTMLInputElement.prototype;
      var setter = Object.getOwnPropertyDescriptor(proto, 'value').set;
      setter.call(el, P.text);
      el.dispatchEvent(new InputEvent('input', { bubbles: true, inputType: 'insertText', data: P.text }));
      el.dispatchEvent(new Event('change', { bubbles: true }));
    } else if (el.isContentEditable) {
      var sel = w.getSelection(), rg = d.createRange(); rg.selectNodeContents(el); sel.removeAllRanges(); sel.addRange(rg);
      if (!d.execCommand('insertText', false, P.text)) { el.textContent = P.text; el.dispatchEvent(new InputEvent('input', { bubbles: true })); }
    } else { return { error: 'not_text' }; }
    if (!w.__nanTyped) Object.defineProperty(w, '__nanTyped', { value: new WeakSet(), configurable: true, enumerable: false });
    w.__nanTyped.add(el);
    if (P.submit) {
      var form = el.form || el.closest('form');
      if (form && form.requestSubmit) { form.requestSubmit(); }
      else if (form) { form.submit(); }
      else { ['keydown', 'keypress', 'keyup'].forEach(function (k) { el.dispatchEvent(new KeyboardEvent(k, { key: 'Enter', code: 'Enter', keyCode: 13, which: 13, bubbles: true, cancelable: true })); }); }
    }
    return { ok: true };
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
  // screenshot's.
  function point(P) {
    var hit = d.elementFromPoint(P.x, P.y); if (!hit) return { error: 'no_element' };
    var el = hit.closest(SEL) || hit;
    var out = describeElement(el);
    out.id = idFor(registry(), el);
    out.url = String(w.location.href);
    out.scroll_y = Math.round(w.scrollY || 0);
    return out;
  }

  function back() {
    var before = String(w.location.href); w.history.back(); return { ok: true, before: before };
  }

  return { read: read, describe: describe, click: click, type: type, scroll: scroll, waitSelector: waitSelector, point: point, back: back };
}
