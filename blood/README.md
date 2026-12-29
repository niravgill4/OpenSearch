# OpenSearch in Blood

A port of OpenSearch to [Blood](https://github.com/anomalyco/blood). The Rust version in `../crates` is unchanged and still the one to use: Blood is pre-alpha, its Windows support is experimental, and neither this code nor Blood's cryptography has been audited.

## Build and run

Install Blood 0.0.26 (`blood --version`) and, for Tor, Rust. From this folder:

```sh
blood build opensearch.main -o opensearch --release
(cd helper && cargo build --release)
./opensearch --data ~/opensearch-data --helper helper/target/release/opensearch-helper
```

The app opens in a window of an installed Edge, Chrome or Chromium. That program only draws pages this one serves on `127.0.0.1`; it gets a throwaway profile and can reach no other computer.

| Option | Meaning |
| --- | --- |
| `--data DIR` | Where the vault and its device key live. Default: the current folder. |
| `--helper PATH` | The Rust helper. Default: `opensearch-helper` beside the program. |
| `--browser PATH` | The program that draws the window. Default: the first one found. |
| `--port N` | The local port. Default: any free one. |
| `--no-window` | Print an address that works once, and open no window. |

An unlocked vault is saved when the window closes or on Ctrl-C.

## What is different from the Rust version

- **Web pages open as text and links, without scripts, styles or images.** The Rust version embeds WebView2, which has no Blood binding. Which engine to use is still open, so the parts that only serve one (security levels, letterboxing, fingerprint script, local SOCKS proxy) are ported and tested but not connected.
- **Tor stays in Rust.** No Tor client exists in Blood, so `helper/` runs the same `arti` client in its own process. It ends with the app.
- **On Windows the device key also goes through the helper**, because it is sealed with DPAPI. Elsewhere it is a file only your user can read, as in the Rust version.
- **Not ported:** the Windows process sandbox, suspending idle tabs, the request broker (the Rust browser does not use it; its message formats are ported), the mixnet's SOCKS bridge, and page encodings other than UTF-8.
- PIR, the mixnet, split state and PageRank are ported and tested but, as in the Rust version, not used by the browser.

Vault, index and relay formats match: each version reads the other's files and packets.

## Tests

```sh
blood test .

# Rust reads an index that Blood loaded from Rust and saved again.
blood build opensearch.interop.main -o interop-blood --release
./interop-blood write-index /tmp
cargo run --release --manifest-path interop/rust/Cargo.toml -- read-index /tmp/blood_index.bin "written by blood"
```

`serve-relays` in either program prints its relays; save them to a file and pass it to `ask-relays FILE` in the other. Blood's relays run for ten seconds, Rust's until you press Enter. A tracker request must come back as `403`.

## Speed

`bench/speed.blood` and `interop/rust/src/bin/speed.rs` do the same work on the same generated documents. Both reported the same result counts. Median of five runs, in milliseconds, on a shared 4-core 2.1 GHz Xeon running Linux:

| Work | Rust | Blood |
| --- | ---: | ---: |
| Index 5,000 documents of 206 words | 501 | **314** |
| Embed 1,000 documents | **170** | 190 |
| Autocomplete, 2,000 prefixes | 2.5 | **0.6** |
| Search, 200 queries | 7.6 | **4.4** |
| Search by words and meaning, 200 queries | **96** | 144 |
| Tracker checks, 100,000 | 31 | **18** |
| Passphrase to key (Argon2id, 256 MiB) | 810 | **725** |
| Vault: write 1,000 pages | **853** | 910 |
| Vault: read 1,000 pages | 171 | 138 |
| Post-quantum key exchange, 200 | 72 | **50** |

The two vault rows are close to a tie: their runs overlap or nearly do. These numbers compare two programs, not two languages. Blood's index keeps a sorted word list where Rust builds an FST, and its search merges posting lists differently, so part of the lead there comes from the design.

```sh
blood build opensearch.bench.main -o speed --release && ./speed /tmp
cargo run --release --manifest-path interop/rust/Cargo.toml --bin speed -- /tmp
```

Each writes a vault into that folder; delete `blood.osvault` and `rust.osvault` before running again.
