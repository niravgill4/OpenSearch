//! Reads areas out of small PMTiles files made here.

use std::collections::BTreeMap;
use std::io::Write;

use opensearch_docs::maps::{extract, keep, names, KeptMap, shapes, unpack, Area, Tile};
use opensearch_docs::DocsError;
use proptest::prelude::*;

fn number(mut n: u64, out: &mut Vec<u8>) {
    while n >= 0x80 {
        out.push(n as u8 | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
}

fn field(id: u64, bytes: &[u8], out: &mut Vec<u8>) {
    number(id << 3 | 2, out);
    number(bytes.len() as u64, out);
    out.extend_from_slice(bytes);
}

fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut packed = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    packed.write_all(bytes).unwrap();
    packed.finish().unwrap()
}

/// A tile with one road called `name`, from (0, 0) to (2048, 2048) and on to (4096, 2048).
fn road(name: &str) -> Vec<u8> {
    let mut feature = Vec::new();
    field(2, &[0, 0, 1, 1], &mut feature);
    feature.extend([3 << 3, 2]);
    let mut lines = Vec::new();
    for n in [9, 0, 0, 2 << 3 | 2, 4096, 4096, 4096, 0] {
        number(n, &mut lines);
    }
    field(4, &lines, &mut feature);
    let mut layer = Vec::new();
    field(1, b"roads", &mut layer);
    field(2, &feature, &mut layer);
    field(3, b"kind", &mut layer);
    field(3, b"name", &mut layer);
    for value in ["major_road", name] {
        let mut said = Vec::new();
        field(1, value.as_bytes(), &mut said);
        field(4, &said, &mut layer);
    }
    let mut tile = Vec::new();
    field(3, &layer, &mut tile);
    gzip(&tile)
}

fn directory(entries: &[(u64, u32, u64, u64)]) -> Vec<u8> {
    let mut out = Vec::new();
    number(entries.len() as u64, &mut out);
    let mut last = 0;
    for e in entries {
        number(e.0 - last, &mut out);
        last = e.0;
    }
    entries.iter().for_each(|e| number(e.1.into(), &mut out));
    entries.iter().for_each(|e| number(e.2, &mut out));
    entries.iter().for_each(|e| number(e.3 + 1, &mut out));
    gzip(&out)
}

/// A file with the world at levels 0 to 2, where the whole of level 2 is one shared tile and
/// levels 1 and 2 are behind a second directory.
fn world() -> Vec<u8> {
    let tiles = [road("World"), road("Quarter"), road("Sea")];
    let at = |n: usize| tiles[..n].iter().map(|t| t.len() as u64).sum::<u64>();
    let entry = |id, run, n: usize| (id, run, tiles[n].len() as u64, at(n));
    let leaf = directory(&[entry(1, 4, 1), entry(5, 16, 2)]);
    let root = directory(&[entry(0, 1, 0), (1, 0, leaf.len() as u64, 0)]);
    let mut out = b"PMTiles\x03".to_vec();
    let leaves_at = 127 + root.len() as u64;
    let tiles_at = leaves_at + leaf.len() as u64;
    for n in [127, root.len() as u64, 0, 0, leaves_at, leaf.len() as u64, tiles_at, at(3), 21, 3, 3] {
        out.extend(n.to_le_bytes());
    }
    out.extend([1, 2, 2, 1, 0, 2]);
    out.resize(127, 0);
    [root, leaf].iter().chain(&tiles).for_each(|part| out.extend(part));
    out
}

async fn read(file: &[u8], area: &Area) -> Result<opensearch_docs::maps::Extract, DocsError> {
    extract(
        area,
        |at, len| async move {
            let end = ((at + len) as usize).min(file.len());
            Ok(file.get(at as usize..end).unwrap_or_default().to_vec())
        },
        |done, total| assert!(done <= total),
    )
    .await
}

fn block_on<T>(work: impl std::future::Future<Output = T>) -> T {
    let mut work = std::pin::pin!(work);
    let mut context = std::task::Context::from_waker(std::task::Waker::noop());
    loop {
        if let std::task::Poll::Ready(done) = work.as_mut().poll(&mut context) {
            return done;
        }
    }
}

#[test]
fn an_area_is_read_out_of_a_large_file() {
    let file = world();
    let area = Area::round(38.72, -9.14, "city").unwrap();
    let map = block_on(read(&file, &area)).unwrap();
    assert_eq!(map.tiles.keys().map(|t| t.z).collect::<Vec<_>>(), [0, 1, 2]);
    let said: BTreeMap<u8, String> = map
        .tiles
        .iter()
        .map(|(tile, (at, len))| {
            let bytes = &map.data[*at as usize..][..*len as usize];
            (tile.z, shapes(bytes).unwrap()[0].n.clone())
        })
        .collect();
    assert_eq!(said.into_values().collect::<Vec<_>>(), ["World", "Quarter", "Sea"]);
}

#[test]
fn roads_have_their_kind_name_and_place() {
    let tile = road("Rua Augusta");
    let shape = &shapes(&tile).unwrap()[0];
    assert_eq!((shape.l.as_str(), shape.k.as_str(), shape.t), ("roads", "major_road", 2));
    assert_eq!(shape.g, [[0, 0, 2048, 2048, 4096, 2048]]);
    let named = names(Tile::parse("0/0/0").unwrap(), &tile).unwrap();
    assert_eq!(named[0].name, "Rua Augusta");
    assert!(named[0].lat.abs() < 0.01 && named[0].lon.abs() < 0.01);
}

#[test]
fn tiles_are_where_the_web_expects_them() {
    // From the formula on the OpenStreetMap wiki, worked out separately.
    assert_eq!(Tile::at(38.7223, -9.1393, 14), Tile { z: 14, x: 7776, y: 6277 });
    assert_eq!(Tile::at(-33.8568, 151.2153, 15), Tile { z: 15, x: 30147, y: 19662 });
    assert!(Tile::parse("2/4/0").is_none() && Tile::parse("16/0/0").is_none() && Tile::parse("1/0/0/0").is_none());
}

#[test]
fn a_kept_map_opens_only_with_its_key() {
    let file = world();
    let map = block_on(read(&file, &Area::round(38.72, -9.14, "city").unwrap())).unwrap();
    let path = std::env::temp_dir().join(format!("opensearch-map-{}", std::process::id()));
    let key = keep(&map, &path).unwrap();
    let written = std::fs::read(&path).unwrap();
    let mut kept = KeptMap::open(&path, &key).unwrap();
    assert_eq!(kept.max_zoom(), 2);
    let tile = Tile::at(38.72, -9.14, 2);
    assert_eq!(shapes(&kept.tile(tile).unwrap().unwrap()).unwrap()[0].n, "Sea");
    assert!(kept.tile(Tile { z: 2, x: 0, y: 3 }).unwrap().is_none());
    assert_eq!(kept.find("SE", 5).unwrap()[0].name, "Sea");
    assert!(kept.find("quarter", 5).unwrap().is_empty(), "only the closest level is searched");
    assert!(KeptMap::open(&path, &[7; 32]).is_err());
    assert!(!written.windows(4).any(|w| w == b"\"z\":"), "the list of tiles can be read");
    std::fs::remove_file(&path).unwrap();
}

proptest! {
    #[test]
    fn hostile_files_never_break_the_reader(mut file in Just(world()), at in 0usize..400, byte: u8, cut in 0usize..600) {
        let len = file.len();
        file[at % len] = byte;
        file.truncate(cut.max(100));
        let _ = block_on(read(&file, &Area::round(10.0, 20.0, "town").unwrap()));
    }

    #[test]
    fn hostile_tiles_never_break_the_reader(bytes in proptest::collection::vec(any::<u8>(), 0..300)) {
        let _ = shapes(&bytes);
        let _ = unpack(&bytes);
    }
}
