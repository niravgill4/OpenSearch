use opensearch_ai::AiOverview;
use opensearch_ranker::SearchResponse;

use crate::renderer::{RenderNode, RenderTree};

/// Image search result item for the Google-style Images tab.
#[derive(Debug, Clone)]
pub struct ImageResult {
    pub title: String,
    pub image_url: String,
    pub thumb_url: String,
    pub source_url: String,
    pub domain: String,
}

/// Renders the Google-style Dark Mode Home Page (`opensearch://home`) as native HTML/CSS.
pub fn render_home_html(doc_count: usize, top_terms: &[String], offline_only: bool) -> String {
    let suggestions_json = serde_json_array(top_terms);
    let mode_chip = if offline_only {
        r##"<span class="shield-chip offline">Offline Lock Active (0 Network)</span>"##
    } else {
        r##"<span class="shield-chip">Local + Shielded Web</span>"##
    };

    format!(
        r##"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<style>
  * {{ box-sizing: border-box; margin: 0; padding: 0; }}
  html, body {{
    height: 100%;
    background-color: #0b0e14;
    background-image:
      linear-gradient(to right, rgba(255, 255, 255, 0.024) 1px, transparent 1px),
      linear-gradient(to bottom, rgba(255, 255, 255, 0.024) 1px, transparent 1px);
    background-size: 64px 64px;
    color: #f1f5f9;
    font-family: 'Segoe UI', system-ui, -apple-system, sans-serif;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }}
  .top-nav {{
    display: flex;
    justify-content: flex-end;
    align-items: center;
    gap: 12px;
    padding: 18px 28px;
    font-size: 13px;
  }}
  .top-nav button {{
    background: rgba(19, 23, 34, 0.85);
    border: 1px solid rgba(255, 255, 255, 0.08);
    color: #cbd5e1;
    font-size: 13px;
    font-weight: 500;
    padding: 7px 14px;
    border-radius: 999px;
    cursor: pointer;
    font-family: inherit;
    transition: background 0.16s cubic-bezier(0.23, 1, 0.32, 1), color 0.16s, transform 0.12s;
  }}
  .top-nav button:hover {{
    background: #1b2130;
    color: #f8fafc;
    border-color: rgba(255, 255, 255, 0.16);
  }}
  .top-nav button:active {{ transform: scale(0.97); }}
  .shield-chip {{
    display: inline-flex;
    align-items: center;
    gap: 7px;
    background: rgba(52, 211, 153, 0.10);
    border: 1px solid rgba(52, 211, 153, 0.28);
    color: #34d399;
    padding: 7px 14px;
    border-radius: 999px;
    font-size: 12px;
    font-weight: 600;
    letter-spacing: 0.02em;
  }}
  .shield-chip.offline {{
    background: rgba(251, 191, 36, 0.10);
    color: #fbbf24;
    border-color: rgba(251, 191, 36, 0.30);
  }}
  .center {{
    flex: 1;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    padding-bottom: 84px;
  }}
  .wordmark {{
    font-size: 76px;
    font-weight: 800;
    letter-spacing: -0.04em;
    margin-bottom: 10px;
    user-select: none;
    line-height: 1.05;
  }}
  .wm-sub {{
    font-family: 'Cascadia Mono', Consolas, monospace;
    font-size: 12px;
    letter-spacing: 0.16em;
    text-transform: uppercase;
    color: #64748b;
    margin-bottom: 30px;
  }}
  .g-b {{ color: #f8fafc; }}
  .g-r {{ color: #f8fafc; }}
  .g-y {{ color: #f8fafc; }}
  .g-g {{ color: #38bdf8; }}
  .search-wrap {{
    position: relative;
    width: min(620px, 90vw);
  }}
  .search-box {{
    display: flex;
    align-items: center;
    height: 52px;
    padding: 0 18px;
    background: #131722;
    border: 1px solid rgba(255, 255, 255, 0.10);
    border-radius: 26px;
    box-shadow: 0 2px 6px rgba(0, 0, 0, 0.28), 0 14px 34px -8px rgba(0, 0, 0, 0.55);
    transition: background 0.18s, border-color 0.18s, box-shadow 0.18s;
  }}
  .search-box:hover, .search-box:focus-within {{
    background: #161c2a;
    border-color: rgba(56, 189, 248, 0.55);
    box-shadow: 0 0 0 3px rgba(56, 189, 248, 0.14), 0 16px 36px -8px rgba(0, 0, 0, 0.65);
  }}
  .search-wrap.has-ac .search-box {{
    background: #161c2a;
    border-color: rgba(56, 189, 248, 0.45);
    border-radius: 24px 24px 0 0;
  }}
  .icon-search {{
    width: 18px;
    height: 18px;
    fill: #9aa0a6;
    margin-right: 12px;
    flex-shrink: 0;
  }}
  #q {{
    flex: 1;
    background: transparent;
    border: none;
    outline: none;
    color: #e8eaed;
    font-size: 16px;
    font-family: inherit;
  }}
  #q::placeholder {{ color: #9aa0a6; }}
  .clear-btn {{
    display: none;
    background: none;
    border: none;
    color: #9aa0a6;
    font-size: 18px;
    cursor: pointer;
    padding: 0 6px;
  }}
  .ac-list {{
    display: none;
    position: absolute;
    left: 0;
    right: 0;
    top: 46px;
    background: #303134;
    border-top: 1px solid #3c4043;
    border-radius: 0 0 24px 24px;
    padding: 6px 0 12px 0;
    box-shadow: 0 6px 12px rgba(0, 0, 0, 0.45);
    z-index: 20;
  }}
  .search-wrap.has-ac .ac-list {{ display: block; }}
  .ac-item {{
    display: flex;
    align-items: center;
    padding: 7px 18px;
    font-size: 15px;
    color: #e8eaed;
    cursor: pointer;
  }}
  .ac-item:hover {{ background: #3c4043; }}
  .buttons {{
    display: flex;
    gap: 12px;
    margin-top: 26px;
  }}
  .btn {{
    background: #131722;
    border: 1px solid rgba(255, 255, 255, 0.09);
    color: #e2e8f0;
    border-radius: 999px;
    padding: 0 22px;
    height: 38px;
    font-size: 13.5px;
    font-weight: 500;
    font-family: inherit;
    cursor: pointer;
    transition: background 0.15s, border-color 0.15s, transform 0.12s;
  }}
  .btn:hover {{
    background: #1b2130;
    border-color: rgba(56, 189, 248, 0.45);
  }}
  .btn:active {{ transform: scale(0.97); }}
  .footer {{
    background: rgba(11, 14, 20, 0.92);
    border-top: 1px solid #1e2536;
    padding: 12px 28px;
    display: flex;
    justify-content: space-between;
    font-size: 12.5px;
    color: #64748b;
    font-variant-numeric: tabular-nums;
  }}
</style>
</head>
<body>
  <div class="top-nav">
    <button onclick="window.ipc.postMessage('open_index')">Index Files &amp; Sites</button>
    <button onclick="window.ipc.postMessage('open_vault')">Encrypted Vault</button>
    {mode_chip}
  </div>

  <div class="center">
    <div class="wordmark">
      <span class="g-b">Open</span><span class="g-g">Search</span>
    </div>
    <div class="wm-sub">OS-Cascade Vault &bull; Per-Tab Tor &bull; Ad &amp; Popup Shield</div>

    <div class="search-wrap" id="wrap">
      <form class="search-box" onsubmit="submitSearch(event)">
        <svg class="icon-search" viewBox="0 0 24 24"><path d="M15.5 14h-.79l-.28-.27A6.471 6.471 0 0 0 16 9.5 6.5 6.5 0 1 0 9.5 16c1.61 0 3.09-.59 4.23-1.57l.27.28v.79l5 4.99L20.49 19l-4.99-5zm-6 0C7.01 14 5 11.99 5 9.5S7.01 5 9.5 5 14 7.01 14 9.5 11.99 14 9.5 14z"/></svg>
        <input id="q" type="text" autocomplete="off" autofocus placeholder="Search the web or your local encrypted index" oninput="onInput()" />
        <button type="button" class="clear-btn" id="clr" onclick="clearInput()">&times;</button>
      </form>
      <div class="ac-list" id="ac"></div>
    </div>

    <div class="buttons">
      <button class="btn" onclick="submitSearch(event)">OpenSearch Search</button>
      <button class="btn" onclick="window.ipc.postMessage('open_index')">Index Local Files</button>
    </div>
  </div>

  <div class="footer">
    <span>Local-First Rust Search Engine &bull; {doc_count} documents cached locally</span>
    <span>Post-Quantum Vault (XChaCha20-Poly1305 + ML-KEM-1024) &bull; Zero External Tracking</span>
  </div>

<script>
const TERMS = {suggestions_json};
const qEl = document.getElementById('q');
const clrEl = document.getElementById('clr');
const acEl = document.getElementById('ac');
const wrapEl = document.getElementById('wrap');

function submitSearch(e) {{
  if (e) e.preventDefault();
  const val = qEl.value.trim();
  if (val) window.ipc.postMessage('search:' + val);
}}
function clearInput() {{
  qEl.value = '';
  onInput();
  qEl.focus();
}}
function onInput() {{
  const v = qEl.value.trim().toLowerCase();
  clrEl.style.display = v ? 'block' : 'none';
  if (!v) {{
    wrapEl.classList.remove('has-ac');
    acEl.innerHTML = '';
    return;
  }}
  const matches = TERMS.filter(t => t.startsWith(v)).slice(0, 6);
  if (matches.length === 0) {{
    wrapEl.classList.remove('has-ac');
    acEl.innerHTML = '';
    return;
  }}
  acEl.innerHTML = matches.map(m =>
    `<div class="ac-item" onclick="pickAc('${{m.replace(/'/g, "\\'")}}')"><svg class="icon-search" viewBox="0 0 24 24"><path d="M15.5 14h-.79l-.28-.27A6.471 6.471 0 0 0 16 9.5 6.5 6.5 0 1 0 9.5 16c1.61 0 3.09-.59 4.23-1.57l.27.28v.79l5 4.99L20.49 19l-4.99-5zm-6 0C7.01 14 5 11.99 5 9.5S7.01 5 9.5 5 14 7.01 14 9.5 11.99 14 9.5 14z"/></svg>${{m}}</div>`
  ).join('');
  wrapEl.classList.add('has-ac');
}}
function pickAc(term) {{
  qEl.value = term;
  window.ipc.postMessage('search:' + term);
}}
</script>
</body>
</html>"##
    )
}

/// Renders an authentic Google Dark Mode SERP with `All`, `Images`, `Local Files`, `AI Overview`,
/// Google-style 10-per-page pagination (`OooooooooopenSearch > 1 2 3 ... Next`), and right-side knowledge panel.
pub fn render_serp_html(
    query: &str,
    resp: &SearchResponse,
    images: &[ImageResult],
    overview: Option<&AiOverview>,
    active_tab: &str,
    local_doc_count: usize,
    can_load_more: bool,
    current_page: usize,
) -> String {
    let escaped_q = escape_html(query);
    let secs = resp.elapsed_micros as f64 / 1_000_000.0;

    let tab_all = if active_tab == "all" { "active" } else { "" };
    let tab_images = if active_tab == "images" { "active" } else { "" };
    let tab_local = if active_tab == "local" { "active" } else { "" };
    let tab_ai = if active_tab == "ai" { "active" } else { "" };

    let ai_html = if (active_tab == "all" || active_tab == "ai") && overview.is_some() {
        let ov = overview.unwrap();
        let citations_html: String = ov
            .citations
            .iter()
            .map(|(num, title, url)| {
                let host = extract_host(url);
                let initial = host.chars().next().unwrap_or('W').to_ascii_uppercase();
                format!(
                    r##"<a class="cite-card" href="{url}" onclick="navUrl(event, '{url_js}')">
                        <div class="cite-top"><span class="favicon-wrap-sm"><img class="favicon-img-sm" src="https://{host_esc}/favicon.ico" loading="lazy" onerror="this.style.display='none';this.nextElementSibling.style.display='inline-flex';"><span class="favicon-sm" style="display:none">{initial}</span></span><span class="cite-domain">{host_esc}</span><span class="cite-num">[{num}]</span></div>
                        <div class="cite-title">{title_esc}</div>
                    </a>"##,
                    url = escape_html(url),
                    url_js = escape_js(url),
                    host_esc = escape_html(&host),
                    title_esc = escape_html(title),
                )
            })
            .collect();

        format!(
            r##"<section class="ai-box">
                <div class="ai-head">
                    <svg class="ai-star" viewBox="0 0 24 24"><path d="M12 2L14.4 9.6L22 12L14.4 14.4L12 22L9.6 14.4L2 12L9.6 9.6L12 2Z"/></svg>
                    <span>AI Overview</span>
                </div>
                <p class="ai-text">{summary}</p>
                <div class="cite-row">{citations_html}</div>
            </section>"##,
            summary = escape_html(&ov.summary),
        )
    } else {
        String::new()
    };

    let body_html = if active_tab == "images" {
        if images.is_empty() {
            format!(
                r##"<div class="empty-box">
                    <p>No images available for <strong>{escaped_q}</strong>.</p>
                    <p class="muted">Ensure Live Web Search is enabled (and not in Offline Lock mode) to fetch images.</p>
                </div>"##
            )
        } else {
            let cards: String = images
                .iter()
                .map(|img| {
                    format!(
                        r##"<a class="img-card" href="{src_esc}" onclick="navUrl(event, '{src_js}')">
                            <div class="img-thumb-wrap"><img src="{thumb_esc}" loading="lazy" alt="{title_esc}" /></div>
                            <div class="img-meta">
                              <div class="img-domain">{dom_esc}</div>
                              <div class="img-title">{title_esc}</div>
                            </div>
                        </a>"##,
                        src_esc = escape_html(&img.source_url),
                        src_js = escape_js(&img.source_url),
                        thumb_esc = escape_html(&img.thumb_url),
                        title_esc = escape_html(&img.title),
                        dom_esc = escape_html(&img.domain),
                    )
                })
                .collect();
            format!(r##"<div class="img-grid">{cards}</div>"##)
        }
    } else if active_tab != "ai" {
        let filtered: Vec<_> = resp
            .results
            .iter()
            .filter(|r| active_tab != "local" || r.url.starts_with("file://"))
            .collect();

        let mut out = String::new();
        if filtered.is_empty() {
            out.push_str(&format!(
                r##"<div class="empty-box">
                    <p>Your search - <strong>{escaped_q}</strong> - did not match any documents in this view.</p>
                    <p class="muted">Check the status banner above for Tor/Offline notices, or index a local folder.</p>
                </div>"##
            ));
        } else {
            const PER_PAGE: usize = 10;
            let total_loaded_pages = filtered.len().div_ceil(PER_PAGE).max(1);
            let page = current_page.max(1).min(total_loaded_pages);
            let start_idx = (page - 1) * PER_PAGE;
            let end_idx = (start_idx + PER_PAGE).min(filtered.len());

            for hit in &filtered[start_idx..end_idx] {
                let host = extract_host(&hit.url);
                let initial = host.chars().next().unwrap_or('W').to_ascii_uppercase();
                let breadcrumb = format_breadcrumb(&hit.url);
                let snippet_html = highlight_query_terms(&hit.snippet, query);

                out.push_str(&format!(
                    r##"<article class="result">
                        <div class="site-row">
                            <span class="favicon-wrap">
                                <img class="favicon-img" src="https://{host_esc}/favicon.ico" loading="lazy" onerror="this.style.display='none';this.nextElementSibling.style.display='inline-flex';">
                                <span class="favicon" style="display:none">{initial}</span>
                            </span>
                            <div class="site-meta">
                                <div class="site-name">{host_esc}</div>
                                <div class="site-url">{breadcrumb_esc}</div>
                            </div>
                        </div>
                        <a class="res-title" href="{url_esc}" onclick="navUrl(event, '{url_js}')">{title_esc}</a>
                        <p class="res-snippet">{snippet_html}</p>
                    </article>"##,
                    host_esc = escape_html(&host),
                    breadcrumb_esc = escape_html(&breadcrumb),
                    url_esc = escape_html(&hit.url),
                    url_js = escape_js(&hit.url),
                    title_esc = escape_html(&hit.title),
                ));
            }

            if active_tab == "all" && (total_loaded_pages > 1 || can_load_more) {
                let display_pages = if can_load_more {
                    (total_loaded_pages + 1).min(10).max(page)
                } else {
                    total_loaded_pages.min(10)
                };

                let mut o_spans = String::new();
                for p in 1..=display_pages {
                    if p == page {
                        o_spans.push_str("<span class=\"pg-o active\">o</span>");
                    } else {
                        o_spans.push_str(&format!(
                            "<a class=\"pg-o\" href=\"#\" onclick=\"window.ipc.postMessage('page:{p}');return false;\">o</a>"
                        ));
                    }
                }

                let mut num_links = String::new();
                if page > 1 {
                    num_links.push_str(
                        "<a class=\"pg-nav\" href=\"#\" onclick=\"window.ipc.postMessage('prev_page');return false;\">&lsaquo; Previous</a>",
                    );
                }
                for p in 1..=display_pages {
                    if p == page {
                        num_links.push_str(&format!("<span class=\"pg-num active\">{p}</span>"));
                    } else {
                        num_links.push_str(&format!(
                            "<a class=\"pg-num\" href=\"#\" onclick=\"window.ipc.postMessage('page:{p}');return false;\">{p}</a>"
                        ));
                    }
                }
                if page < total_loaded_pages || can_load_more {
                    num_links.push_str(
                        "<a class=\"pg-nav\" href=\"#\" onclick=\"window.ipc.postMessage('next_page');return false;\">Next &rsaquo;</a>",
                    );
                }

                out.push_str(&format!(
                    r##"<nav class="g-pager" aria-label="Pagination">
                        <div class="pg-brand">
                            <span class="pg-lead">OpenS</span>{o_spans}<span class="pg-tail">rch</span>
                        </div>
                        <div class="pg-nums">{num_links}</div>
                    </nav>"##
                ));
            }
        }
        out
    } else {
        String::new()
    };

    let main_class = if active_tab == "images" {
        "layout images-mode"
    } else {
        "layout"
    };

    format!(
        r##"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<style>
  * {{ box-sizing: border-box; margin: 0; padding: 0; }}
  body {{
    background: #0b0e14;
    color: #f1f5f9;
    font-family: 'Segoe UI', system-ui, -apple-system, sans-serif;
    min-height: 100vh;
    font-variant-numeric: tabular-nums;
  }}
  header.serp-header {{
    position: sticky;
    top: 0;
    z-index: 10;
    background: rgba(11, 14, 20, 0.86);
    backdrop-filter: blur(18px);
    -webkit-backdrop-filter: blur(18px);
    border-bottom: 1px solid #1e2536;
    padding: 18px 28px 0 28px;
  }}
  .header-row {{
    display: flex;
    align-items: center;
    gap: 28px;
    margin-bottom: 14px;
  }}
  .logo {{
    font-size: 24px;
    font-weight: 600;
    letter-spacing: -0.8px;
    cursor: pointer;
    user-select: none;
    white-space: nowrap;
  }}
  .g-b {{ color: #4285f4; }}
  .g-r {{ color: #ea4335; }}
  .g-y {{ color: #fbbc05; }}
  .g-g {{ color: #34a853; }}
  .search-pill {{
    display: flex;
    align-items: center;
    width: min(692px, 68vw);
    height: 44px;
    padding: 0 18px;
    background: #303134;
    border: 1px solid transparent;
    border-radius: 24px;
    box-shadow: 0 1px 4px rgba(0,0,0,0.35);
  }}
  .search-pill:focus-within {{
    border-color: #5f6368;
  }}
  .search-pill input {{
    flex: 1;
    background: transparent;
    border: none;
    outline: none;
    color: #e8eaed;
    font-size: 16px;
    font-family: inherit;
  }}
  .search-btn {{
    background: none;
    border: none;
    cursor: pointer;
    display: flex;
    align-items: center;
    padding-left: 10px;
  }}
  .search-btn svg {{ width: 20px; height: 20px; fill: #8ab4f8; }}
  .tabs {{
    display: flex;
    gap: 24px;
    margin-left: 148px;
  }}
  .tab {{
    background: none;
    border: none;
    border-bottom: 3px solid transparent;
    color: #9aa0a6;
    font-size: 14px;
    font-family: inherit;
    padding: 8px 4px 10px 4px;
    cursor: pointer;
  }}
  .tab:hover {{ color: #e8eaed; }}
  .tab.active {{
    color: #38bdf8;
    border-bottom-color: #38bdf8;
    font-weight: 600;
  }}
  main.layout {{
    display: flex;
    gap: 48px;
    padding: 12px 28px 48px 176px;
  }}
  main.layout.images-mode {{
    padding: 18px 28px 48px 28px;
    display: block;
  }}
  main.layout.images-mode .col-main {{
    width: 100%;
  }}
  main.layout.images-mode .col-side {{
    display: none;
  }}
  .col-main {{
    width: 652px;
    max-width: 100%;
    flex-shrink: 0;
  }}
  .stats {{
    color: #9aa0a6;
    font-size: 13px;
    margin-bottom: 18px;
  }}
  .ai-box {{
    background: #28292d;
    border: 1px solid #3c4043;
    border-radius: 16px;
    padding: 18px 20px;
    margin-bottom: 26px;
  }}
  .ai-head {{
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 14px;
    font-weight: 600;
    color: #e8eaed;
    margin-bottom: 10px;
  }}
  .ai-star {{ width: 18px; height: 18px; fill: #8ab4f8; }}
  .ai-text {{
    font-size: 15px;
    line-height: 1.62;
    color: #e8eaed;
    margin-bottom: 14px;
  }}
  .cite-row {{
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(175px, 1fr));
    gap: 10px;
  }}
  .cite-card {{
    display: block;
    text-decoration: none;
    background: #303134;
    border: 1px solid #3c4043;
    border-radius: 12px;
    padding: 10px 12px;
    transition: background 0.12s;
  }}
  .cite-card:hover {{ background: #3c4043; }}
  .cite-top {{
    display: flex;
    align-items: center;
    gap: 6px;
    margin-bottom: 5px;
    font-size: 12px;
    color: #9aa0a6;
  }}
  .favicon-sm {{
    width: 16px; height: 16px; border-radius: 50%;
    background: #3c4043; color: #e8eaed;
    display: inline-flex; align-items: center; justify-content: center;
    font-size: 10px; font-weight: 600;
  }}
  .cite-num {{ margin-left: auto; color: #8ab4f8; }}
  .cite-title {{
    font-size: 13px;
    color: #e8eaed;
    line-height: 1.35;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }}
  .result {{
    margin-bottom: 28px;
  }}
  .site-row {{
    display: flex;
    align-items: center;
    gap: 10px;
    margin-bottom: 5px;
  }}
  .favicon-wrap {{
    width: 28px; height: 28px; border-radius: 50%;
    background: #303134; border: 1px solid #3c4043;
    display: inline-flex; align-items: center; justify-content: center;
    flex-shrink: 0; overflow: hidden;
  }}
  .favicon-img {{
    width: 18px; height: 18px; object-fit: contain; border-radius: 3px;
  }}
  .favicon-wrap-sm {{
    width: 18px; height: 18px; border-radius: 50%;
    background: #303134; display: inline-flex; align-items: center; justify-content: center;
    flex-shrink: 0; overflow: hidden;
  }}
  .favicon-img-sm {{
    width: 14px; height: 14px; object-fit: contain;
  }}
  .favicon {{
    width: 28px; height: 28px; border-radius: 50%;
    background: #303134;
    color: #e8eaed; font-size: 12px; font-weight: 600;
    display: inline-flex; align-items: center; justify-content: center;
    flex-shrink: 0;
  }}
  .site-name {{ font-size: 14px; color: #dadce0; line-height: 1.25; }}
  .site-url {{ font-size: 12px; color: #bdc1c6; line-height: 1.25; }}
  .res-title {{
    display: inline-block;
    font-size: 20px;
    font-weight: 500;
    line-height: 1.32;
    color: #7dd3fc;
    text-decoration: none;
    margin: 2px 0 5px 0;
  }}
  .res-title:hover {{ text-decoration: underline; }}
  .res-snippet {{
    font-size: 14px;
    line-height: 1.58;
    color: #bdc1c6;
  }}
  .res-snippet b {{
    color: #e8eaed;
    font-weight: 600;
  }}
  .g-pager {{
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 10px;
    margin: 34px 0 18px 0;
    padding-top: 12px;
  }}
  .pg-brand {{
    font-size: 28px;
    font-weight: 600;
    letter-spacing: -0.5px;
    user-select: none;
  }}
  .pg-lead, .pg-tail {{ color: #e8eaed; }}
  .pg-o {{
    color: #fbbc04;
    text-decoration: none;
    cursor: pointer;
    padding: 0 1px;
  }}
  .pg-o.active {{
    color: #8ab4f8;
    cursor: default;
  }}
  .pg-nums {{
    display: flex;
    align-items: center;
    gap: 14px;
    font-size: 14px;
  }}
  .pg-num {{
    color: #8ab4f8;
    text-decoration: none;
    cursor: pointer;
    padding: 4px 6px;
  }}
  .pg-num:hover {{ text-decoration: underline; }}
  .pg-num.active {{
    color: #e8eaed;
    font-weight: 700;
    cursor: default;
  }}
  .pg-nav {{
    color: #8ab4f8;
    text-decoration: none;
    font-weight: 500;
    padding: 4px 10px;
  }}
  .pg-nav:hover {{ text-decoration: underline; }}
  .img-grid {{
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(210px, 1fr));
    gap: 16px;
  }}
  .img-card {{
    text-decoration: none;
    display: flex;
    flex-direction: column;
    border-radius: 12px;
    overflow: hidden;
    background: #28292d;
    border: 1px solid #3c4043;
    transition: transform 0.12s, border-color 0.12s;
  }}
  .img-card:hover {{
    transform: translateY(-2px);
    border-color: #8ab4f8;
  }}
  .img-thumb-wrap {{
    height: 165px;
    background: #171717;
    display: flex;
    align-items: center;
    justify-content: center;
    overflow: hidden;
  }}
  .img-thumb-wrap img {{
    width: 100%;
    height: 100%;
    object-fit: cover;
  }}
  .img-meta {{
    padding: 8px 10px;
  }}
  .img-domain {{
    font-size: 11px;
    color: #9aa0a6;
    margin-bottom: 2px;
  }}
  .img-title {{
    font-size: 13px;
    color: #e8eaed;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }}
  .col-side {{
    width: 340px;
    padding-top: 32px;
  }}
  .knowledge-card {{
    border: 1px solid #3c4043;
    border-radius: 16px;
    padding: 18px;
    background: #202124;
  }}
  .knowledge-card h3 {{
    font-size: 18px;
    font-weight: 500;
    margin-bottom: 8px;
    color: #e8eaed;
  }}
  .knowledge-card p {{
    font-size: 13px;
    line-height: 1.55;
    color: #bdc1c6;
    margin-bottom: 10px;
  }}
  .kv-row {{
    display: flex;
    justify-content: space-between;
    padding: 7px 0;
    border-top: 1px solid #3c4043;
    font-size: 13px;
  }}
  .kv-k {{ color: #9aa0a6; }}
  .kv-v {{ color: #e8eaed; }}
  .empty-box {{
    padding: 20px 0;
    line-height: 1.6;
  }}
  .muted {{ color: #9aa0a6; font-size: 14px; margin-top: 6px; }}
  @media (max-width: 1180px) {{
    .col-side {{ display: none; }}
  }}
  @media (max-width: 960px) {{
    .tabs {{ margin-left: 0; }}
    main.layout {{ padding: 12px 24px 40px 24px; }}
  }}
</style>
</head>
<body>
  <header class="serp-header">
    <div class="header-row">
      <div class="logo" onclick="window.ipc.postMessage('home')">
        <span class="g-b">O</span><span class="g-r">p</span><span class="g-y">e</span><span class="g-b">n</span><span class="g-g">S</span><span class="g-r">e</span><span class="g-y">a</span><span class="g-b">r</span><span class="g-g">c</span><span class="g-r">h</span>
      </div>
      <form class="search-pill" onsubmit="doSearch(event)">
        <input id="sq" type="text" value="{escaped_q}" autocomplete="off" />
        <button class="search-btn" type="submit" aria-label="Search">
          <svg viewBox="0 0 24 24"><path d="M15.5 14h-.79l-.28-.27A6.471 6.471 0 0 0 16 9.5 6.5 6.5 0 1 0 9.5 16c1.61 0 3.09-.59 4.23-1.57l.27.28v.79l5 4.99L20.49 19l-4.99-5zm-6 0C7.01 14 5 11.99 5 9.5S7.01 5 9.5 5 14 7.01 14 9.5 11.99 14 9.5 14z"/></svg>
        </button>
      </form>
    </div>
    <div class="tabs">
      <button class="tab {tab_all}" onclick="window.ipc.postMessage('tab:all')">All</button>
      <button class="tab {tab_images}" onclick="window.ipc.postMessage('tab:images')">Images</button>
      <button class="tab {tab_local}" onclick="window.ipc.postMessage('tab:local')">Local Files</button>
      <button class="tab {tab_ai}" onclick="window.ipc.postMessage('tab:ai')">AI Overview</button>
    </div>
  </header>

  <main class="{main_class}">
    <div class="col-main">
      <div class="stats">About {total} results ({secs:.3} seconds)</div>
      {ai_html}
      {body_html}
    </div>

    <aside class="col-side">
      <div class="knowledge-card">
        <h3>OpenSearch Local Engine</h3>
        <p>Results are ranked locally via BM25F + PageRank + SQ8 semantic embeddings and cached inside your post-quantum vault.</p>
        <div class="kv-row"><span class="kv-k">Cached Documents</span><span class="kv-v">{local_doc_count}</span></div>
        <div class="kv-row"><span class="kv-k">Query Time</span><span class="kv-v">{secs:.4} s</span></div>
        <div class="kv-row"><span class="kv-k">Privacy Shield</span><span class="kv-v">Active (DoH + Tracker Block)</span></div>
        <div class="kv-row"><span class="kv-k">Encryption</span><span class="kv-v">XChaCha20-Poly1305 + ML-KEM</span></div>
      </div>
    </aside>
  </main>

<script>
function doSearch(e) {{
  e.preventDefault();
  const v = document.getElementById('sq').value.trim();
  if (v) window.ipc.postMessage('search:' + v);
}}
function navUrl(e, url) {{
  e.preventDefault();
  window.ipc.postMessage('nav:' + url);
}}
</script>
</body>
</html>"##,
        total = if active_tab == "images" {
            images.len()
        } else {
            resp.total_hits
        },
    )
}

/// Renders a local file (`file://...`) cleanly in Dark Mode.
pub fn render_local_file_html(url: &str, content: &str) -> String {
    format!(
        r##"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<style>
  body {{
    background: #202124; color: #e8eaed;
    font-family: 'Segoe UI', Roboto, Arial, sans-serif;
    padding: 28px 48px; max-width: 900px;
  }}
  h1 {{ font-size: 18px; color: #8ab4f8; margin-bottom: 14px; font-weight: 500; }}
  pre {{
    background: #171717; border: 1px solid #3c4043; border-radius: 10px;
    padding: 18px; overflow-x: auto; font-family: Consolas, monospace;
    font-size: 13.5px; line-height: 1.55; color: #bdc1c6;
  }}
</style>
</head>
<body>
  <h1>{url_esc}</h1>
  <pre>{body_esc}</pre>
</body>
</html>"##,
        url_esc = escape_html(url),
        body_esc = escape_html(content),
    )
}

/// Renders an external webpage in `SecurityLevel::Safest` mode using the pure-Rust
/// script-stripped `RenderTree` (zero external JavaScript or WebAssembly execution).
pub fn render_scriptless_page_html(url: &str, tree: &RenderTree) -> String {
    let mut nodes_html = String::new();
    for node in &tree.nodes {
        match node {
            RenderNode::Heading { level, text } => {
                let lvl = (*level).clamp(1, 4);
                nodes_html.push_str(&format!("<h{lvl}>{}</h{lvl}>", escape_html(text)));
            }
            RenderNode::Paragraph(p) => {
                nodes_html.push_str(&format!("<p>{}</p>", escape_html(p)));
            }
            RenderNode::CodeBlock(c) => {
                nodes_html.push_str(&format!("<pre>{}</pre>", escape_html(c)));
            }
            RenderNode::ListItem(item) => {
                nodes_html.push_str(&format!("<li>{}</li>", escape_html(item)));
            }
            RenderNode::Link { text, href } => {
                nodes_html.push_str(&format!(
                    r##"<p><a href="{}" onclick="window.ipc.postMessage('nav:{}'); return false;">{}</a></p>"##,
                    escape_html(href),
                    escape_js(href),
                    escape_html(text),
                ));
            }
        }
    }

    format!(
        r##"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<style>
  body {{
    background: #202124; color: #e8eaed;
    font-family: 'Segoe UI', Roboto, Arial, sans-serif;
    padding: 24px 48px; max-width: 760px; margin: 0 auto; line-height: 1.6;
  }}
  .safest-banner {{
    background: #28292d; border: 1px solid #5f6368; border-radius: 8px;
    padding: 8px 14px; font-size: 12.5px; color: #fdd663; margin-bottom: 18px;
  }}
  h1, h2, h3, h4 {{ color: #e8eaed; margin: 16px 0 8px 0; }}
  p {{ color: #bdc1c6; margin-bottom: 10px; }}
  a {{ color: #8ab4f8; text-decoration: none; }}
  a:hover {{ text-decoration: underline; }}
  pre {{
    background: #171717; border: 1px solid #3c4043; border-radius: 8px;
    padding: 12px; overflow-x: auto; font-family: Consolas, monospace; font-size: 13px;
  }}
</style>
</head>
<body>
  <div class="safest-banner">Safest Mode (Scriptless Pure-Rust RenderTree) &bull; {url_esc}</div>
  <h1>{title_esc}</h1>
  {nodes_html}
</body>
</html>"##,
        url_esc = escape_html(url),
        title_esc = escape_html(&tree.title),
    )
}

/// Collapses arbitrary whitespace and removes orphan spaces before punctuation.
pub fn normalize_snippet(raw: &str) -> String {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed
        .replace(" ,", ",")
        .replace(" .", ".")
        .replace(" !", "!")
        .replace(" ?", "?")
        .replace(" :", ":")
        .replace(" ;", ";")
}

fn highlight_query_terms(snippet: &str, query: &str) -> String {
    let clean = normalize_snippet(&snippet.replace("<b>", "").replace("</b>", ""));
    let mut escaped = escape_html(&clean);
    for term in query.split_whitespace() {
        let t = term.trim_matches(|c: char| !c.is_alphanumeric());
        if t.len() < 3 {
            continue;
        }
        let lower = escaped.to_lowercase();
        let t_lower = t.to_lowercase();
        let mut out = String::with_capacity(escaped.len() + 16);
        let mut cur = 0;
        while let Some(pos) = lower[cur..].find(&t_lower) {
            let abs = cur + pos;
            out.push_str(&escaped[cur..abs]);
            out.push_str("<b>");
            out.push_str(&escaped[abs..abs + t.len()]);
            out.push_str("</b>");
            cur = abs + t.len();
        }
        out.push_str(&escaped[cur..]);
        escaped = out;
    }
    escaped
}

fn extract_host(raw: &str) -> String {
    url::Url::parse(raw)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.trim_start_matches("www.").to_string()))
        .unwrap_or_else(|| "local".to_string())
}

fn format_breadcrumb(raw: &str) -> String {
    let Ok(u) = url::Url::parse(raw) else {
        return raw.to_string();
    };
    let origin = format!("{}://{}", u.scheme(), u.host_str().unwrap_or(""));
    let path = u.path().trim_matches('/');
    if path.is_empty() {
        origin
    } else {
        let joined = path.split('/').take(2).collect::<Vec<_>>().join(" › ");
        format!("{origin} › {joined}")
    }
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn escape_js(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\'', "\\'")
}

fn serde_json_array(items: &[String]) -> String {
    let quoted: Vec<String> = items
        .iter()
        .map(|s| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"")))
        .collect();
    format!("[{}]", quoted.join(","))
}
