((data) => {
  if (location.origin !== data.origin) return false;
  const visible = (el) => {
    if (el.disabled || el.readOnly) return false;
    const style = getComputedStyle(el);
    const box = el.getBoundingClientRect();
    return style.visibility !== "hidden" && style.display !== "none"
      && Number(style.opacity) !== 0 && box.width > 1 && box.height > 1;
  };
  const set = (el, value) => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(el, value);
    el.dispatchEvent(new Event("input", { bubbles: true }));
    el.dispatchEvent(new Event("change", { bubbles: true }));
  };
  const inputs = Array.from(document.querySelectorAll("input"));
  const password = inputs.find((el) =>
    el.type === "password" && el.autocomplete !== "new-password" && visible(el));
  if (!password) return false;
  const before = inputs.slice(0, inputs.indexOf(password)).reverse().filter((el) =>
    el.form === password.form && ["text", "email", "tel"].includes(el.type) && visible(el));
  const username = before.find((el) => el.autocomplete.includes("username")) || before[0];
  if (username && data.username) set(username, data.username);
  set(password, data.password);
  return true;
})
