use url::{Host, Url};

/// The parts of a web address that decide where a login or alias belongs.
pub(crate) struct Site {
    pub scheme: String,
    /// ASCII (punycode) host without a trailing dot, so lookalikes never compare equal.
    pub host: String,
    /// Registrable domain per the public suffix list; `None` for IP addresses,
    /// single-label hosts and bare public suffixes.
    pub domain: Option<String>,
    pub port: Option<u16>,
    url: Url,
}

impl Site {
    /// Parses a URL or a bare host name, which is read as https.
    pub fn parse(input: &str) -> Option<Site> {
        let input = input.trim();
        if input.len() > 8192 {
            return None;
        }
        let url = if input.contains("://") {
            Url::parse(input).ok()?
        } else {
            Url::parse(&format!("https://{input}")).ok()?
        };
        if !matches!(url.scheme(), "http" | "https") {
            return None;
        }
        let (host, domain) = match url.host()? {
            Host::Domain(name) => {
                let name = name.trim_end_matches('.').to_owned();
                let domain = psl::domain_str(&name).map(str::to_owned);
                (name, domain)
            }
            Host::Ipv4(ip) => (ip.to_string(), None),
            Host::Ipv6(ip) => (format!("[{ip}]"), None),
        };
        (!host.is_empty()).then(|| Site {
            scheme: url.scheme().to_owned(),
            host,
            domain,
            port: url.port(),
            url,
        })
    }

    /// The registrable domain, or the host where there is none.
    pub fn name(&self) -> &str {
        self.domain.as_deref().unwrap_or(&self.host)
    }

    /// What `location.origin` reads on this page.
    pub fn origin(&self) -> String {
        self.url.origin().ascii_serialization()
    }

    /// The origin this site has when served over https.
    pub fn https_origin(&self) -> String {
        let mut url = self.url.clone();
        // http and https are both "special" schemes, so the change cannot fail.
        let _ = url.set_scheme("https");
        url.origin().ascii_serialization()
    }
}

/// The registrable domain of a URL or host name, for example `example.co.uk`.
pub fn registrable_domain(url_or_host: &str) -> Option<String> {
    Site::parse(url_or_host)?.domain
}
