//! Nearby devices, keeping in step, recovery, travel and personas.

use std::path::Path;

use opensearch_identity::Secret;

use super::{accounts::needs_vault, button, field_form, file_form, input, note, when};
use crate::features::Syncing;
use crate::search_page::{escape_html, page_shell};

fn passphrase(label: &str) -> String {
    format!(
        r#"<label for="passphrase">{label}</label><div class="row"><input id="passphrase" name="passphrase" type="password" autocomplete="off" required><button type="button" data-show="passphrase">Show</button></div>"#
    )
}

pub fn nearby(notice: Option<&str>) -> String {
    page_shell(
        "Nearby devices",
        &format!(
            r#"<h1>Nearby devices</h1><p>Send a file straight to another computer that runs OpenSearch on the same network. It is encrypted on the way and touches no server.</p>{note}
<h2>Send</h2>{send}
<h2>Receive</h2>
<form data-send-all="nearby_get:">{address}{code}<div class="actions"><button>Receive</button></div></form>
<h2>Keep your devices in step</h2><p>Bookmarks, passwords, projects and highlights can stay the same on all your computers.</p><div class="actions">{sync}</div>"#,
            note = note(notice),
            send = file_form("nearby_send", "The file’s location", "Send"),
            address = input("address", "Address shown on the other device", "", "192.168.1.20:51000"),
            code = input("code", "Code shown on the other device", "", "123456"),
            sync = button("go:opensearch://sync", "Set this up"),
        ),
    )
}

pub fn waiting(name: &str, code: &str, addresses: Vec<String>) -> String {
    let addresses: String = addresses.iter().map(|a| format!("<li><code>{}</code></li>", escape_html(a))).collect();
    page_shell(
        "Waiting",
        &format!(
            r#"<h1>Waiting for the other device</h1><p>On the other computer open Nearby devices and type one of these addresses and the code. This stops after five minutes.</p>
<dl><dt>File</dt><dd>{}</dd><dt>Code</dt><dd><code>{}</code></dd><dt>Address</dt><dd><ul>{addresses}</ul></dd></dl>
<p class="quiet">Windows may ask whether OpenSearch may accept connections on this network. Allow it on private networks only.</p>"#,
            escape_html(name),
            escape_html(code)
        ),
    )
}

pub fn sync(syncing: &Syncing, vault_open: bool, now: u64, notice: Option<&str>) -> String {
    if !vault_open {
        return needs_vault("Keep devices in step", "keeps what is shared between them");
    }
    let body = if syncing.folder.as_os_str().is_empty() {
        format!(
            r#"<form data-send-all="sync_setup:">{}{}<div class="actions"><button class="primary">Start</button></div></form>"#,
            input("folder", "A folder all your computers can reach", "", "C:\\Users\\you\\OneDrive\\OpenSearch"),
            passphrase("A passphrase, the same on every computer"),
        )
    } else {
        format!(
            r#"<dl><dt>Folder</dt><dd>{}</dd><dt>Last time</dt><dd>{}</dd></dl><div class="actions">{}{}</div>"#,
            escape_html(&syncing.folder.display().to_string()),
            if syncing.last == 0 { "Not yet".to_string() } else { when(now, syncing.last) },
            button("sync_now", "Bring into step now"),
            button("sync_stop", "Stop using this folder"),
        )
    };
    page_shell(
        "Keep devices in step",
        &format!(
            r#"<h1>Keep your devices in step</h1><p>There is no account and no OpenSearch server. Each computer leaves one encrypted file in a folder you choose, such as one that OneDrive, Dropbox or Syncthing copies between them. Whoever runs that folder sees only the size and time of the files.</p>{}{body}
<p>Bookmarks, passwords, aliases, projects and highlights are shared. Your history, library and settings are not.</p>"#,
            note(notice)
        ),
    )
}

pub fn recovery(vault_open: bool, kit: bool, notice: Option<&str>) -> String {
    let make = if vault_open {
        format!(
            r#"<h2>Make a recovery code</h2><form data-send-all="recovery_make:">{}
<label for="kind">Kind</label><select id="kind" name="kind"><option value="one">One code that I keep somewhere safe</option><option value="shares">Three codes for people I trust, any two of which work together</option></select>
<div class="actions"><button class="primary">Make it</button></div></form>{}"#,
            passphrase("Your vault’s passphrase"),
            if kit { "<p>You have made one before. A new one replaces it, and the old codes stop working.</p>" } else { "" },
        )
    } else {
        "<h2>Make a recovery code</h2><p>Open your vault first.</p>".to_string()
    };
    let restore = if kit && !vault_open {
        r#"<h2>Use a recovery code</h2><form data-send-all="recovery_use:"><label for="codes">Your code, or two of the three codes on separate lines</label><textarea id="codes" name="codes" rows="4" spellcheck="false" required></textarea><div class="actions"><button class="primary">Open my vault</button></div></form>"#
    } else {
        ""
    };
    page_shell(
        "Recovery",
        &format!(
            r#"<h1>Get back in if you forget</h1><p>Nobody can reset your passphrase, so make a recovery code while you still know it.</p>{note}{restore}{make}
<h2>If you lose this computer</h2><p>The code needs the files named opensearch.osvault and opensearch.recovery from OpenSearch’s data folder. Keep a copy of both somewhere else, such as a USB drive. They are useless to anyone without the code.</p>"#,
            note = note(notice)
        ),
    )
}

pub fn recovery_codes(codes: &[Secret]) -> String {
    let list: String = codes.iter().map(|c| format!("<li><code>{}</code></li>", escape_html(c.expose()))).collect();
    let words = if codes.len() == 1 {
        "Write this down and keep it somewhere safe. With your vault’s files, it opens the vault."
    } else {
        "Give each code to a different person. Any two of them open the vault together with its files, and one alone does nothing."
    };
    page_shell(
        "Your recovery code",
        &format!(
            r#"<h1>Write this down now</h1><p>{words} It is shown only this once.</p><ol>{list}</ol><div class="actions"><button class="primary" data-send="leave_view" data-ask="Have you written it down? It will not be shown again.">I have written it down</button></div>"#
        ),
    )
}

pub fn travel(has_vault: bool, notice: Option<&str>) -> String {
    let body = if has_vault {
        format!(
            r#"<h2>Before you leave</h2><p>OpenSearch puts your vault into one encrypted file in your Downloads folder, checks that it opens, and then erases the vault, its key and all website data here. Move the file somewhere you can reach later, not on this computer.</p>
<form data-send-all="travel_leave:">{}<div class="actions"><button class="danger">Make the file and erase everything here</button></div></form>"#,
            passphrase("A passphrase for the file")
        )
    } else {
        format!(
            r#"<h2>When you are back</h2><form data-send-all="travel_return:">{}{}<div class="actions"><button class="primary">Bring my vault back</button></div></form>"#,
            input("file", "The travel file’s location", "", "opensearch-travel.ostravel"),
            passphrase("The passphrase you chose for it"),
        )
    };
    page_shell(
        "Travel",
        &format!(
            "<h1>Travel without your vault</h1><p>If someone may make you open this computer, take nothing with you that they could read.</p>{}{body}",
            note(notice)
        ),
    )
}

pub fn ready_to_travel(file: &Path) -> String {
    page_shell(
        "Ready to travel",
        &format!(
            r#"<h1>Ready to travel</h1><p>Your vault is in this file and nowhere else on this computer:</p><p><code>{}</code></p><p>Move it off this computer now, for example to a USB drive at home. Then delete it here and empty the recycle bin. A drive can hold traces of deleted files, but they are encrypted.</p>"#,
            escape_html(&file.display().to_string())
        ),
    )
}

pub fn personas(list: &[String], current: &str, notice: Option<&str>) -> String {
    let rows: String = list
        .iter()
        .map(|name| {
            let shown = escape_html(name);
            format!(
                r#"<li>{shown} <button class="link" data-send="persona_open:{shown}">Open</button> <button class="link" data-send="persona_delete:{shown}" data-ask="Delete this persona with its vault, library and settings? This cannot be undone.">Delete</button></li>"#
            )
        })
        .collect();
    let here = if current.is_empty() { String::new() } else { format!("<p>This window is the persona {}.</p>", escape_html(current)) };
    page_shell(
        "Personas",
        &format!(
            r#"<h1>Personas</h1><p>A persona is a separate OpenSearch with its own vault, library, passwords and settings, in its own window. Websites cannot connect one to another by cookies or storage. They can still see the same internet address, unless one of them uses Tor.</p>{here}{}<ul>{rows}</ul>{}"#,
            note(notice),
            field_form("persona_new", "New persona", "", "Work, family, research", "Create"),
        ),
    )
}
