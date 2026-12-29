//! The browser's own pages, as the menu and the pages themselves list them.

pub struct Place {
    pub label: &'static str,
    pub command: &'static str,
    /// A character of the Phosphor font.
    pub icon: &'static str,
    /// The titles of the page itself and of those that belong to it.
    pub titles: &'static [&'static str],
}

pub struct Group {
    pub title: &'static str,
    /// The colour of its tiles, a class of `base.css`.
    pub colour: &'static str,
    pub places: &'static [Place],
}

const fn place(
    label: &'static str,
    command: &'static str,
    icon: &'static str,
    titles: &'static [&'static str],
) -> Place {
    Place { label, command, icon, titles }
}

pub static GROUPS: [Group; 4] = [
    Group {
        title: "Your pages",
        colour: "yellow",
        places: &[
            place("Library", "open_index", "\u{e758}", &["Library"]),
            place("Pages you’ve read", "go:opensearch://memory", "\u{e1a0}", &["Pages you’ve read", "Earlier versions"]),
            place("Bookmarks", "go:opensearch://bookmarks", "\u{e0ea}", &["Bookmarks"]),
            place("Projects", "go:opensearch://projects", "\u{e25a}", &["Projects"]),
            place("Saved for offline", "go:opensearch://offline", "\u{e20c}", &["Saved for offline", "Ready to travel", "Topic pack"]),
            place("Ask your library", "go:opensearch://ask", "\u{e16e}", &["Ask your library"]),
            place("Assistant", "go:opensearch://assistant", "\u{e762}", &["Assistant", "Local model"]),
            place("Spoken commands", "go:opensearch://voice", "\u{e326}", &["Spoken commands"]),
        ],
    },
    Group {
        title: "Privacy",
        colour: "mint",
        places: &[
            place("Vault", "open_vault", "\u{e308}", &["Vault", "Recovery", "Your recovery code"]),
            place("Passwords", "go:opensearch://passwords", "\u{e2d6}", &["Passwords", "Email aliases"]),
            place("Personas", "go:opensearch://personas", "\u{e756}", &["Personas"]),
            place("Connections made", "go:opensearch://receipt", "\u{e3ec}", &["Privacy receipt"]),
            place("Leak check", "go:opensearch://leaks", "\u{e210}", &["Leak check"]),
            place("Proof of age", "go:opensearch://age", "\u{e2c8}", &["Proof of age"]),
            place("Mixnet", "go:opensearch://mixnet", "\u{e422}", &["Mixnet"]),
            place("Masked windows", "go:opensearch://masked", "\u{e9f4}", &["Masked windows"]),
        ],
    },
    Group {
        title: "Bring in and send",
        colour: "coral",
        places: &[
            place("Import", "go:opensearch://import", "\u{e010}", &["Import"]),
            place("Nearby devices", "go:opensearch://nearby", "\u{eba4}", &["Nearby devices", "Keep devices in step"]),
        ],
    },
    Group {
        title: "OpenSearch",
        colour: "dark",
        places: &[
            place("Settings", "go:opensearch://settings", "\u{e272}", &["Settings", "Travel"]),
            place("Add-ons", "go:opensearch://addons", "\u{e596}", &["Add-ons"]),
            place("Setup", "open_welcome", "\u{e434}", &["Welcome"]),
        ],
    },
];

/// The group and place a page belongs to.
pub fn find(title: &str) -> Option<(&'static Group, &'static Place)> {
    GROUPS.iter().find_map(|group| {
        let place = group.places.iter().find(|place| place.titles.contains(&title))?;
        Some((group, place))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_page_belongs_to_one_place() {
        let titles: Vec<&str> = GROUPS.iter().flat_map(|g| g.places).flat_map(|p| p.titles).copied().collect();
        let different: std::collections::HashSet<&&str> = titles.iter().collect();
        assert_eq!(different.len(), titles.len());
        assert_eq!(find("Recovery").map(|(group, place)| (group.title, place.label)), Some(("Privacy", "Vault")));
        assert!(find("Page not opened").is_none());
    }
}
