/// The switches every WebView2 is started with. They are passed in code: Microsoft does not say
/// how `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` combines with the arguments a program passes.
///
/// `interpreted` runs a page's scripts and WebAssembly without ever compiling them. It is part of
/// the switches, so it holds for a whole container.
pub fn browser_args(proxy_port: u16, interpreted: bool) -> String {
    let mut args = [
        // wry's own defaults, which passing arguments replaces.
        "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection".to_string(),
        format!("--proxy-server=socks5://127.0.0.1:{proxy_port}"),
        // Loopback addresses go to the proxy too, which refuses them, so that websites cannot
        // reach this computer.
        "--proxy-bypass-list=<-loopback>".to_string(),
        // DNS is resolved by the proxies (DoH or Tor), never by the WebView.
        "--host-resolver-rules=\"MAP * ~NOTFOUND , EXCLUDE 127.0.0.1\"".to_string(),
        "--webrtc-ip-handling-policy=disable_non_proxied_udp".to_string(),
        "--enforce-webrtc-ip-permission-check".to_string(),
        "--disable-background-networking".to_string(),
        "--no-pings".to_string(),
        "--disable-domain-reliability".to_string(),
        "--disable-sync".to_string(),
        // Turning component updates off would also take away the decoder that protected films and
        // music need, which comes with Windows' WebView2. Their updates are asked of this computer
        // instead of Microsoft, which gets them nowhere.
        "--component-updater=url-source=https://127.0.0.1/".to_string(),
    ]
    .join(" ");
    if interpreted {
        // The second keeps WebAssembly, which the first alone would take away.
        args += " --js-flags=--jitless,--wasm-jitless";
    }
    // Lets the check in .github/try-it.ps1 look into pages. A released browser cannot do this.
    if cfg!(debug_assertions) && std::env::var_os("OPENSEARCH_LOOK_INSIDE").is_some() {
        args += " --remote-debugging-port=0";
    }
    args
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_webview_is_pointed_at_its_proxy_for_every_address() {
        let args = super::browser_args(4321, false);
        assert!(args.contains("--proxy-server=socks5://127.0.0.1:4321 "));
        assert!(args.contains("--proxy-bypass-list=<-loopback> "));
        assert!(args.contains("disable_non_proxied_udp"));
        assert!(!args.contains("jitless"));
        assert!(!args.contains("--disable-component-update"), "protected films would not play");
        assert!(super::browser_args(4321, true).ends_with(" --js-flags=--jitless,--wasm-jitless"));
    }
}
