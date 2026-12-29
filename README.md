<p align="center">
  <img src="assets/opensearch-social-preview.png" alt="OpenSearch Logo & Banner" width="840" />
</p>

# OpenSearch

**Local-first encrypted search engine, post-quantum vault, and Tor-isolated privacy browser built in Rust.**

[![Rust](https://img.shields.io/badge/Rust-2021-orange?logo=rust)](https://www.rust-lang.org/)
[![Tests](https://img.shields.io/badge/workspace%20tests-45%20passing-34D399)](#verification)
[![Crypto](https://img.shields.io/badge/Vault-OS--Cascade%20%2B%20ML--KEM--1024-38BDF8)](#cryptography--privacy-architecture)
[![Tor](https://img.shields.io/badge/Tor-Embedded%20arti--client-FBBF24)](#live-web-browsing)

OpenSearch combines a sub-5 ms local search & RAG engine (`BM25F` + `PageRank` + `SQ8` vectors) with a WebView2 browser shell whose frame colour shows the connection in use, **OS-Cascade** 3-layer local encryption, embedded **Tor (`arti-client`)** per-tab stream isolation, an **Ad/Popup/New-Window Shield**, a **mix network** with its own relay program (`opensearch-relay`), and tested **Beyond-Tor** modules (`2-Server XOR-PIR` and Oblivious Split-State).

---

## Quick Start

### Option 1: Prebuilt Windows Binary (10 seconds)
1. Download `OpenSearch-v0.1.0-windows-x64.zip` from [Releases](https://github.com/niravgill4/OpenSearch/releases).
2. Extract and run `opensearch-browser.exe` (keep `WebView2Loader.dll` in the same folder).

### Option 2: Build from Source
```powershell
git clone https://github.com/niravgill4/OpenSearch.git
cd OpenSearch
cargo run -p opensearch-browser --release
```

---

## Architecture

```mermaid
flowchart LR
    UI["OpenSearch Browser (egui + WebView2)\nPer-Tab WebContext • 200x100 Letterboxing"]
    UI -->|"Local Query (<2ms)"| IDX["opensearch-index & ranker\nFST + Roaring + BM25F + SQ8 AI"]
    IDX <-->|"64 KiB Pages"| VAULT["opensearch-vault (OS-Cascade)\nBLAKE3 XOF -> XChaCha20-Poly1305 -> AES-256-GCM\nArgon2id + DPAPI + VirtualLock + Merkle Root"]

    UI -->|"Tor Default"| TOR["EmbeddedTorProxy (arti-client)\nPer-Tab Isolated Circuits + TrackerBlocker"]
    UI -->|"Direct Mode"| SOCKS["ShieldedSocksProxy\nDoH 1.1.1.1 (Single-Flight) + TrackerBlocker"]
    UI -->|"Cooperative Shards"| PIR["2-Server XOR-PIR\nInformation-Theoretic Private Lookup"]
    UI -->|"Cooperative Relays"| MIX["Mixnet (4,112 B frames)\nML-KEM-1024 + X25519 + constant rate + random delays"]
```

---

## Cryptography & Privacy Architecture

| Layer | Implementation | What It Protects |
| :--- | :--- | :--- |
| **OS-Cascade Vault** | `BLAKE3` keyed XOF whitening → `XChaCha20-Poly1305` → `AES-256-GCM` per 64 KiB page + `BLAKE3` Merkle root + `Argon2id` + Windows DPAPI + `VirtualLock` + `Zeroize` | Local search index, crawled pages, history, and vectors at rest on disk |
| **Embedded Tor** | In-process `arti-client 0.49` SOCKS5 bridge with per-tab `isolated_client()` + `TCP_NODELAY` | Hides your IP address & isolates circuits per tab |
| **Shielded Direct** | `ShieldedSocksProxy` + single-flight RFC 8484 DoH (`1.1.1.1`) + HTTPS-Only upgrade | Prevents plaintext Wi-Fi DNS leaks and blocks trackers before sockets open |
| **Ad & Popup Shield** | `TrackerBlocker` (socket + navigation), `window.open` kill, cosmetic ad hiding, `with_new_window_req_handler` | Blocks ads, trackers, popunders, and unauthorized new windows |
| **Anti-Fingerprinting** | `Standard` / `Safer` / `Safest` / `Text only` levels (Safest runs scripts and WebAssembly without a JIT compiler; Text only runs none), `200×100px` letterboxing, WebRTC UDP lock (`WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS`), ClientRects/TextMetrics farbling | Reduces cross-site browser fingerprinting |
| **2-Server XOR-PIR** | `PirDatabase` / `PirShardServer` / `PirClient` + `PirHttpServer` | Queries cooperative shard replicas without either server learning the target index |
| **Mixnet** | Three relays of different operators, `ML-KEM-1024` + `X25519` at every hop, `XChaCha20-Poly1305` layers, constant-rate cells and random delays (`opensearch-mixnet`) | Also hides *when* something is sent from someone who watches the line. Needs relays run by independent people; none are run for you |
| **Oblivious Split-State** | `k`-of-`k` XOR secret sharing (`SessionRoutingState`) with `BLAKE3` keyed MACs | Splits session routing state so no `k - 1` nodes learn session ID + destination |

---

## Honest Threat Model

- **Local Search & Offline Lock:** Zero network traffic leaves your machine. Vault data is protected by `OS-Cascade` + DPAPI hardware binding.
- **Public Websites:** Arbitrary public websites (`google.com`, `wikipedia.org`, etc.) do not run FHE-PIR endpoints, so live web browsing relies on **Embedded Tor (`arti-client`)** or **Direct Shielded (DoH + HTTPS-Only)**—or, once a network of relays exists, the **mixnet**. `2-Server XOR-PIR` works today across self-hosted/cooperative shards.
- **Browser Engine:** OpenSearch uses WebView2 with JS-level farbling, `200×100px` letterboxing, a `Safest` level that never compiles scripts, and a scriptless `Text only` level. Tor Browser still has a larger anonymity set when JavaScript is enabled.

---

## Workspace Crates

| Crate | Purpose |
| :--- | :--- |
| `opensearch-vault` | `OS-Cascade`, `Argon2id` + `BLAKE3` KDF, `ML-KEM-1024 + X25519`, Windows DPAPI, `VirtualLock` |
| `opensearch-index` | `Analyzer`, `fst` lexicon, `RoaringBitmap` postings, `2-Server XOR-PIR` |
| `opensearch-ranker` | `BM25F` + `PageRank` + query operators |
| `opensearch-crawler` | Async crawler, `robots.txt`, `BLAKE3` + `SimHash` dedup, local folder ingestion |
| `opensearch-net` | `arti-client` Tor bridge, DoH resolver, `TrackerBlocker`, `FingerprintShield`, `Oblivious Split-State` |
| `opensearch-mixnet` | The mix network: connections, relays (`opensearch-relay`) and signed relay lists |
| `opensearch-ipc` | Framed IPC + Windows Job Object sandbox |
| `opensearch-browser` | `egui` browser window, WebView2 tabs, internal pages (`examples/chrome.rs` and `examples/pages.rs` show them on their own) |
| `opensearch-ai` | `SQ8` quantized vector index + hybrid RRF + extractive AI Overview |
| `opensearch-bench` | Fuzz & throughput audit suite |

---

## Visual Cryptography Explainer

A 5-scene Remotion animation explaining `OS-Cascade`, `2-Server XOR-PIR`, an earlier design of the mixnet, and `Oblivious Split-State` is included in [`video/`](video/):

```powershell
cd video
npm install
npm run render
```

---

## Verification

```powershell
cargo test --workspace --offline
```
- **45 passed, 0 failed** across all workspace crates.
