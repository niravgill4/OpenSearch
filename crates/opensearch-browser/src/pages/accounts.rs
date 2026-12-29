//! Saved sign-ins and email aliases.

use opensearch_identity::aliases::AliasBook;
use opensearch_identity::passkeys::PasskeyStore;
use opensearch_identity::passwords::{Login, PasswordStore};

use super::{button, field_form, input, note, small_button, switch, when};
use crate::private_data::AliasAccount;
use crate::search_page::{count, escape_html, page_shell};

pub fn needs_vault(title: &str, does: &str) -> String {
    page_shell(
        title,
        &format!(
            r#"<h1>{title}</h1><p>Your vault {does}, so open it first.</p>
<div class="actions"><button class="primary" data-send="open_vault">Open your vault</button></div>"#
        ),
    )
}

pub struct PasswordsView<'a> {
    pub store: &'a PasswordStore,
    pub passkeys: &'a PasskeyStore,
    pub find: &'a str,
    /// The sign-in shown in full.
    pub shown: Option<&'a Login>,
    /// A website to suggest for a new sign-in.
    pub site: String,
    /// A new password made for the form.
    pub draft: Option<&'a str>,
    pub confirm_person: bool,
    pub can_confirm: bool,
    pub now: u64,
    pub notice: Option<&'a str>,
}

pub fn passwords(view: &PasswordsView) -> String {
    let logins: Vec<&Login> =
        if view.find.is_empty() { view.store.logins.iter().collect() } else { view.store.search(view.find) };
    let rows: String = logins
        .iter()
        .map(|l| {
            format!(
                "<tr><td>{}</td><td>{}</td><td>{} {}</td></tr>",
                escape_html(&l.site),
                escape_html(&l.username),
                small_button(&format!("password_copy:{}", l.id), "Copy password"),
                small_button(&format!("password_show:{}", l.id), "Show"),
            )
        })
        .collect();
    let list = match (rows.is_empty(), view.find.is_empty()) {
        (false, _) => format!("<table><thead><tr><th>Website</th><th>User name</th><th></th></tr></thead><tbody>{rows}</tbody></table>"),
        (true, true) => r#"<p>No passwords yet. Add one below, or bring them over from another browser.</p><div class="actions"><button data-send="go:opensearch://import">Import passwords</button></div>"#.to_string(),
        (true, false) => format!("<p>No sign-in matches “{}”.</p>", escape_html(view.find)),
    };
    let find = if view.store.logins.len() > 8 || !view.find.is_empty() {
        field_form("passwords_find", "Find a sign-in", view.find, "", "Find")
    } else {
        String::new()
    };
    let confirm = if view.can_confirm {
        switch("confirm_person", view.confirm_person, "Ask for Windows Hello before a password is shown, copied or filled in")
    } else {
        String::new()
    };
    page_shell(
        "Passwords",
        &format!(
            r#"<h1>Passwords</h1>{note}{shown}{find}{list}{health}{confirm}
<h2>Add a sign-in</h2>
<form data-send-all="password_add:">
{site}{username}
<label for="password">Password</label><div class="row"><input id="password" name="password" type="password" value="{draft}" autocomplete="off" spellcheck="false" placeholder="Leave empty for a new strong one"><button type="button" data-show="password">Show</button></div>
{totp}
<label for="notes">Notes</label><textarea id="notes" name="notes" rows="3"></textarea>
<div class="actions"><button class="primary">Save</button></div></form>
<div class="actions">{random}{words}</div>
<h2>Passkeys</h2>
{passkeys}
<h2>Good to know</h2>
<p>When a page has a password field and you have a sign-in for that website, OpenSearch offers to fill it in. It never fills one in on another website, so a copy of a sign-in page gets nothing. New sign-ins are not saved by themselves: add them here.</p>"#,
            passkeys = passkeys(view.passkeys, view.now),
            note = note(view.notice),
            shown = view.shown.map(|l| login(l, view.now)).unwrap_or_default(),
            health = health(view.store),
            site = input("site", "Website", &view.site, "example.com"),
            username = input("username", "User name or email", "", ""),
            draft = escape_html(view.draft.unwrap_or_default()),
            totp = input("totp", "Key for one-time codes, if the website gave you one", "", ""),
            random = button("password_generate:random", "Suggest a random password"),
            words = button("password_generate:words", "Suggest one made of words"),
        ),
    )
}

fn passkeys(store: &PasskeyStore, now: u64) -> String {
    let rows: String = store
        .passkeys
        .iter()
        .map(|p| {
            let used = if p.last_used == 0 { "not yet".to_string() } else { when(now, p.last_used) };
            format!(
                r#"<tr><td>{}</td><td>{}</td><td>{used}</td><td><button class="link" data-send="passkey_delete:{}" data-ask="Delete this passkey? If it is your only way into the account, you will be locked out.">Delete</button></td></tr>"#,
                escape_html(&p.rp_id),
                escape_html(&p.user_name),
                escape_html(&p.id),
            )
        })
        .collect();
    let list = if rows.is_empty() {
        String::new()
    } else {
        format!("<table><thead><tr><th>Website</th><th>User name</th><th>Used</th><th></th></tr></thead><tbody>{rows}</tbody></table>")
    };
    format!("{list}<p>When a website offers to make a passkey, OpenSearch asks whether to keep it here in your vault. It then signs you in without a password, on that website only, and moves with your vault to your other devices.</p>")
}

fn login(login: &Login, now: u64) -> String {
    let code = login
        .totp_code(now)
        .map(|code| format!("<dt>One-time code</dt><dd>{} {}</dd>", escape_html(&code), small_button(&format!("password_show:{}", login.id), "New code")))
        .unwrap_or_default();
    let notes = match login.notes.expose() {
        "" => String::new(),
        notes => format!("<dt>Notes</dt><dd>{}</dd>", escape_html(notes)),
    };
    format!(
        r#"<h2>{site}</h2><dl><dt>User name</dt><dd>{user}</dd><dt>Password</dt><dd><code>{password}</code></dd>{code}{notes}</dl>
<div class="actions">{copy}<button data-send="go:opensearch://passwords">Hide</button><button class="danger" data-send="password_delete:{id}" data-ask="Delete this sign-in? It cannot be brought back.">Delete</button></div>"#,
        site = escape_html(&login.site),
        user = escape_html(&login.username),
        password = escape_html(login.password.expose()),
        copy = button(&format!("password_copy:{}", login.id), "Copy password"),
        id = escape_html(&login.id),
    )
}

fn health(store: &PasswordStore) -> String {
    let names = |logins: &[&Login]| {
        logins.iter().map(|l| escape_html(&l.site)).collect::<Vec<_>>().join(", ")
    };
    let weak = store.weak();
    let mut items = String::new();
    if !weak.is_empty() {
        items += &format!("<li>{} to guess: {}</li>", count(weak.len(), "password is easy", "passwords are easy"), names(&weak));
    }
    for group in store.reused() {
        items += &format!("<li>The same password is used on {}</li>", names(&group));
    }
    if items.is_empty() { String::new() } else { format!("<h2>Worth changing</h2><ul>{items}</ul>") }
}

pub fn aliases(book: &AliasBook, account: &AliasAccount, site: &str, notice: Option<&str>) -> String {
    let rows: String = book
        .records
        .iter()
        .rev()
        .map(|r| {
            format!(
                "<tr><td>{}</td><td>{}</td><td>{} {}</td></tr>",
                escape_html(&r.site),
                escape_html(&r.alias),
                small_button(&format!("copy:{}", r.alias), "Copy"),
                small_button(&format!("alias_remove:{}", r.alias), "Remove from this list"),
            )
        })
        .collect();
    let rows = if rows.is_empty() {
        "<p>No aliases yet.</p>".to_string()
    } else {
        format!("<table><thead><tr><th>Given to</th><th>Alias</th><th></th></tr></thead><tbody>{rows}</tbody></table>")
    };
    let saved = |key: &str| if key.is_empty() { "" } else { "Saved. Type a new one to replace it" };
    page_shell(
        "Email aliases",
        &format!(
            r#"<h1>Email aliases</h1><p>Give every website its own address. If one starts to receive junk, you know who passed it on.</p>{note}
<form data-send-all="alias_new:">{site}
<label for="service">Kind</label><select id="service" name="service"><option value="plus">Your own address with a tag (you+tag@…)</option><option value="addy">addy.io</option><option value="simplelogin">SimpleLogin</option></select>
<div class="actions"><button class="primary">Make an alias</button></div></form>
{rows}
<h2>Your accounts</h2>
<p>A tagged address needs no account, but a website can work out your real one from it. addy.io and SimpleLogin hide it, and need a key from their settings.</p>
<form data-send-all="alias_account:">{email}{addy}{domain}{simplelogin}<div class="actions"><button>Save</button></div></form>"#,
            note = note(notice),
            site = input("site", "Website", site, "example.com"),
            email = input("email", "Your email address", &account.email, "you@example.com"),
            addy = input("addy", "addy.io key", "", saved(account.addy_key.expose())),
            domain = input("domain", "addy.io domain", &account.addy_domain, "anonaddy.me"),
            simplelogin = input("simplelogin", "SimpleLogin key", "", saved(account.simplelogin_key.expose())),
        ),
    )
}
