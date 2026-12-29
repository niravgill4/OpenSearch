(function () {
  "use strict";
  var MAX_ITEMS = 150;
  var MARK = "data-os-assist-id";
  var USABLE = "a[href], button, input:not([type=hidden]), select, textarea, summary, " +
    "[role=button], [role=link], [contenteditable=''], [contenteditable=true], [onclick]";

  function cut(value, length) {
    return String(value == null ? "" : value).replace(/\s+/g, " ").trim().slice(0, length);
  }

  function visible(el) {
    var box = el.getBoundingClientRect();
    if (box.width < 2 || box.height < 2) return false;
    if (box.bottom <= 0 || box.right <= 0) return false;
    if (box.top >= window.innerHeight || box.left >= window.innerWidth) return false;
    if (el.checkVisibility && !el.checkVisibility({
      checkOpacity: true, opacityProperty: true,
      checkVisibilityCSS: true, visibilityProperty: true
    })) return false;
    var style = window.getComputedStyle(el);
    return style.visibility !== "hidden" && style.display !== "none" && style.opacity !== "0";
  }

  // What the thing is called on screen. What has been typed into a field is never read.
  function label(el) {
    var named = el.getAttribute("aria-label");
    if (!named && el.labels && el.labels.length) named = el.labels[0].innerText;
    if (!named && el.tagName === "INPUT" &&
        ["submit", "button", "reset"].indexOf(el.type) >= 0) {
      named = el.value || (el.type === "submit" ? "Submit" : el.type);
    }
    if (!named) named = el.getAttribute("placeholder");
    if (!named && ["INPUT", "SELECT", "TEXTAREA"].indexOf(el.tagName) < 0 &&
        !el.isContentEditable) {
      named = el.innerText;
    }
    if (!cut(named, 1)) {
      var image = el.querySelector("img[alt]");
      named = (image && image.alt) || el.getAttribute("alt") || el.getAttribute("title");
    }
    return cut(named, 100);
  }

  function absolute(address) {
    try {
      return new URL(address, document.baseURI).href.slice(0, 2048);
    } catch (e) {
      return null;
    }
  }

  // Attributes, not properties: a field named "action" would hide the property.
  function destination(el) {
    var form = el.form || el.closest("form");
    if (!form) return null;
    return absolute(el.getAttribute("formaction") || form.getAttribute("action") ||
      document.URL);
  }

  Array.prototype.forEach.call(document.querySelectorAll("[" + MARK + "]"), function (el) {
    el.removeAttribute(MARK);
  });

  var items = [];
  var all = document.querySelectorAll(USABLE);
  for (var i = 0; i < all.length && items.length < MAX_ITEMS; i++) {
    var el = all[i];
    if (el.disabled || !visible(el)) continue;
    var id = items.length + 1;
    el.setAttribute(MARK, String(id));
    var link = el.closest("a[href]");
    items.push({
      id: id,
      tag: el.tagName.toLowerCase(),
      type: cut(el.tagName === "BUTTON" || el.tagName === "INPUT" ? el.type : "", 30),
      role: cut(el.getAttribute("role"), 30),
      editable: !!el.isContentEditable,
      label: label(el),
      href: link ? absolute(link.getAttribute("href")) : null,
      autocomplete: cut(el.getAttribute("autocomplete"), 100),
      name: cut([el.getAttribute("name"), el.id].join(" "), 100),
      form: !!(el.form || el.closest("form")),
      action: destination(el),
      download: !!(link && link.hasAttribute("download"))
    });
  }

  var text = document.body ? document.body.innerText : "";
  return JSON.stringify({
    title: cut(document.title, 300),
    text: String(text).replace(/[ \t]+/g, " ").replace(/\n{2,}/g, "\n").slice(0, 6000),
    elements: items
  });
})()
