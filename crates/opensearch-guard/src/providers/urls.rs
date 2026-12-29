//! Request addresses.

use url::Url;

use super::Provider;

pub(super) fn build(provider: &Provider, query: &str, page: u32) -> Option<String> {
    let index = page - 1;
    let url = match provider {
        Provider::DuckDuckGo if page == 1 => format!("https://html.duckduckgo.com/html/?q={query}"),
        Provider::DuckDuckGo => {
            let start = index * 30;
            format!("https://html.duckduckgo.com/html/?q={query}&s={start}&dc={}", start + 1)
        }
        Provider::Mojeek => format!("https://www.mojeek.com/search?q={query}&s={}", index * 10 + 1),
        Provider::Brave => format!("https://search.brave.com/search?q={query}&offset={index}"),
        // The query is a path segment here, where a space is `%20`, not `+`.
        Provider::Marginalia if page == 1 => {
            format!("https://api.marginalia.nu/public/search/{}?count=20", query.replace('+', "%20"))
        }
        Provider::Marginalia => return None,
        Provider::Wikipedia => format!(
            "https://en.wikipedia.org/w/api.php?action=query&list=search&format=json&utf8=1&srlimit=10&sroffset={}&srsearch={query}",
            index * 10
        ),
        Provider::Searx { instance } => {
            let base = web_address(instance)?;
            let path = base.path().trim_end_matches('/');
            format!("{}{path}/search?q={query}&pageno={page}", base.origin().ascii_serialization())
        }
        Provider::Custom { template } if page == 1 => custom(template, query)?,
        Provider::Custom { .. } => return None,
    };
    Some(url)
}

fn web_address(address: &str) -> Option<Url> {
    Url::parse(address.trim())
        .ok()
        .filter(|u| matches!(u.scheme(), "http" | "https") && u.has_host())
}

/// The query must not be able to choose the server.
fn custom(template: &str, query: &str) -> Option<String> {
    let template = template.trim();
    if !template.contains("%s") {
        return None;
    }
    let origin = |filler: &str| web_address(&template.replace("%s", filler)).map(|u| u.origin());
    if origin("a")? != origin("b")? {
        return None;
    }
    Some(template.replace("%s", query))
}
