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
    return;
  }
  const prefix = e.target.dataset.send;
  if (!prefix) return;
  e.preventDefault();
  const input = e.target.querySelector('input');
  const value = 'exact' in e.target.dataset ? input.value : input.value.trim();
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
