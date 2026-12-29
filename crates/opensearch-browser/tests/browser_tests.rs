use std::sync::{Arc, RwLock};
use std::time::Duration;

use opensearch_browser::search_page::{
    normalize_snippet, render_home_html, render_index_html, render_scriptless_page_html,
    render_serp_html, render_vault_html, render_welcome_html, ImageResult,
};
use opensearch_browser::chrome::letterbox_bounds;
use opensearch_browser::{BrowserBroker, JobSandbox, RenderNode, RenderTree, SandboxConfig};
use opensearch_ranker::{SearchResponse, SearchResult};
use opensearch_index::{DocumentInput, InvertedIndex};
use opensearch_ipc::{
    decode_frame, encode_frame, BrokerRequest, BrokerResponse, IpcError, TabRoutingMode,
    MAX_FRAME_BYTES,
};

#[test]
fn test_ipc_framing_roundtrip_and_size_limit() {
    let req = BrokerRequest::SearchQuery {
        query: "rust browser".to_string(),
        limit: 10,
    };
    let frame = encode_frame(&req).unwrap();
    let decoded: BrokerRequest = decode_frame(&frame).unwrap();
    assert!(matches!(decoded, BrokerRequest::SearchQuery { limit: 10, .. }));

    // Oversized frame header must be rejected before allocating memory.
    let mut bad_frame = Vec::from(((MAX_FRAME_BYTES as u32) + 1).to_le_bytes());
    bad_frame.extend_from_slice(&[0u8; 8]);
    let err = decode_frame::<BrokerRequest>(&bad_frame).unwrap_err();
    assert!(matches!(err, IpcError::FrameTooLarge { .. }));
}

#[test]
fn test_windows_job_sandbox_creation() {
    let sandbox = JobSandbox::create(SandboxConfig::default()).unwrap();
    assert_eq!(sandbox.config().max_active_processes, 1);
    assert_eq!(sandbox.config().max_memory_bytes, 512 * 1024 * 1024);
}

#[test]
fn test_render_tree_strips_scripts_and_extracts_nodes() {
    let html = r#"
        <html>
          <head><title>Test Page</title><script>alert(1)</script></head>
          <body>
            <h1>Welcome</h1>
            <p>Local pure-Rust rendering.</p>
            <a href="https://example.com">Example</a>
          </body>
        </html>
    "#;
    let tree = RenderTree::from_html(html);
    assert_eq!(tree.title, "Test Page");
    assert!(tree.nodes.contains(&RenderNode::Heading {
        level: 1,
        text: "Welcome".to_string()
    }));
    assert!(tree
        .nodes
        .contains(&RenderNode::Paragraph("Local pure-Rust rendering.".to_string())));
    assert!(tree.nodes.contains(&RenderNode::Link {
        text: "Example".to_string(),
        href: "https://example.com".to_string()
    }));
}

#[tokio::test]
async fn test_broker_ipc_search_autocomplete_and_shield_block() {
    let mut idx = InvertedIndex::new();
    idx.add_document(DocumentInput {
        url: "https://opensearch.local/".to_string(),
        domain: "opensearch.local".to_string(),
        title: "OpenSearch Browser".to_string(),
        headings: "Sandboxed Rust Browser".to_string(),
        anchor_text: String::new(),
        body: "Encrypted local search engine and browser built in Rust.".to_string(),
        filetype: "html".to_string(),
        timestamp_unix: 1_760_000_000,
    });
    idx.commit_lexicon().unwrap();

    let mut broker = BrowserBroker::new(Arc::new(RwLock::new(idx)), "127.0.0.1:9050");
    let tor_tab = broker.open_tab(TabRoutingMode::TorIsolated, true);
    assert_eq!(broker.tabs.len(), 2);

    // Search via IPC
    let resp = broker
        .handle_ipc(BrokerRequest::SearchQuery {
            query: "encrypted rust".to_string(),
            limit: 5,
        })
        .await;
    match resp {
        BrokerResponse::SearchResults { total_hits, .. } => assert_eq!(total_hits, 1),
        other => panic!("unexpected response: {other:?}"),
    }

    // Tracker URL blocked before network via IPC
    let blocked = broker
        .handle_ipc(BrokerRequest::FetchUrl {
            tab_id: tor_tab,
            url: "https://doubleclick.net/ad".to_string(),
            top_level_site: "https://opensearch.local".to_string(),
            routing: TabRoutingMode::TorIsolated,
        })
        .await;
    assert!(matches!(blocked, BrokerResponse::Blocked { .. }));

    // Idle tab auto-suspension
    let suspended = broker.suspend_idle_tabs(Duration::ZERO);
    assert_eq!(suspended, 1);
}

#[test]
fn test_google_html_templates_and_snippet_normalization() {
    assert_eq!(
        normalize_snippet("Best   cookie  recipes , sugar  cookies ."),
        "Best cookie recipes, sugar cookies."
    );
    let home = render_home_html(42, &["cookies".to_string()], false);
    assert!(home.contains("OpenSearch"));
    assert!(home.contains("42 documents cached locally"));

    let images = vec![ImageResult {
        title: "Cookie Photo".to_string(),
        image_url: "https://example.com/cookie.jpg".to_string(),
        thumb_url: "https://example.com/cookie_thumb.jpg".to_string(),
        source_url: "https://example.com/cookies".to_string(),
        domain: "example.com".to_string(),
    }];

    let serp = render_serp_html(
        "cookie recipes",
        &SearchResponse {
            total_hits: 1,
            elapsed_micros: 1200,
            results: vec![SearchResult {
                doc_id: 0,
                url: "https://example.com/cookies".to_string(),
                title: "Best Cookie Recipes".to_string(),
                snippet: "Try chewy chocolate chip cookie recipes.".to_string(),
                score: 10.0,
            }],
        },
        &images,
        None,
        "all",
        42,
        true,
        1,
    );
    assert!(serp.contains("Best Cookie Recipes"));
    assert!(serp.contains("<b>cookie</b>"));
    assert!(serp.contains("Next"));
    // Asking a result's site for its icon would tell it who is searching.
    assert!(!serp.contains("favicon.ico"));

    let img_serp = render_serp_html(
        "cookie recipes",
        &SearchResponse {
            total_hits: 1,
            elapsed_micros: 1200,
            results: Vec::new(),
        },
        &images,
        None,
        "images",
        42,
        false,
        1,
    );
    assert!(img_serp.contains("cookie_thumb.jpg"));

    // Letterboxing snaps 1234x765 to 1200x700 centered
    let (lx, ly, lw, lh) = letterbox_bounds(0.0, 50.0, 1234.0, 765.0, true);
    assert_eq!((lw, lh), (1200.0, 700.0));
    assert_eq!((lx, ly), (17.0, 82.5));

    // Scriptless Safest mode strips <script>
    let tree = RenderTree::from_html("<html><head><title>Safe</title><script>evil()</script></head><body><p>Hello</p></body></html>");
    let safest_html = render_scriptless_page_html("https://example.com", &tree);
    assert!(!safest_html.contains("evil()"));
    assert!(safest_html.contains("Safest Mode"));

    let welcome = render_welcome_html(false, "Safer", false);
    assert!(welcome.contains("Beta 0.1"));
    assert!(welcome.contains("Direct Shielded"));
    assert!(welcome.contains("Tor Anonymous"));
    assert!(welcome.contains("finish_onboarding"));

    let vault_page = render_vault_html(false, false, true, 12, None);
    assert!(vault_page.contains("Create Encrypted Vault"));
    assert!(vault_page.contains("vault_submit:"));

    let index_page = render_index_html(12, "https://example.com", "C:\\docs", None);
    assert!(index_page.contains("Index Local Folder"));
}

#[test]
fn test_addresses_and_terms_never_become_script() {
    let url = "https://example.com/a\"+alert(1)+\"'";
    let resp = SearchResponse {
        total_hits: 1,
        elapsed_micros: 1,
        results: vec![SearchResult {
            doc_id: 0,
            url: url.to_string(),
            title: "t".to_string(),
            snippet: "s".to_string(),
            score: 1.0,
        }],
    };
    let serp = render_serp_html("q", &resp, &[], None, "all", 1, false, 1);
    for handler in serp.split("onclick=\"").skip(1) {
        let script = &handler[..handler.find('"').unwrap()];
        assert!(!script.contains("example.com"), "address in script: {script}");
    }

    let tree = RenderTree::from_html("<body><a href=\"https://example.com/x'+alert(1)+'\">x</a></body>");
    let page = render_scriptless_page_html("https://example.com", &tree);
    assert!(page.contains("osSend('nav:' + this.getAttribute('href'))"));
    assert!(!page.contains("nav:https"));

    let home = render_home_html(1, &["</script><b>".to_string()], false);
    assert!(!home.contains("</script><b>"));
}

#[test]
fn test_pages_send_commands_only_through_the_sealed_channel_and_wipe_asks_first() {
    let vault = render_vault_html(true, true, true, 1, None);
    assert!(vault.contains("if (confirm("));
    for page in [
        vault,
        render_home_html(1, &[], false),
        render_welcome_html(false, "Safer", false),
        render_index_html(1, "u", "f", None),
    ] {
        assert!(page.contains("osSend("));
        assert!(!page.contains("window.ipc"));
    }
}
