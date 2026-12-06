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

/// Renders the interactive first-run Beta Onboarding walkthrough (`opensearch://welcome`)
/// explaining every OpenSearch feature in plain everyday English.
pub fn render_welcome_html() -> String {
    r##"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<style>
  :root {
    --bg: #090a0d;
    --surface: #111319;
    --surface-2: #171a23;
    --border: rgba(255, 255, 255, 0.08);
    --border-hi: rgba(255, 255, 255, 0.16);
    --text: #fafafa;
    --muted: #a1a1aa;
    --dim: #71717a;
    --accent: #38bdf8;
    --emerald: #34d399;
    --amber: #fbbf24;
    --ease: cubic-bezier(0.23, 1, 0.32, 1);
  }
  * { box-sizing: border-box; margin: 0; padding: 0; }
  html, body {
    height: 100%;
    background: var(--bg);
    color: var(--text);
    font-family: 'Segoe UI', system-ui, -apple-system, sans-serif;
    overflow: hidden;
  }
  .shell {
    height: 100%;
    max-width: 960px;
    margin: 0 auto;
    padding: 36px 32px 28px 32px;
    display: flex;
    flex-direction: column;
    justify-content: space-between;
  }
  .top {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }
  .brand {
    display: flex;
    align-items: center;
    gap: 12px;
  }
  .brand-name {
    font-size: 19px;
    font-weight: 700;
    letter-spacing: -0.025em;
  }
  .beta-tag {
    font-family: 'Cascadia Mono', Consolas, monospace;
    font-size: 11px;
    letter-spacing: 0.08em;
    text-transform: uppercase;
    color: var(--amber);
    background: rgba(251, 191, 36, 0.10);
    border: 1px solid rgba(251, 191, 36, 0.28);
    padding: 3px 9px;
    border-radius: 6px;
  }
  .skip-btn {
    background: transparent;
    border: 1px solid var(--border);
    color: var(--muted);
    padding: 7px 14px;
    border-radius: 8px;
    font-size: 13px;
    cursor: pointer;
    font-family: inherit;
    transition: color 140ms var(--ease), border-color 140ms var(--ease), transform 120ms var(--ease);
  }
  .skip-btn:hover { color: var(--text); border-color: var(--border-hi); }
  .skip-btn:active { transform: scale(0.97); }

  .stage {
    flex: 1;
    display: flex;
    flex-direction: column;
    justify-content: center;
    padding: 18px 0;
  }
  .step-panel {
    display: none;
    animation: slideIn 210ms var(--ease) forwards;
  }
  .step-panel.active { display: block; }
  @keyframes slideIn {
    from { opacity: 0; transform: translateY(10px) scale(0.99); }
    to { opacity: 1; transform: translateY(0) scale(1); }
  }
  .eyebrow {
    font-family: 'Cascadia Mono', Consolas, monospace;
    font-size: 12px;
    letter-spacing: 0.09em;
    text-transform: uppercase;
    color: var(--accent);
    margin-bottom: 10px;
  }
  h1 {
    font-size: 38px;
    font-weight: 700;
    letter-spacing: -0.03em;
    line-height: 1.12;
    margin-bottom: 12px;
    max-width: 700px;
  }
  .lead {
    font-size: 16.5px;
    line-height: 1.58;
    color: var(--muted);
    max-width: 65ch;
    margin-bottom: 26px;
  }
  .beta-note {
    background: rgba(251, 191, 36, 0.07);
    border: 1px solid rgba(251, 191, 36, 0.22);
    border-radius: 10px;
    padding: 14px 18px;
    font-size: 14px;
    line-height: 1.5;
    color: #fde68a;
    max-width: 68ch;
    margin-bottom: 22px;
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 14px;
  }
  .grid-2 {
    display: grid;
    grid-template-columns: repeat(2, 1fr);
    gap: 14px;
  }
  .tile {
    background: var(--surface);
    border: 1px solid var(--border);
    border-radius: 12px;
    padding: 18px;
  }
  .tile-kicker {
    font-family: 'Cascadia Mono', Consolas, monospace;
    font-size: 11px;
    letter-spacing: 0.07em;
    text-transform: uppercase;
    margin-bottom: 8px;
  }
  .k-green { color: var(--emerald); }
  .k-amber { color: var(--amber); }
  .k-cyan { color: var(--accent); }
  .tile h3 {
    font-size: 16px;
    font-weight: 600;
    margin-bottom: 6px;
    color: var(--text);
  }
  .tile p {
    font-size: 13.5px;
    line-height: 1.5;
    color: var(--muted);
  }

  .bottom {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding-top: 16px;
    border-top: 1px solid var(--border);
  }
  .dots {
    display: flex;
    gap: 8px;
    align-items: center;
  }
  .dot {
    width: 24px;
    height: 4px;
    border-radius: 999px;
    background: #27272a;
    border: none;
    cursor: pointer;
    transition: background 150ms var(--ease), width 150ms var(--ease);
  }
  .dot.active {
    width: 38px;
    background: var(--text);
  }
  .nav-btns {
    display: flex;
    gap: 10px;
  }
  .btn-sec {
    background: var(--surface);
    border: 1px solid var(--border);
    color: var(--text);
    padding: 9px 18px;
    border-radius: 8px;
    font-size: 13.5px;
    font-weight: 500;
    cursor: pointer;
    font-family: inherit;
    transition: background 140ms var(--ease), transform 120ms var(--ease);
  }
  .btn-sec:hover { background: var(--surface-2); }
  .btn-sec:active { transform: scale(0.97); }
  .btn-pri {
    background: var(--text);
    border: 1px solid var(--text);
    color: #090a0d;
    padding: 9px 22px;
    border-radius: 8px;
    font-size: 13.5px;
    font-weight: 600;
    cursor: pointer;
    font-family: inherit;
    transition: opacity 140ms var(--ease), transform 120ms var(--ease);
  }
  .btn-pri:hover { opacity: 0.9; }
  .btn-pri:active { transform: scale(0.97); }
</style>
</head>
<body>
<div class="shell">
  <div class="top">
    <div class="brand">
      <svg width="30" height="30" viewBox="0 0 512 512" fill="none">
        <rect x="20" y="20" width="472" height="472" rx="112" fill="#111319" stroke="#222630" stroke-width="6"/>
        <path d="M 320.6 320.6 A 114 114 0 1 1 320.6 159.4" stroke="#F8FAFC" stroke-width="34" stroke-linecap="butt"/>
        <path d="M 338.7 183.0 A 114 114 0 0 1 338.7 297.0" stroke="#52525B" stroke-width="34" stroke-linecap="butt"/>
        <path d="M 312 312 L 392 392" stroke="#F8FAFC" stroke-width="34" stroke-linecap="butt"/>
        <path d="M 240 192 L 288 240 L 240 288 L 192 240 Z" fill="#F8FAFC"/>
        <path d="M 240 218 L 262 240 L 240 262 L 218 240 Z" fill="#111319"/>
      </svg>
      <span class="brand-name">OpenSearch</span>
      <span class="beta-tag">Public Beta &bull; v0.1.0</span>
    </div>
    <button class="skip-btn" onclick="window.ipc.postMessage('finish_onboarding')">Skip to Browser</button>
  </div>

  <div class="stage">
    <!-- Step 1 -->
    <div class="step-panel active" id="step-0">
      <div class="eyebrow">Step 1 of 4 &mdash; Welcome</div>
      <h1>A private search engine &amp; browser you actually own.</h1>
      <p class="lead">OpenSearch combines an offline-capable search engine with an isolated web browser. Instead of tracking what you search or sending logs to tech companies, your files and search history stay encrypted on your computer.</p>
      <div class="beta-note">
        <strong>Beta Notice (v0.1.0):</strong> OpenSearch is currently in active Beta. Core encryption, Tor routing, and local search are tested, while some complex third-party websites may render differently when strict security levels are turned on.
      </div>
      <div class="grid">
        <div class="tile">
          <div class="tile-kicker k-cyan">Instant Search</div>
          <h3>Local First (&lt; 2 ms)</h3>
          <p>Searches files and pages you saved locally first—with zero internet traffic—then fetches live web results privately.</p>
        </div>
        <div class="tile">
          <div class="tile-kicker k-green">Clean Tabs</div>
          <h3>Isolated by Tab</h3>
          <p>Every tab gets its own temporary storage container. Closing a tab or the browser wipes its cookies and cache.</p>
        </div>
        <div class="tile">
          <div class="tile-kicker k-amber">Zero Ads</div>
          <h3>Popup &amp; Ad Shield</h3>
          <p>Blocks ad networks, analytics trackers, popunders, and websites trying to open extra windows automatically.</p>
        </div>
      </div>
    </div>

    <!-- Step 2 -->
    <div class="step-panel" id="step-1">
      <div class="eyebrow">Step 2 of 4 &mdash; Network Modes</div>
      <h1>Pick speed or full anonymity anytime.</h1>
      <p class="lead">You control how OpenSearch connects to the internet from the toolbar at the top of every window. Switch modes per tab depending on what you are doing.</p>
      <div class="grid">
        <div class="tile">
          <div class="tile-kicker k-green">Default &bull; Fastest</div>
          <h3>Direct Shielded</h3>
          <p>Normal browsing speed with Encrypted DNS (1.1.1.1) and HTTPS-Only upgrades. Your Wi-Fi router cannot see your DNS lookups or search terms.</p>
        </div>
        <div class="tile">
          <div class="tile-kicker k-amber">Anonymous IP</div>
          <h3>Tor Mode (+ Tor Tab)</h3>
          <p>Routes your tab through 3 encrypted Tor relays so websites and Wi-Fi owners cannot see your IP or which sites you visit. Takes a few seconds to connect first.</p>
        </div>
        <div class="tile">
          <div class="tile-kicker k-cyan">Air-Gapped</div>
          <h3>Offline Lock</h3>
          <p>Cuts all internet traffic completely. Only your local indexed files and encrypted vault are accessible.</p>
        </div>
      </div>
    </div>

    <!-- Step 3 -->
    <div class="step-panel" id="step-2">
      <div class="eyebrow">Step 3 of 4 &mdash; Security Slider &amp; Shield</div>
      <h1>3 protection levels + automatic popup blocking.</h1>
      <p class="lead">Use the <strong>Security</strong> button in the toolbar to choose how strict websites are treated. Higher protection stops more tracking scripts.</p>
      <div class="grid">
        <div class="tile">
          <div class="tile-kicker k-cyan">Level 1</div>
          <h3>Standard</h3>
          <p>Best compatibility for everyday apps and logins while still blocking ad domains, popups, and WebRTC IP leaks.</p>
        </div>
        <div class="tile">
          <div class="tile-kicker k-green">Level 2 &bull; Recommended</div>
          <h3>Safer</h3>
          <p>Disables hidden browser fingerprinting tricks like WebGL, AudioContext, and background beacons so sites cannot track your hardware.</p>
        </div>
        <div class="tile">
          <div class="tile-kicker k-amber">Level 3 &bull; Maximum</div>
          <h3>Safest</h3>
          <p>Stops external website JavaScript and WebAssembly completely and renders pages as clean, readable HTML only.</p>
        </div>
      </div>
    </div>

    <!-- Step 4 -->
    <div class="step-panel" id="step-3">
      <div class="eyebrow">Step 4 of 4 &mdash; Vault, Indexer &amp; Beta Lab</div>
      <h1>Encrypted local storage &amp; next-gen privacy.</h1>
      <p class="lead">Everything you index or save stays protected on disk—even if someone copies your drive.</p>
      <div class="grid-2">
        <div class="tile">
          <div class="tile-kicker k-green">Vault &amp; Indexer</div>
          <h3>OS-Cascade Encryption + Panic Wipe</h3>
          <p>Open <strong>Vault</strong> to lock your search index with 3 stacked ciphers (BLAKE3 + XChaCha20-Poly1305 + AES-256-GCM) tied to your Windows hardware key. Hit <strong>Panic Wipe</strong> anytime to erase keys and overwrite the vault instantly. Use <strong>Index</strong> to add local folders or websites.</p>
        </div>
        <div class="tile">
          <div class="tile-kicker k-amber">Experimental Beta Lab</div>
          <h3>Beyond-Tor Modules</h3>
          <p>Includes built-in <strong>2-Server XOR-PIR</strong> (private database lookup) and a <strong>Post-Quantum Sphinx Mixnet</strong> (ML-KEM-1024 + constant cover traffic) for self-hosted/cooperative relays. Public websites still use Tor or Direct Shielded today.</p>
        </div>
      </div>
    </div>
  </div>

  <div class="bottom">
    <div class="dots">
      <button class="dot active" id="dot-0" onclick="goStep(0)"></button>
      <button class="dot" id="dot-1" onclick="goStep(1)"></button>
      <button class="dot" id="dot-2" onclick="goStep(2)"></button>
      <button class="dot" id="dot-3" onclick="goStep(3)"></button>
    </div>
    <div class="nav-btns">
      <button class="btn-sec" id="prevBtn" onclick="prevStep()" style="visibility:hidden">Back</button>
      <button class="btn-pri" id="nextBtn" onclick="nextStep()">Next</button>
    </div>
  </div>
</div>

<script>
let cur = 0;
const total = 4;
function goStep(n) {
  cur = Math.max(0, Math.min(total - 1, n));
  for (let i = 0; i < total; i++) {
    document.getElementById('step-' + i).classList.toggle('active', i === cur);
    document.getElementById('dot-' + i).classList.toggle('active', i === cur);
  }
  document.getElementById('prevBtn').style.visibility = cur === 0 ? 'hidden' : 'visible';
  document.getElementById('nextBtn').textContent = cur === total - 1 ? 'Start Browsing' : 'Next';
}
function nextStep() {
  if (cur === total - 1) {
    window.ipc.postMessage('finish_onboarding');
  } else {
    goStep(cur + 1);
  }
}
function prevStep() {
  if (cur > 0) goStep(cur - 1);
}
document.addEventListener('keydown', (e) => {
  if (e.key === 'ArrowRight' || e.key === 'Enter') nextStep();
  if (e.key === 'ArrowLeft') prevStep();
});
</script>
</body>
</html>
"##.to_string()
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
    background: #090a0d;
    color: #fafafa;
    font-family: 'Segoe UI', system-ui, -apple-system, sans-serif;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }}
  .top-nav {{
    display: flex;
    justify-content: flex-end;
    align-items: center;
    gap: 10px;
    padding: 18px 28px;
    font-size: 13px;
  }}
  .top-nav button {{
    background: #111319;
    border: 1px solid rgba(255, 255, 255, 0.08);
    color: #d4d4d8;
    font-size: 13px;
    font-weight: 500;
    padding: 7px 14px;
    border-radius: 8px;
    cursor: pointer;
    font-family: inherit;
    transition: background 140ms cubic-bezier(0.23, 1, 0.32, 1), color 140ms, transform 110ms;
  }}
  .top-nav button:hover {{
    background: #181b24;
    color: #fafafa;
    border-color: rgba(255, 255, 255, 0.16);
  }}
  .top-nav button:active {{ transform: scale(0.97); }}
  .shield-chip {{
    display: inline-flex;
    align-items: center;
    gap: 7px;
    background: rgba(52, 211, 153, 0.09);
    border: 1px solid rgba(52, 211, 153, 0.25);
    color: #34d399;
    padding: 6px 12px;
    border-radius: 8px;
    font-size: 12px;
    font-weight: 600;
  }}
  .shield-chip.offline {{
    background: rgba(251, 191, 36, 0.09);
    color: #fbbf24;
    border-color: rgba(251, 191, 36, 0.25);
  }}
  .center {{
    flex: 1;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    padding-bottom: 84px;
  }}
  .brand-lockup {{
    display: flex;
    align-items: center;
    gap: 18px;
    margin-bottom: 12px;
    user-select: none;
  }}
  .wordmark {{
    font-size: 62px;
    font-weight: 800;
    letter-spacing: -0.04em;
    line-height: 1;
    color: #fafafa;
  }}
  .beta-pill {{
    font-family: 'Cascadia Mono', Consolas, monospace;
    font-size: 11px;
    letter-spacing: 0.10em;
    color: #a1a1aa;
    border: 1px solid rgba(255, 255, 255, 0.10);
    padding: 3px 9px;
    border-radius: 6px;
    margin-bottom: 28px;
  }}
  .search-wrap {{
    position: relative;
    width: min(620px, 90vw);
  }}
  .search-box {{
    display: flex;
    align-items: center;
    height: 52px;
    padding: 0 18px;
    background: #111319;
    border: 1px solid rgba(255, 255, 255, 0.10);
    border-radius: 14px;
    box-shadow: 0 2px 6px rgba(0, 0, 0, 0.3), 0 16px 36px -10px rgba(0, 0, 0, 0.65);
    transition: background 150ms, border-color 150ms, box-shadow 150ms;
  }}
  .search-box:hover, .search-box:focus-within {{
    background: #151821;
    border-color: rgba(255, 255, 255, 0.24);
    box-shadow: 0 0 0 3px rgba(56, 189, 248, 0.12), 0 16px 36px -10px rgba(0, 0, 0, 0.7);
  }}
  .search-wrap.has-ac .search-box {{
    background: #151821;
    border-color: rgba(255, 255, 255, 0.20);
    border-radius: 14px 14px 0 0;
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
    top: 52px;
    background: #151821;
    border: 1px solid rgba(255, 255, 255, 0.16);
    border-top: 1px solid rgba(255, 255, 255, 0.08);
    border-radius: 0 0 14px 14px;
    padding: 6px 0 10px 0;
    box-shadow: 0 12px 28px rgba(0, 0, 0, 0.65);
    z-index: 20;
  }}
  .search-wrap.has-ac .ac-list {{ display: block; }}
  .ac-item {{
    display: flex;
    align-items: center;
    padding: 8px 18px;
    font-size: 14.5px;
    color: #e4e4e7;
    cursor: pointer;
  }}
  .ac-item:hover {{ background: #1e2330; }}
  .buttons {{
    display: flex;
    gap: 10px;
    margin-top: 22px;
  }}
  .btn {{
    background: #111319;
    border: 1px solid rgba(255, 255, 255, 0.09);
    color: #e4e4e7;
    border-radius: 8px;
    padding: 0 20px;
    height: 36px;
    font-size: 13.5px;
    font-weight: 500;
    font-family: inherit;
    cursor: pointer;
    transition: background 140ms, border-color 140ms, transform 110ms;
  }}
  .btn:hover {{
    background: #181b24;
    border-color: rgba(255, 255, 255, 0.22);
  }}
  .btn:active {{ transform: scale(0.97); }}
  .footer {{
    background: #090a0d;
    border-top: 1px solid rgba(255, 255, 255, 0.07);
    padding: 12px 28px;
    display: flex;
    justify-content: space-between;
    font-size: 12px;
    color: #71717a;
    font-variant-numeric: tabular-nums;
  }}
</style>
</head>
<body>
  <div class="top-nav">
    <button onclick="window.ipc.postMessage('open_welcome')">Beta Guide</button>
    <button onclick="window.ipc.postMessage('open_index')">Index Files</button>
    <button onclick="window.ipc.postMessage('open_vault')">Vault</button>
    {mode_chip}
  </div>

  <div class="center">
    <div class="brand-lockup">
      <svg width="56" height="56" viewBox="0 0 512 512" fill="none">
        <rect x="20" y="20" width="472" height="472" rx="112" fill="#111319" stroke="#222630" stroke-width="4"/>
        <path d="M 320.6 320.6 A 114 114 0 1 1 320.6 159.4" stroke="#F8FAFC" stroke-width="34" stroke-linecap="butt"/>
        <path d="M 338.7 183.0 A 114 114 0 0 1 338.7 297.0" stroke="#52525B" stroke-width="34" stroke-linecap="butt"/>
        <path d="M 312 312 L 392 392" stroke="#F8FAFC" stroke-width="34" stroke-linecap="butt"/>
        <path d="M 240 192 L 288 240 L 240 288 L 192 240 Z" fill="#F8FAFC"/>
        <path d="M 240 218 L 262 240 L 240 262 L 218 240 Z" fill="#111319"/>
      </svg>
      <div class="wordmark">OpenSearch</div>
    </div>
    <div class="beta-pill">PUBLIC BETA &bull; LOCAL-FIRST ENCRYPTED SEARCH</div>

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
    background: #090a0d;
    color: #fafafa;
    font-family: 'Segoe UI', system-ui, -apple-system, sans-serif;
    min-height: 100vh;
    font-variant-numeric: tabular-nums;
  }}
  header.serp-header {{
    position: sticky;
    top: 0;
    z-index: 10;
    background: rgba(9, 10, 13, 0.85);
    backdrop-filter: blur(20px) saturate(180%);
    -webkit-backdrop-filter: blur(20px) saturate(180%);
    border-bottom: 1px solid rgba(255, 255, 255, 0.08);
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
    padding: 0 16px;
    background: #111319;
    border: 1px solid rgba(255, 255, 255, 0.10);
    border-radius: 12px;
    box-shadow: 0 1px 3px rgba(0, 0, 0, 0.3);
    transition: border-color 140ms, background 140ms;
  }}
  .search-pill:focus-within {{
    background: #151821;
    border-color: rgba(255, 255, 255, 0.25);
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
    border: 1px solid rgba(255, 255, 255, 0.08);
    border-radius: 12px;
    padding: 20px;
    background: #111319;
  }}
  .knowledge-card h3 {{
    font-size: 16px;
    font-weight: 600;
    margin-bottom: 8px;
    color: #fafafa;
  }}
  .knowledge-card p {{
    font-size: 13.5px;
    line-height: 1.55;
    color: #a1a1aa;
    margin-bottom: 12px;
  }}
  .kv-row {{
    display: flex;
    justify-content: space-between;
    padding: 8px 0;
    border-top: 1px solid rgba(255, 255, 255, 0.07);
    font-size: 13px;
  }}
  .kv-k {{ color: #71717a; }}
  .kv-v {{ color: #e4e4e7; font-family: 'Cascadia Mono', Consolas, monospace; font-size: 12px; }}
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
      <div class="logo" onclick="window.ipc.postMessage('home')" style="display:flex;align-items:center;gap:10px;">
        <svg width="28" height="28" viewBox="0 0 512 512" fill="none">
          <rect x="20" y="20" width="472" height="472" rx="112" fill="#111319" stroke="#222630" stroke-width="6"/>
          <path d="M 320.6 320.6 A 114 114 0 1 1 320.6 159.4" stroke="#F8FAFC" stroke-width="34" stroke-linecap="butt"/>
          <path d="M 338.7 183.0 A 114 114 0 0 1 338.7 297.0" stroke="#52525B" stroke-width="34" stroke-linecap="butt"/>
          <path d="M 312 312 L 392 392" stroke="#F8FAFC" stroke-width="34" stroke-linecap="butt"/>
          <path d="M 240 192 L 288 240 L 240 288 L 192 240 Z" fill="#F8FAFC"/>
          <path d="M 240 218 L 262 240 L 240 262 L 218 240 Z" fill="#111319"/>
        </svg>
        <span style="color:#fafafa;font-weight:700;letter-spacing:-0.03em;font-size:20px;">OpenSearch</span>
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
