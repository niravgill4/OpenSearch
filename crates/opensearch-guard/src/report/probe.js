(() => {
  "use strict";
  const secret = "__OS_SECRET__";
  if (Object.prototype.hasOwnProperty.call(window, secret)) return;

  // Taken before any page script can replace them.
  const define = Object.defineProperty;
  const describe = Object.getOwnPropertyDescriptor;
  const keys = Object.keys;
  const create = Object.create;
  const apply = Reflect.apply;
  const stringify = JSON.stringify;
  const toText = String;
  const select = Document.prototype.querySelectorAll;
  const attribute = Element.prototype.getAttribute;

  const calls = create(null);
  const asked = create(null);
  const cookieNames = create(null);
  const storageKeys = create(null);
  const count = (kind) => { calls[kind] = (calls[kind] || 0) + 1; };
  const remember = (set, name) => {
    if (typeof name === "string" && keys(set).length < 500) set[name.slice(0, 64)] = true;
  };

  // A Proxy keeps the name, length and "[native code]" text of the original.
  const watch = (target, property, slot, note) => {
    const found = target && describe(target, property);
    if (!found || typeof found[slot] !== "function" || !found.configurable) return;
    found[slot] = new Proxy(found[slot], {
      apply(original, self, args) {
        try { note(args); } catch { /* counting must never break the page */ }
        return apply(original, self, args);
      },
    });
    define(target, property, found);
  };
  const method = (type, name, note) => watch(window[type] && window[type].prototype, name, "value", note);
  const getter = (type, name, note) => watch(window[type] && window[type].prototype, name, "get", note);
  const counted = (kind) => () => count(kind);

  method("HTMLCanvasElement", "toDataURL", counted("canvas_read"));
  method("HTMLCanvasElement", "toBlob", counted("canvas_read"));
  method("CanvasRenderingContext2D", "getImageData", counted("canvas_read"));
  method("CanvasRenderingContext2D", "measureText", counted("font_probe"));
  watch(document.fonts && Object.getPrototypeOf(document.fonts), "check", "value", counted("font_probe"));
  for (const gl of ["WebGLRenderingContext", "WebGL2RenderingContext"]) {
    method(gl, "getParameter", counted("webgl"));
    method(gl, "getExtension", counted("webgl"));
    method(gl, "getSupportedExtensions", counted("webgl"));
    method(gl, "readPixels", counted("canvas_read"));
  }
  method("OfflineAudioContext", "startRendering", counted("audio"));
  method("BaseAudioContext", "createOscillator", counted("audio"));
  method("BaseAudioContext", "createDynamicsCompressor", counted("audio"));
  method("RTCPeerConnection", "createDataChannel", counted("webrtc"));
  for (const name of ["userAgent", "platform", "languages", "hardwareConcurrency", "deviceMemory", "webdriver"]) {
    getter("Navigator", name, counted("navigator"));
  }
  getter("Navigator", "plugins", counted("plugins"));
  getter("Navigator", "mimeTypes", counted("plugins"));
  for (const name of ["width", "height", "availWidth", "availHeight", "colorDepth"]) {
    getter("Screen", name, counted("screen"));
  }

  watch(window.Document && Document.prototype, "cookie", "set", (args) => {
    if (typeof args[0] === "string") remember(cookieNames, args[0].split("=")[0].trim());
  });
  method("Storage", "setItem", (args) => remember(storageKeys, toText(args[0])));

  method("Geolocation", "getCurrentPosition", () => { asked.geolocation = true; });
  method("Geolocation", "watchPosition", () => { asked.geolocation = true; });
  method("MediaDevices", "getUserMedia", (args) => {
    if (args[0] && args[0].video) asked.camera = true;
    if (args[0] && args[0].audio) asked.microphone = true;
  });
  method("Clipboard", "readText", () => { asked.clipboard = true; });
  method("Clipboard", "read", () => { asked.clipboard = true; });
  watch(window.Notification, "requestPermission", "value", () => { asked.notifications = true; });

  // Field names and types only; values are never read.
  const report = () => {
    const fields = [];
    let password = false;
    let card = false;
    const inputs = apply(select, document, ["input, select, textarea"]);
    for (let i = 0; i < inputs.length && fields.length < 100; i += 1) {
      const read = (name) => apply(attribute, inputs[i], [name]) || "";
      const type = (read("type") || inputs[i].tagName).toLowerCase();
      if (type === "hidden") continue;
      const hints = [read("autocomplete"), read("name"), read("id")].join(" ");
      password = password || type === "password";
      card = card || /\bcc-|card.?num|cvc|cvv/i.test(hints);
      fields.push(toText(read("autocomplete") || read("name") || type).slice(0, 64));
    }
    return stringify({
      cookies_set: keys(cookieNames).length,
      storage_keys: keys(storageKeys).length,
      fingerprint_calls: calls,
      permission_requests: keys(asked),
      form_fields: fields,
      has_password_field: password,
      has_card_field: card,
      insecure: location.protocol === "http:" && !["localhost", "127.0.0.1", "[::1]"].includes(location.hostname),
    });
  };
  define(window, secret, { value: report });
})();
