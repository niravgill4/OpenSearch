use std::io::Write;
use std::path::PathBuf;

use opensearch_docs::zim::Zim;

#[derive(Clone, Copy, PartialEq)]
enum Codec {
    Plain,
    Xz,
    Zstd,
}

enum Body {
    Blob(&'static str, Vec<u8>),
    Redirect(char, &'static str),
}

struct Item {
    namespace: char,
    url: &'static str,
    title: &'static str,
    body: Body,
}

fn item(
    namespace: char,
    url: &'static str,
    title: &'static str,
    mime: &'static str,
    data: &str,
) -> Item {
    Item {
        namespace,
        url,
        title,
        body: Body::Blob(mime, data.as_bytes().to_vec()),
    }
}

fn redirect(
    namespace: char,
    url: &'static str,
    title: &'static str,
    to: (char, &'static str),
) -> Item {
    Item {
        namespace,
        url,
        title,
        body: Body::Redirect(to.0, to.1),
    }
}

fn cluster(blobs: &[Vec<u8>], codec: Codec, extended: bool) -> Vec<u8> {
    let width = if extended { 8 } else { 4 };
    let mut offset = (blobs.len() + 1) * width;
    let mut body = Vec::new();
    for end in std::iter::once(0).chain(blobs.iter().map(Vec::len)) {
        offset += end;
        body.extend(&(offset as u64).to_le_bytes()[..width]);
    }
    blobs.iter().for_each(|b| body.extend(b));
    let (code, payload) = match codec {
        Codec::Plain => (1u8, body),
        Codec::Xz => {
            let mut encoder = liblzma::write::XzEncoder::new(Vec::new(), 6);
            encoder.write_all(&body).unwrap();
            (4, encoder.finish().unwrap())
        }
        Codec::Zstd => (5, zstd::encode_all(&body[..], 3).unwrap()),
    };
    let mut out = vec![code | if extended { 0x10 } else { 0 }];
    out.extend(payload);
    out
}

/// Writes a ZIM following the openZIM layout: header, mime list, dirents, pointer lists, clusters.
fn build(
    minor: u16,
    mut items: Vec<Item>,
    codec: Codec,
    extended: bool,
    main: Option<(char, &str)>,
) -> Vec<u8> {
    let front_listing = minor >= 1;
    if front_listing {
        items.push(item(
            'X',
            "listing/titleOrdered/v1",
            "",
            "application/octet-stream+zimlisting",
            "",
        ));
    }
    items.sort_by(|a, b| (a.namespace, a.url).cmp(&(b.namespace, b.url)));
    let index_of = |items: &[Item], ns: char, url: &str| {
        items
            .iter()
            .position(|i| i.namespace == ns && i.url == url)
            .unwrap() as u32
    };
    let mut by_title: Vec<u32> = (0..items.len() as u32).collect();
    by_title.sort_by_key(|&i| {
        let it = &items[i as usize];
        (
            it.namespace,
            if it.title.is_empty() {
                it.url
            } else {
                it.title
            },
        )
    });
    if front_listing {
        let listing: Vec<u8> = by_title
            .iter()
            .filter(|&&i| items[i as usize].namespace == 'C' && !items[i as usize].title.is_empty())
            .flat_map(|i| i.to_le_bytes())
            .collect();
        let at = index_of(&items, 'X', "listing/titleOrdered/v1") as usize;
        items[at].body = Body::Blob("application/octet-stream+zimlisting", listing);
    }
    let mut mimes: Vec<&str> = Vec::new();
    let mut blobs: Vec<Vec<u8>> = Vec::new();
    let mut dirents = Vec::new();
    for it in &items {
        let mut dirent = Vec::new();
        match &it.body {
            Body::Blob(mime, data) => {
                let code = mimes.iter().position(|m| m == mime).unwrap_or_else(|| {
                    mimes.push(mime);
                    mimes.len() - 1
                });
                dirent.extend((code as u16).to_le_bytes());
                dirent.extend([0, it.namespace as u8, 0, 0, 0, 0]);
                dirent.extend(((blobs.len() / 2) as u32).to_le_bytes());
                dirent.extend(((blobs.len() % 2) as u32).to_le_bytes());
                blobs.push(data.clone());
            }
            Body::Redirect(ns, url) => {
                dirent.extend(0xFFFFu16.to_le_bytes());
                dirent.extend([0, it.namespace as u8, 0, 0, 0, 0]);
                dirent.extend(index_of(&items, *ns, url).to_le_bytes());
            }
        }
        dirent.extend(it.url.bytes().chain([0]).chain(it.title.bytes()).chain([0]));
        dirents.push(dirent);
    }
    let clusters: Vec<Vec<u8>> = blobs
        .chunks(2)
        .map(|c| cluster(c, codec, extended))
        .collect();

    let mut mime_list: Vec<u8> = mimes.iter().flat_map(|m| m.bytes().chain([0])).collect();
    mime_list.push(0);
    let mut out = vec![0u8; 80];
    out.extend(&mime_list);
    let mut dirent_offsets = Vec::new();
    for dirent in &dirents {
        dirent_offsets.push(out.len() as u64);
        out.extend(dirent);
    }
    let url_ptr_pos = out.len() as u64;
    dirent_offsets
        .iter()
        .for_each(|o| out.extend(o.to_le_bytes()));
    let title_ptr_pos = out.len() as u64;
    by_title.iter().for_each(|i| out.extend(i.to_le_bytes()));
    let mut cluster_offsets = Vec::new();
    for c in &clusters {
        cluster_offsets.push(out.len() as u64);
        out.extend(c);
    }
    let cluster_ptr_pos = out.len() as u64;
    cluster_offsets
        .iter()
        .for_each(|o| out.extend(o.to_le_bytes()));
    let checksum_pos = out.len() as u64;
    out.extend([0; 16]);

    let main = main.map_or(u32::MAX, |(ns, url)| index_of(&items, ns, url));
    let mut header = Vec::new();
    header.extend(0x044D_495Au32.to_le_bytes());
    header.extend(if minor >= 1 { 6u16 } else { 5 }.to_le_bytes());
    header.extend(minor.to_le_bytes());
    header.extend([9; 16]);
    header.extend((items.len() as u32).to_le_bytes());
    header.extend((clusters.len() as u32).to_le_bytes());
    for pos in [url_ptr_pos, title_ptr_pos, cluster_ptr_pos, 80] {
        header.extend(pos.to_le_bytes());
    }
    header.extend(main.to_le_bytes());
    header.extend(u32::MAX.to_le_bytes());
    header.extend(checksum_pos.to_le_bytes());
    out[..80].copy_from_slice(&header);
    out
}

fn library(article_ns: char, image_ns: char) -> Vec<Item> {
    vec![
        item('M', "Title", "", "text/plain", "Tide Pedia"),
        item('M', "Language", "", "text/plain", "eng"),
        item(
            article_ns,
            "Spring_tide",
            "Spring tide",
            "text/html",
            "<p>Spring</p>",
        ),
        item(
            article_ns,
            "Neap_tide",
            "Neap tide",
            "text/html; charset=utf-8",
            "<p>Neap</p>",
        ),
        item(article_ns, "Spit", "Spit", "text/html", "<p>Spit</p>"),
        item(image_ns, "wave.png", "", "image/png", "PNGDATA"),
        redirect(
            article_ns,
            "King_tide",
            "King tide",
            (article_ns, "Spring_tide"),
        ),
        redirect(article_ns, "Loop_a", "Loop a", (article_ns, "Loop_b")),
        redirect(article_ns, "Loop_b", "Loop b", (article_ns, "Loop_a")),
    ]
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(bytes: &[u8]) -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("osdocs-{}-{n}.zim", std::process::id()));
        std::fs::write(&path, bytes).unwrap();
        Scratch(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn check(minor: u16, codec: Codec, extended: bool) {
    let (article, image) = if minor >= 1 { ('C', 'C') } else { ('A', 'I') };
    let file = Scratch::new(&build(
        minor,
        library(article, image),
        codec,
        extended,
        Some((article, "Spring_tide")),
    ));
    let mut zim = Zim::open(&file.0).unwrap();

    let meta = zim.metadata().unwrap();
    assert_eq!(
        (meta.title.as_str(), meta.language.as_str()),
        ("Tide Pedia", "eng")
    );

    let neap = zim.get("Neap_tide").unwrap().unwrap();
    assert_eq!(
        (neap.mime.as_str(), neap.data.as_slice()),
        ("text/html; charset=utf-8", &b"<p>Neap</p>"[..])
    );
    let king = zim.get("King_tide").unwrap().unwrap();
    assert_eq!(
        (king.path.as_str(), king.title.as_str()),
        ("Spring_tide", "Spring tide")
    );
    assert_eq!(zim.get("wave.png").unwrap().unwrap().data, b"PNGDATA");
    assert_eq!(
        zim.get(&format!("{image}/wave.png")).unwrap().unwrap().data,
        b"PNGDATA"
    );
    assert_eq!(zim.main_page().unwrap().unwrap().path, "Spring_tide");
    assert!(zim.get("Nothing").unwrap().is_none());
    assert!(zim.get("Loop_a").is_err());

    let found: Vec<String> = zim
        .search_titles("sp", 10)
        .unwrap()
        .into_iter()
        .map(|r| r.title)
        .collect();
    assert_eq!(found, ["Spit", "Spring tide"]);
    assert_eq!(zim.search_titles("Sp", 1).unwrap().len(), 1);
    assert!(zim.search_titles("zzz", 10).unwrap().is_empty());

    let mut paths: Vec<String> = zim.articles().unwrap().map(|a| a.unwrap().path).collect();
    paths.sort();
    assert_eq!(paths, ["Neap_tide", "Spit", "Spring_tide"]);
}

#[test]
fn new_namespace_scheme_all_codecs() {
    for codec in [Codec::Plain, Codec::Xz, Codec::Zstd] {
        check(1, codec, false);
        check(1, codec, true);
    }
}

#[test]
fn old_namespace_scheme_all_codecs() {
    for codec in [Codec::Plain, Codec::Xz, Codec::Zstd] {
        check(0, codec, false);
    }
}

#[test]
fn article_count_comes_from_front_listing() {
    let file = Scratch::new(&build(1, library('C', 'C'), Codec::Zstd, false, None));
    let mut zim = Zim::open(&file.0).unwrap();
    assert_eq!(zim.metadata().unwrap().article_count, 6);
    assert!(zim.main_page().unwrap().is_none());
}

#[test]
fn rejects_non_zim() {
    for bytes in [&b""[..], b"hello", &[0u8; 200]] {
        assert!(Zim::open(Scratch::new(bytes).0.as_path()).is_err());
    }
}

fn exercise(path: &std::path::Path) {
    let Ok(mut zim) = Zim::open(path) else { return };
    let _ = zim.metadata();
    let _ = zim.main_page();
    let _ = zim.get("Spring_tide");
    let _ = zim.get("King_tide");
    let _ = zim.search_titles("S", 5);
    if let Ok(articles) = zim.articles() {
        articles.take(20).for_each(drop);
    };
}

/// Truncated and bit-flipped archives must produce errors, never a panic, hang or huge allocation.
#[test]
fn mutated_archives_never_panic() {
    for codec in [Codec::Plain, Codec::Xz, Codec::Zstd] {
        let seed = build(
            1,
            library('C', 'C'),
            codec,
            codec == Codec::Xz,
            Some(('C', "Spring_tide")),
        );
        let mut state = 0x2545_F491_4F6C_DD1D_u64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state as usize
        };
        let file = Scratch::new(&seed);
        for _ in 0..1500 {
            let mut mutated = seed.clone();
            for _ in 0..=next() % 3 {
                let at = next() % mutated.len();
                match next() % 4 {
                    0 => mutated[at] = next() as u8,
                    1 => mutated[at] = 0xFF,
                    2 => mutated.truncate(at.max(1)),
                    _ => mutated[at] ^= 1 << (next() % 8),
                }
            }
            std::fs::write(&file.0, &mutated).unwrap();
            exercise(&file.0);
        }
    }
}

/// Runs against real archives, e.g. a checkout of openzim/zim-testing-suite:
/// `ZIM_TEST_DATA_DIR=.../data cargo test -p opensearch-docs --test zim -- --ignored`
#[test]
#[ignore = "needs ZIM_TEST_DATA_DIR"]
fn real_archives() {
    let root = std::env::var("ZIM_TEST_DATA_DIR").expect("ZIM_TEST_DATA_DIR");
    let dirs = std::fs::read_dir(root).unwrap().flatten();
    let files = dirs.flat_map(|d| std::fs::read_dir(d.path()).into_iter().flatten().flatten());
    for path in files
        .map(|f| f.path())
        .filter(|p| p.extension().is_some_and(|e| e == "zim"))
    {
        if path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("invalid.")
        {
            exercise(&path);
            continue;
        }
        let mut zim = Zim::open(&path).unwrap_or_else(|e| panic!("{path:?}: {e}"));
        let meta = zim.metadata().unwrap();
        let main = zim
            .main_page()
            .unwrap()
            .unwrap_or_else(|| panic!("{path:?}: no main page"));
        let articles: Vec<_> = zim
            .articles()
            .unwrap()
            .map(|a| a.unwrap_or_else(|e| panic!("{path:?}: {e}")))
            .collect();
        let first = &articles[0];
        let prefix: String = first.title.chars().take(3).collect();
        let hits = zim.search_titles(&prefix, 50).unwrap();
        println!(
            "{path:?}: {meta:?} main={} articles={} hits({prefix})={}",
            main.path,
            articles.len(),
            hits.len()
        );
        assert!(!hits.is_empty() && !meta.title.is_empty());
        assert_eq!(zim.get(&first.path).unwrap().unwrap().data, first.data);
    }
}
