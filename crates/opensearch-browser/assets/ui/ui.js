// Shared by every internal page. Commands reach the browser only through osSend, which is
// given to the browser's own pages and never to a website.
//   data-send="command"         on a button or radio sends that command when used; a select sends
//                               command:value and a checkbox command:on or command:off
//   <form data-send="prefix:">  sends the prefix followed by the form's first input,
//                               trimmed unless the form also has data-exact
//   <form data-send-all="prefix:">  sends the prefix followed by every named field as JSON
//   data-nav                    on a link opens its address through the browser
//   data-nav-all                on an element does the same for every link inside it
//   data-send-selection="prefix:"  on a button sends the prefix and the words selected on the page
//   data-ask="question"         asks before sending
// The browser changes the page in place through osShow, so what is set up for single elements
// belongs in setUp, which runs for every part that is new.
document.addEventListener('click', (e) => {
  const link = e.target.closest('a[data-nav], [data-nav-all] a[href]');
  if (link) {
    e.preventDefault();
    osSend('nav:' + link.getAttribute('href'));
    return;
  }
  const marker = e.target.closest('button[data-send-selection]');
  if (marker) {
    const words = getSelection().toString().trim();
    if (words) osSend(marker.dataset.sendSelection + words);
    return;
  }
  const button = e.target.closest('button[data-send]');
  if (!button) return;
  const ask = button.dataset.ask;
  if (ask) {
    if (confirm(ask)) osSend(button.dataset.send);
  } else {
    osSend(button.dataset.send);
  }
});
// Pressing a button would otherwise clear the selection it is about to send.
document.addEventListener('mousedown', (e) => {
  if (e.target.closest('button[data-send-selection]')) e.preventDefault();
});
document.addEventListener('change', (e) => {
  const { target } = e;
  if (target.matches('input[type=radio][data-send]')) osSend(target.dataset.send);
  else if (target.matches('select[data-send]')) osSend(target.dataset.send + ':' + target.value);
  else if (target.matches('input[type=checkbox][data-send]')) {
    osSend(target.dataset.send + (target.checked ? ':on' : ':off'));
  }
});
document.addEventListener('submit', (e) => {
  if (e.target.dataset.sendAll) {
    e.preventDefault();
    const values = {};
    for (const field of e.target.elements) {
      if (!field.name || field.disabled) continue;
      if (field.type === 'checkbox') values[field.name] = field.checked;
      else if (field.type !== 'radio' || field.checked) values[field.name] = field.value;
    }
    osSend(e.target.dataset.sendAll + JSON.stringify(values));
    sent(e.target);
    return;
  }
  const prefix = e.target.dataset.send;
  if (!prefix) return;
  e.preventDefault();
  const input = e.target.querySelector('input');
  const value = 'exact' in e.target.dataset ? input.value : input.value.trim();
  if (value) { osSend(prefix + value); sent(e.target); }
  else input.focus();
});

// What was sent is no longer being filled in, so it is not kept when the page changes.
const sent = (form) => { for (const field of form.elements) field.defaultValue = field.value; };

// Suggestions under a search field, from words already in the library.
const suggest = (form) => {
  const input = form.querySelector('input');
  const list = form.querySelector('ul');
  if (!list) return;
  const words = JSON.parse(list.dataset.words);
  let at = -1;
  const close = () => {
    list.hidden = true;
    list.replaceChildren();
    at = -1;
    input.setAttribute('aria-expanded', 'false');
    input.removeAttribute('aria-activedescendant');
  };
  const pick = (i) => {
    const items = [...list.children];
    at = (i + items.length) % items.length;
    items.forEach((li, n) => li.setAttribute('aria-selected', String(n === at)));
    input.setAttribute('aria-activedescendant', items[at].id);
  };
  input.addEventListener('input', () => {
    close();
    const typed = input.value.trim().toLowerCase();
    if (!typed) return;
    const found = words.filter((w) => w.startsWith(typed) && w !== typed).slice(0, 6);
    if (!found.length) return;
    list.replaceChildren(...found.map((word, n) => {
      const li = document.createElement('li');
      li.id = 'word-' + n;
      li.role = 'option';
      li.textContent = word;
      li.addEventListener('mousedown', (e) => {
        e.preventDefault();
        osSend('search:' + word);
      });
      return li;
    }));
    list.hidden = false;
    input.setAttribute('aria-expanded', 'true');
  });
  input.addEventListener('keydown', (e) => {
    if (list.hidden) return;
    if (e.key === 'ArrowDown') { e.preventDefault(); pick(at + 1); }
    else if (e.key === 'ArrowUp') { e.preventDefault(); pick(at < 0 ? -1 : at - 1); }
    else if (e.key === 'Escape') close();
    else if (e.key === 'Enter' && at >= 0) { e.preventDefault(); osSend('search:' + list.children[at].textContent); }
  });
  input.addEventListener('blur', close);
};

// "Show" beside a passphrase field.
const reveal = (button) => {
  button.addEventListener('click', () => {
    const input = document.getElementById(button.dataset.show);
    const show = input.type === 'password';
    input.type = show ? 'text' : 'password';
    button.textContent = show ? 'Hide' : 'Show';
    button.setAttribute('aria-pressed', String(show));
  });
};

// "/" moves to the search field, as on most search sites.
document.addEventListener('keydown', (e) => {
  if (e.key !== '/' || e.ctrlKey || e.metaKey || e.altKey || e.target.matches('input, textarea, select')) return;
  const input = document.querySelector('form.search input');
  if (input) { e.preventDefault(); input.focus(); input.select(); }
});

// Motion. base.css holds the animations; <html data-how> says how the page came: "new" in a new
// tab, "forward", "back", or "same" when only something on it changed.
const still = matchMedia('(prefers-reduced-motion: reduce)');
const toNumber = (text) => Number(text.replace(/,/g, ''));

// Counts up or down to `text`, starting from `from`.
const countTo = (element, text, from) => {
  const to = toNumber(text);
  element.osTarget = text;
  if (still.matches || document.hidden || !Number.isFinite(to) || !Number.isFinite(from) || from === to) {
    element.textContent = text;
    return;
  }
  const began = performance.now();
  const step = (now) => {
    if (element.osTarget !== text) return;
    const done = Math.min(1, Math.max(0, now - began) / 600);
    element.textContent = done === 1 ? text : Math.round(from + (to - from) * (1 - (1 - done) ** 4)).toLocaleString('en-US');
    if (done < 1) requestAnimationFrame(step);
  };
  requestAnimationFrame(step);
};
window.osNumber = (id, text) => {
  const element = document.getElementById(id);
  if (element && element.osTarget !== text) countTo(element, text, toNumber(element.osTarget ?? element.textContent));
};

const within = (root, selector) => [...(root.matches(selector) ? [root] : []), ...root.querySelectorAll(selector)];
const setUp = (root) => {
  within(root, 'form.search').forEach(suggest);
  within(root, 'button[data-show]').forEach(reveal);
};
// The order in which things come in.
const number = (elements) => elements.forEach((element, i) => element.style.setProperty('--i', Math.min(i, 12)));

const main = () => document.querySelector('main');
// What a page is made of: a page beside the menu keeps its own parts in .sheet.
const holder = (page) => page.querySelector(':scope > .sheet, :scope > .column > .sheet') ?? page;
const htmlOf = (page) => [...holder(page).children].map((part) => part.outerHTML);
// The HTML each part of the page was made from, to see which parts have changed.
let sources = [];
const arrive = () => {
  setUp(main());
  number([...document.querySelectorAll('main.board .tile, .paged .tile, .sheet')]);
  number([...document.querySelectorAll('.hits > li, .images > li')]);
  if (document.documentElement.dataset.how !== 'same') {
    for (const element of document.querySelectorAll('.number')) countTo(element, element.textContent, 0);
  }
};

// Replaces only the parts of the page that are different, and keeps what is being typed.
const change = (next) => {
  const parts = [...holder(next).children];
  const before = [...holder(main()).children];
  const html = parts.map((part) => part.outerHTML);
  if (before.length !== parts.length || before.length !== sources.length || next.className !== main().className) {
    main().replaceWith(next);
    sources = html;
    setUp(next);
    return;
  }
  parts.forEach((part, i) => {
    if (html[i] === sources[i]) return;
    const old = before[i];
    const links = new Set([...old.querySelectorAll('.hits a, .images a')].map((a) => a.href));
    const numbers = [...old.querySelectorAll('.number')].map((n) => toNumber(n.osTarget ?? n.textContent));
    old.replaceWith(part);
    setUp(part);
    part.querySelectorAll('.number').forEach((n, at) => countTo(n, n.textContent, numbers[at]));
    const fresh = [...part.querySelectorAll('.hits > li, .images > li')].filter((li) => !links.has(li.querySelector('a')?.href));
    number(fresh);
    fresh.forEach((li) => li.classList.add('fresh'));
    if (part.matches('.note')) part.classList.add('fresh');
    part.querySelectorAll('.note').forEach((note) => note.classList.add('fresh'));
  });
  sources = html;
};
const typing = 'input:not([type=checkbox], [type=radio], [type=password]), textarea';
const nameOf = (field) => field.id || field.name || field.getAttribute('aria-label');
const changeKeeping = (next) => {
  const typed = [...main().querySelectorAll(typing)].filter((field) => field.value !== field.defaultValue);
  const active = document.activeElement;
  const focused = active?.matches(typing) && { name: nameOf(active), at: [active.selectionStart, active.selectionEnd] };
  const open = [...main().querySelectorAll('details[open] > summary')].map((summary) => summary.textContent);
  change(next);
  const fields = [...main().querySelectorAll(typing)];
  for (const old of typed) {
    const field = fields.find((f) => nameOf(f) === nameOf(old));
    if (field && !old.isConnected) field.value = old.value;
  }
  if (focused && !active.isConnected) {
    const field = fields.find((f) => nameOf(f) === focused.name);
    field?.focus({ preventScroll: true });
    try { field?.setSelectionRange(...focused.at); } catch { /* Not every kind of field has a selection. */ }
  }
  for (const summary of main().querySelectorAll('details > summary')) {
    if (open.includes(summary.textContent)) summary.parentElement.open = true;
  }
};

// Shows the page `number`. A page that a later one has overtaken is left out.
let shown = 0;
const ownStyle = document.createElement('style');
document.head.prepend(ownStyle);
let moving;
window.osShow = (number, title, style, body, how) => {
  const draw = () => {
    if (number < shown) return;
    shown = number;
    // Photos are large, so only those of the page shown are kept.
    if (style !== ownStyle.textContent) ownStyle.textContent = style;
    document.title = title;
    document.documentElement.dataset.how = how;
    const made = document.createElement('template');
    made.innerHTML = body;
    const next = document.adoptNode(made.content.querySelector('main'));
    if (how === 'same') {
      changeKeeping(next);
    } else {
      sources = htmlOf(next);
      main().replaceWith(next);
      scrollTo(0, 0);
      arrive();
      next.querySelector('[autofocus]')?.focus({ preventScroll: true });
    }
    osSend('drawn:' + number);
  };
  moving?.skipTransition();
  moving = undefined;
  // WebKitGTK 2.52 crashes when it is asked for a view transition, so only Chromium is.
  const travels = window.chrome && document.startViewTransition && !still.matches && !document.hidden;
  if (how === 'same' || how === 'new' || !travels) draw();
  else {
    moving = document.startViewTransition(draw);
    // One that is overtaken by the next ends early, which is no error.
    for (const end of [moving.ready, moving.finished]) end.catch(() => {});
  }
};

// Nothing keeps moving in a window that is not being used. Either the page or the window around
// it has the keyboard, and the browser says when the window has lost it.
let away = false;
const rest = () => document.documentElement.classList.toggle('resting', document.hidden || (away && !document.hasFocus()));
window.osAway = (isAway) => { away = isAway; rest(); };
addEventListener('focus', rest);
addEventListener('blur', rest);
document.addEventListener('visibilitychange', rest);

if (main()) {
  sources = htmlOf(main());
  arrive();
}
