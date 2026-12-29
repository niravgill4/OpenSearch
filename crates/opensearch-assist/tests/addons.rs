//! Add-ons, with small modules written in the WebAssembly text format.

use std::io::Write;

use opensearch_assist::addons::{Addon, AddonError, PageInput, Permission, SearchItem};
use sha2::{Digest, Sha256};

fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn manifest(wasm: &[u8], permissions: &str, sites: &str) -> Vec<u8> {
    format!(
        r#"{{"id":"test-addon","name":"Test","version":"1.0","description":"For tests",
            "permissions":{permissions},"sites":{sites},"module":"main.wasm",
            "sha256":"{}"}}"#,
        hex(wasm)
    )
    .into_bytes()
}

const ALL: &str = r#"["page_text","page_style","search_results"]"#;
const EVERY: [Permission; 3] = [
    Permission::PageText,
    Permission::PageStyle,
    Permission::SearchResults,
];

fn module(body: &str) -> Vec<u8> {
    wat::parse_str(format!(
        r#"(module
          (import "opensearch" "log" (func $log (param i32 i32)))
          (import "opensearch" "get_input" (func $get (param i32 i32) (result i32)))
          (import "opensearch" "set_output" (func $set (param i32 i32)))
          (memory (export "memory") 4)
          {body})"#
    ))
    .unwrap()
}

/// A module that returns `output` whatever it is given.
fn returns(output: &str) -> Vec<u8> {
    let escaped: String = output.bytes().map(|b| format!("\\{b:02x}")).collect();
    module(&format!(
        r#"(data (i32.const 16) "{escaped}")
           (func (export "run") (call $set (i32.const 16) (i32.const {})))"#,
        output.len()
    ))
}

fn addon(wasm: Vec<u8>) -> Addon {
    let manifest = manifest(&wasm, ALL, r#"["example.com"]"#);
    Addon::from_parts(&manifest, wasm).unwrap()
}

fn input() -> PageInput {
    let result = |n: &str| SearchItem {
        title: n.into(),
        url: format!("https://{n}.test/"),
        snippet: "s".into(),
    };
    PageInput {
        url: "https://www.example.com/page".into(),
        page_text: "secret words on the page".into(),
        search_results: vec![result("a"), result("b"), result("c")],
    }
}

/// Echoes its input as a note, so tests can see what it was given.
fn echo() -> Vec<u8> {
    // Writes {"notes":["<input with quotes turned to spaces>"]}.
    module(
        r#"(data (i32.const 0) "{\22notes\22:[\22")
        (func (export "run")
          (local $n i32) (local $i i32) (local $p i32)
          (local.set $n (call $get (i32.const 11) (i32.const 60000)))
          (loop $each
            (if (i32.lt_u (local.get $i) (local.get $n))
              (then
                (local.set $p (i32.add (i32.const 11) (local.get $i)))
                (if (i32.or (i32.eq (i32.load8_u (local.get $p)) (i32.const 34))
                            (i32.eq (i32.load8_u (local.get $p)) (i32.const 92)))
                  (then (i32.store8 (local.get $p) (i32.const 32))))
                (local.set $i (i32.add (local.get $i) (i32.const 1)))
                (br $each))))
          (local.set $p (i32.add (i32.const 11) (local.get $n)))
          (i32.store8 (local.get $p) (i32.const 34))
          (i32.store8 (i32.add (local.get $p) (i32.const 1)) (i32.const 93))
          (i32.store8 (i32.add (local.get $p) (i32.const 2)) (i32.const 125))
          (call $set (i32.const 0) (i32.add (local.get $n) (i32.const 14))))"#,
    )
}

#[test]
fn an_addon_is_given_only_what_was_allowed() {
    let addon = addon(echo());
    let seen = |granted: &[Permission]| addon.run(granted, &input()).unwrap().notes.concat();
    let all = seen(&EVERY);
    assert!(all.contains("secret words") && all.contains("a.test"));
    let search_only = seen(&[Permission::SearchResults]);
    assert!(search_only.contains("a.test"));
    assert!(!search_only.contains("secret words") && !search_only.contains("example.com"));
    assert_eq!(seen(&[Permission::PageStyle]), "{}");
    assert_eq!(seen(&[]), "{}");
}

#[test]
fn a_permission_the_manifest_does_not_ask_for_is_not_given() {
    let wasm = echo();
    let manifest = manifest(&wasm, r#"["page_style"]"#, r#"["example.com"]"#);
    let addon = Addon::from_parts(&manifest, wasm).unwrap();
    assert_eq!(addon.run(&EVERY, &input()).unwrap().notes, ["{}"]);
}

#[test]
fn page_text_stays_on_the_addons_sites() {
    let addon = addon(echo());
    let mut elsewhere = input();
    elsewhere.url = "https://notexample.com/".into();
    let notes = addon.run(&EVERY, &elsewhere).unwrap().notes.concat();
    assert!(!notes.contains("secret words"));
    elsewhere.search_results.clear();
    for url in [
        "https://notexample.com/",
        "https://example.com.evil.test/",
        "https://evil.test/?u=example.com",
        "file:///example.com",
        "",
    ] {
        elsewhere.url = url.into();
        assert!(
            matches!(
                addon.run(&EVERY, &elsewhere),
                Err(AddonError::NotForThisSite)
            ),
            "{url}"
        );
    }
}

#[test]
fn style_notes_and_order_come_back_checked() {
    let out = r#"{"style":"body { color: rgb(0,0,0) } /* ok */","notes":["one\u0007","",
                  "two"],"rerank":[2,0]}"#;
    let got = addon(returns(out)).run(&EVERY, &input()).unwrap();
    assert_eq!(
        got.style.as_deref(),
        Some("body { color: rgb(0,0,0) } /* ok */")
    );
    assert_eq!(got.notes, ["one", "two"]);
    // What it left out is kept, so results cannot be hidden.
    assert_eq!(got.rerank, Some(vec![2, 0, 1]));
    // Without the permission, style and order are dropped.
    let got = addon(returns(out))
        .run(&[Permission::PageText], &input())
        .unwrap();
    assert_eq!((got.style, got.rerank), (None, None));
}

#[test]
fn output_that_makes_no_sense_is_refused() {
    for out in [
        "nonsense",
        "[null,[],null]",
        r#"{"script":"alert(1)"}"#,
        r#"{"rerank":[0,0]}"#,
        r#"{"rerank":[3]}"#,
        r#"{"rerank":[-1]}"#,
        r#"{"notes":[1]}"#,
    ] {
        assert!(
            matches!(
                addon(returns(out)).run(&EVERY, &input()),
                Err(AddonError::BadOutput)
            ),
            "{out}"
        );
    }
    let nothing = module(r#"(func (export "run"))"#);
    assert_eq!(
        addon(nothing).run(&EVERY, &input()).unwrap(),
        Default::default()
    );
}

#[test]
fn styles_that_could_load_or_hide_loading_are_refused() {
    for css in [
        "body{background:url(https://evil.test/x)}",
        "body{background:URL(//evil.test)}",
        "body{background:url('a')}",
        "@import 'https://evil.test/a.css';",
        "@IMPORT url(a)",
        r"@\69mport 'a';",
        r"body{background:\75rl(a)}",
        "body{background:image-set('https://evil.test/a' 1x)}",
        "body{background:-webkit-image-set('a' 1x)}",
        "body{background:image('a')}",
        "body{background:src('a')}",
        "@font-face{font-family:x}",
        "</style><script>alert(1)</script>",
        "a{content:'x\n'; background:url(a)}",
        "a{content:\"/*\"; background:url(a)} b{content:\"*/\"}",
        "a{content:'unfinished",
        "/* unfinished url(a)",
        "a{width:expression(alert(1))}",
        "a{color:red}\u{0}",
        "a{colör:red}",
    ] {
        let out = serde_json::json!({ "style": css }).to_string();
        let got = addon(returns(&out)).run(&EVERY, &input());
        assert!(
            matches!(got, Err(AddonError::BadStyle(_))),
            "{css}: {got:?}"
        );
    }
    for css in [
        "@media (max-width: 600px) { a { transform: translateX(4px) } }",
        "p::after { content: 'see url(x) — é' }",
        ".a:not(.b) { width: calc(100% - var(--gap)); background: linear-gradient(red, blue) }",
    ] {
        let out = serde_json::json!({ "style": css }).to_string();
        let got = addon(returns(&out)).run(&EVERY, &input()).unwrap();
        assert_eq!(got.style.as_deref(), Some(css));
    }
}

#[test]
fn runaway_modules_are_stopped() {
    let spin = module(r#"(func (export "run") (loop $l (br $l)))"#);
    assert!(matches!(
        addon(spin).run(&EVERY, &input()),
        Err(AddonError::TooMuchWork)
    ));
    let spin_at_start = module(r#"(func $s (loop $l (br $l))) (start $s) (func (export "run"))"#);
    assert!(matches!(
        addon(spin_at_start).run(&EVERY, &input()),
        Err(AddonError::TooMuchWork)
    ));
    // Endless calls into the browser, each copying.
    let chatty = module(
        r#"(func (export "run")
             (loop $l (drop (call $get (i32.const 0) (i32.const 100000))) (br $l)))"#,
    );
    assert!(addon(chatty).run(&EVERY, &input()).is_err());
    let recursion = module(r#"(func $f (export "run") (call $f))"#);
    assert!(matches!(
        addon(recursion).run(&EVERY, &input()),
        Err(AddonError::Crashed)
    ));
}

#[test]
fn memory_and_output_are_limited() {
    // Asks for 64 MiB more; traps if it gets them.
    let greedy = module(
        r#"(func (export "run")
             (if (i32.ne (memory.grow (i32.const 1024)) (i32.const -1))
               (then unreachable)))"#,
    );
    assert!(addon(greedy).run(&EVERY, &input()).is_ok());
    let huge = wat::parse_str(r#"(module (memory (export "memory") 1000) (func (export "run")))"#)
        .unwrap();
    assert!(matches!(
        addon(huge).run(&EVERY, &input()),
        Err(AddonError::Crashed)
    ));
    let long = module(r#"(func (export "run") (call $set (i32.const 0) (i32.const 262145)))"#);
    let outside = module(r#"(func (export "run") (call $set (i32.const -1) (i32.const 100)))"#);
    let log_outside =
        module(r#"(func (export "run") (call $log (i32.const 262100) (i32.const 100)))"#);
    for wasm in [long, outside, log_outside] {
        assert!(matches!(
            addon(wasm).run(&EVERY, &input()),
            Err(AddonError::Crashed)
        ));
    }
}

#[test]
fn logs_are_kept_within_bounds() {
    let noisy = module(
        r#"(data (i32.const 0) "hi\1b")
           (func (export "run")
             (local $i i32)
             (loop $l
               (call $log (i32.const 0) (i32.const 3))
               (local.set $i (i32.add (local.get $i) (i32.const 1)))
               (br_if $l (i32.lt_u (local.get $i) (i32.const 500)))))"#,
    );
    let got = addon(noisy).run(&EVERY, &input()).unwrap();
    assert_eq!(got.log.len(), 100);
    assert_eq!(got.log[0], "hi");
}

#[test]
fn only_the_three_functions_can_be_imported() {
    for import in [
        r#"(import "wasi_snapshot_preview1" "fd_write" (func (param i32 i32 i32 i32) (result i32)))"#,
        r#"(import "opensearch" "fetch" (func (param i32 i32)))"#,
        r#"(import "env" "log" (func (param i32 i32)))"#,
        r#"(import "opensearch" "log" (memory 1))"#,
    ] {
        let wasm = wat::parse_str(format!("(module {import})")).unwrap();
        let manifest = manifest(&wasm, "[]", "[]");
        assert!(matches!(
            Addon::from_parts(&manifest, wasm),
            Err(AddonError::WantsMore)
        ));
    }
    // Right name, wrong shape.
    let wasm = wat::parse_str(
        r#"(module (import "opensearch" "log" (func)) (memory (export "memory") 1)
             (func (export "run")))"#,
    )
    .unwrap();
    assert!(matches!(
        addon(wasm).run(&EVERY, &input()),
        Err(AddonError::Crashed)
    ));
    let no_run = module("");
    assert!(matches!(
        addon(no_run).run(&EVERY, &input()),
        Err(AddonError::BadModule)
    ));
}

#[test]
fn an_altered_or_unreadable_module_is_refused() {
    let wasm = returns("{}");
    let listed = manifest(&wasm, ALL, r#"["example.com"]"#);
    let mut altered = wasm.clone();
    altered.push(0);
    assert!(matches!(
        Addon::from_parts(&listed, altered),
        Err(AddonError::Altered)
    ));
    for junk in [&b""[..], b"\0asm", b"(module)", b"\0asm\x01\0\0\0\xff\xff"] {
        let listed = manifest(junk, "[]", "[]");
        assert!(matches!(
            Addon::from_parts(&listed, junk.to_vec()),
            Err(AddonError::BadModule)
        ));
    }
}

#[test]
fn manifests_are_checked() {
    let wasm = returns("{}");
    let good = String::from_utf8(manifest(&wasm, ALL, r#"["*.Example.com."]"#)).unwrap();
    let addon = Addon::from_parts(good.as_bytes(), wasm.clone()).unwrap();
    assert_eq!(addon.manifest.sites, ["example.com"]);
    for (from, to) in [
        (r#""id":"test-addon""#, r#""id":"../evil""#),
        (r#""id":"test-addon""#, r#""id":"""#),
        (r#""name":"Test""#, r#""name":"  ""#),
        ("main.wasm", "../main.wasm"),
        ("main.wasm", "/etc/passwd"),
        ("main.wasm", "main.js"),
        (r#"["*.Example.com."]"#, r#"["co.uk"]"#),
        (r#"["*.Example.com."]"#, r#"["com"]"#),
        (r#"["*.Example.com."]"#, r#"["https://example.com/"]"#),
        (r#"["*.Example.com."]"#, "[]"),
        ("page_style", "cookies"),
        (r#""version":"1.0""#, r#""version":"1.0","extra":1"#),
    ] {
        let bad = good.replace(from, to);
        assert!(
            matches!(
                Addon::from_parts(bad.as_bytes(), wasm.clone()),
                Err(AddonError::BadManifest(_))
            ),
            "{to}"
        );
    }
}

#[test]
fn permissions_are_described_in_plain_words() {
    let wasm = returns("{}");
    let listed = manifest(&wasm, ALL, r#"["example.com","*"]"#);
    let sentences = Addon::from_parts(&listed, wasm.clone())
        .unwrap()
        .manifest
        .permission_sentences();
    assert_eq!(sentences[0], "Read the words on pages from every website.");
    assert!(sentences[1].starts_with("Change how pages"));
    assert_eq!(
        sentences[2],
        "See your search results and change their order."
    );
    assert_eq!(
        sentences[3],
        "It cannot use the internet or open your files."
    );
    let nothing = manifest(&wasm, "[]", "[]");
    let sentences = Addon::from_parts(&nothing, wasm)
        .unwrap()
        .manifest
        .permission_sentences();
    assert_eq!(sentences[0], "It does not ask to see anything.");
}

fn zipped(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in files {
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        writer.start_file(*name, options).unwrap();
        writer.write_all(bytes).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

#[test]
fn loads_from_a_zip_and_a_folder() {
    let wasm = returns(r#"{"notes":["hello"]}"#);
    let listed = manifest(&wasm, "[\"page_text\"]", r#"["example.com"]"#);
    let zip = zipped(&[("addon.json", &listed), ("main.wasm", &wasm)]);

    let folder = std::env::temp_dir().join(format!("assist-addon-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("addon.json"), &listed).unwrap();
    std::fs::write(folder.join("main.wasm"), &wasm).unwrap();
    let zip_path = folder.join("addon.zip");
    std::fs::write(&zip_path, &zip).unwrap();

    for addon in [
        Addon::from_zip(&zip).unwrap(),
        Addon::load(&zip_path).unwrap(),
        Addon::load(&folder).unwrap(),
    ] {
        assert_eq!(addon.run(&EVERY, &input()).unwrap().notes, ["hello"]);
    }

    #[cfg(unix)]
    {
        std::fs::remove_file(folder.join("main.wasm")).unwrap();
        std::fs::write(folder.join("real"), &wasm).unwrap();
        std::os::unix::fs::symlink(folder.join("real"), folder.join("main.wasm")).unwrap();
        assert!(matches!(Addon::load(&folder), Err(AddonError::Unreadable)));
    }
    std::fs::remove_dir_all(&folder).unwrap();

    // A small archive that unpacks to far more than allowed.
    let bomb = vec![0u8; 20 * 1024 * 1024];
    let zip = zipped(&[("addon.json", &listed), ("main.wasm", &bomb)]);
    assert!(zip.len() < 100_000);
    assert!(matches!(Addon::from_zip(&zip), Err(AddonError::TooLarge)));
    let zip = zipped(&[("addon.json", &bomb)]);
    assert!(matches!(Addon::from_zip(&zip), Err(AddonError::TooLarge)));
    assert!(matches!(
        Addon::from_zip(b"PK\x03\x04 broken"),
        Err(AddonError::Unreadable)
    ));
}
