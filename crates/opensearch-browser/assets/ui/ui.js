// Shared by every internal page. Commands reach the browser only through osSend, which is
// given to the browser's own pages and never to a website.
//   data-send="command"         on a button or radio sends that command when used
//   <form data-send="prefix:">  sends the prefix followed by the form's first input
//   data-nav                    on a link opens its address through the browser
//   data-ask="question"         asks before sending
document.addEventListener('click', (e) => {
  const link = e.target.closest('a[data-nav]');
  if (link) {
    e.preventDefault();
    osSend('nav:' + link.getAttribute('href'));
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
document.addEventListener('change', (e) => {
  if (e.target.matches('input[type=radio][data-send]')) osSend(e.target.dataset.send);
});
document.addEventListener('submit', (e) => {
  const prefix = e.target.dataset.send;
  if (!prefix) return;
  e.preventDefault();
  const input = e.target.querySelector('input');
  const value = input.type === 'password' ? input.value : input.value.trim();
  if (value) osSend(prefix + value);
  else input.focus();
});

// Suggestions under a search field, from words already in the library.
for (const form of document.querySelectorAll('form.search')) {
  const input = form.querySelector('input');
  const list = form.querySelector('ul');
  if (!list) continue;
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
}

// "Show" beside a passphrase field.
for (const button of document.querySelectorAll('button[data-show]')) {
  button.addEventListener('click', () => {
    const input = document.getElementById(button.dataset.show);
    const show = input.type === 'password';
    input.type = show ? 'text' : 'password';
    button.textContent = show ? 'Hide' : 'Show';
    button.setAttribute('aria-pressed', String(show));
  });
}

// "/" moves to the search field, as on most search sites.
document.addEventListener('keydown', (e) => {
  if (e.key !== '/' || e.ctrlKey || e.metaKey || e.altKey || e.target.matches('input, textarea, select')) return;
  const input = document.querySelector('form.search input');
  if (input) { e.preventDefault(); input.focus(); input.select(); }
});
