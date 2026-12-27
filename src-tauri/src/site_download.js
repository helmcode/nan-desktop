// Runs in the opaque site frame. It has no IPC or network access. The
// parent treats this entire message as untrusted and asks before saving.
(() => {
  const maxBytes = 20 * 1024 * 1024;
  const fail = () => parent.postMessage({ type: "site-download-error" }, "*");

  // Keep the Blob itself until revoke, so we never need fetch or a looser
  // connect-src. A detached link may be revoked immediately after click().
  const blobs = new Map();
  const create = URL.createObjectURL.bind(URL);
  const revoke = URL.revokeObjectURL.bind(URL);
  URL.createObjectURL = (value) => {
    const url = create(value);
    if (value instanceof Blob) blobs.set(url, value);
    return url;
  };
  URL.revokeObjectURL = (url) => {
    blobs.delete(url);
    revoke(url);
  };

  function offer(link) {
    if (!link.hasAttribute("download")) return false;
    const url = link.href;
    if (!url.startsWith("blob:") && !url.startsWith("data:")) return false;
    const name = link.download || "download";
    const send = (bytesB64) => parent.postMessage({ type: "site-download", name, bytesB64 }, "*");
    try {
      let blob;
      if (url.startsWith("blob:")) {
        blob = blobs.get(url);
      } else {
        const comma = url.indexOf(",");
        if (comma < 0 || url.length > 3 * maxBytes) throw Error();
        const value = url.slice(comma + 1).split("#", 1)[0];
        if (/;base64$/i.test(url.slice(0, comma))) {
          const encoded = decodeURIComponent(value).replace(/\s/g, "");
          if (encoded.length > Math.ceil(maxBytes / 3) * 4) throw Error();
          send(btoa(atob(encoded)));
          return true;
        }
        // Percent escapes in data URLs represent bytes, including non-UTF8.
        const raw = value.replace(/%([a-f0-9]{2})/gi, (_, hex) => String.fromCharCode(parseInt(hex, 16)));
        if (raw.length > maxBytes) throw Error();
        send(btoa(raw));
        return true;
      }
      if (!blob || blob.size > maxBytes) throw Error();
      const reader = new FileReader();
      reader.onerror = fail;
      reader.onload = () => send(reader.result.slice(reader.result.indexOf(",") + 1));
      reader.readAsDataURL(blob);
    } catch {
      fail();
    }
    return true;
  }

  document.addEventListener("click", (event) => {
    const link = event.target.closest?.("a[download]");
    if (link && !event.defaultPrevented && offer(link)) event.preventDefault();
  }, true);
  const click = HTMLAnchorElement.prototype.click;
  HTMLAnchorElement.prototype.click = function () {
    if (this.isConnected || !offer(this)) click.call(this);
  };
})();
