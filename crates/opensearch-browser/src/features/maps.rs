//! Maps to look at without a connection.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use opensearch_docs::maps::{extract, find_place, find_place_in, keep, shapes, Area, Extract, KeptMap, Place, Tile};
use opensearch_docs::DocsError;
use opensearch_net::ShieldedClient;

use super::{argument, Form};
use crate::app::{now, Job, OpenSearchApp};
use crate::pages::{maps, size};
use crate::private_data::SavedMap;
use crate::webviews::Pane;

/// Protomaps publishes a map of the world every day and keeps those of the past week.
const BUILDS: &str = "https://build.protomaps.com";
const DAYS_KEPT: u64 = 7;
const DAY: u64 = 86_400;
/// The most tiles a page may ask for at once.
const MOST_TILES: usize = 60;

enum Problem {
    Network,
    Map(DocsError),
}

impl From<DocsError> for Problem {
    fn from(e: DocsError) -> Self {
        Self::Map(e)
    }
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Network => write!(f, "the map service did not answer. Check your connection, or try again in a moment"),
            Self::Map(DocsError::TooLarge(_)) => write!(f, "that area is too large. Choose a smaller one"),
            Self::Map(DocsError::NotFound) => write!(f, "there is no map of that area"),
            Self::Map(e) => write!(f, "{e}"),
        }
    }
}

impl OpenSearchApp {
    pub(super) fn maps_command(&mut self, name: &str, value: &str) -> bool {
        let id = self.tab().id;
        match name {
            "map_save" => {
                let form = Form::read(value);
                match find_place(form.text("place").trim()) {
                    Some(place) => self.save_map(id, &place, form.text("size")),
                    None => self.tell(id, "OpenSearch does not know where that is. Use the nearest larger town, or a position such as 41.15, -8.61."),
                }
            }
            "map_delete" => {
                if let Some(at) = value.parse().ok().filter(|at| *at < self.private.maps.len()) {
                    let map = self.private.maps.remove(at);
                    self.open_map = None;
                    let _ = std::fs::remove_file(self.paths.maps().join(map.file));
                    self.changed();
                    self.open("opensearch://offline");
                }
            }
            "map_tiles" => self.send_tiles(id, value),
            "map_find" => self.find_on_map(id, value),
            _ => return false,
        }
        true
    }

    pub(super) fn maps_page(&self, name: &str) -> Option<String> {
        if name != "map" {
            return None;
        }
        let map = self.private.maps.get(self.page_argument("map")?.parse::<usize>().ok()?)?;
        Some(maps::map(map))
    }

    /// Saves a map of the place a trip goes to, if the browser knows one.
    pub(super) fn map_for_trip(&mut self, tab: u64, topic: &str, size: &str) {
        match find_place_in(topic).or_else(|| find_place(topic)) {
            Some(place) => self.save_map(tab, &place, size),
            None => {
                let said = format!("{} No map was saved, because OpenSearch does not know where “{topic}” is. You can save one under Maps.", self.status);
                self.tell(tab, said);
            }
        }
    }

    fn save_map(&mut self, tab: u64, place: &Place, how_much: &str) {
        let Some(area) = Area::round(place.lat, place.lon, how_much) else {
            return;
        };
        if self.vault.is_none() {
            return self.tell(tab, "Open your vault first. A map shows where you are going, so it is kept only where your vault protects it.");
        }
        let client = match self.client(self.tab().route, &format!("map-{tab}")) {
            Ok(client) => client,
            Err(e) => return self.tell(tab, e),
        };
        let folder = self.paths.maps();
        let name = if place.country.is_empty() { place.name.clone() } else { format!("{}, {}", place.name, place.country) };
        self.tell(tab, format!("Looking for a map of {name}…"));
        let (report, epoch) = (self.reporter(), self.vault_epoch);
        self.spawn(async move {
            let progress = |done, total| {
                let words = format!("Saving the map of {name}: {} of {}…", size(done), size(total));
                report(Box::new(move |app: &mut OpenSearchApp| app.tell(tab, words)));
            };
            let saved = match download(&client, &area, progress).await {
                Ok(map) => write(&folder, &map).map_err(Problem::Map),
                Err(e) => Err(e),
            };
            Box::new(move |app: &mut OpenSearchApp| match saved {
                Ok((file, key, bytes)) if epoch == app.vault_epoch => {
                    app.private.maps.push(SavedMap { name: name.clone(), area, saved_at: now(), bytes, file, key });
                    app.changed();
                    app.redraw_own_pages();
                    app.tell(tab, format!("Saved the map of {name}, {}.", size(bytes)));
                }
                // The vault it was for has been locked or erased.
                Ok((file, ..)) => {
                    let _ = std::fs::remove_file(folder.join(file));
                }
                Err(e) => app.tell(tab, format!("The map of {name} could not be saved: {e}.")),
            }) as Job
        });
    }

    /// Deletes map files that the vault just opened does not know, such as one whose download
    /// was interrupted.
    pub(crate) fn delete_lost_maps(&self) {
        for file in std::fs::read_dir(self.paths.maps()).into_iter().flatten().flatten() {
            let name = file.file_name();
            if !self.private.maps.iter().any(|m| name == *m.file) {
                let _ = std::fs::remove_file(file.path());
            }
        }
    }

    /// The map in `tab`, opened if it is not yet.
    fn map_in(&mut self, tab: u64) -> Option<Arc<Mutex<KeptMap>>> {
        let url = self.tab_by_id(tab)?.url().to_string();
        let map = self.private.maps.get(argument(&url, "map")?.parse::<usize>().ok()?)?;
        if let Some((_, open)) = self.open_map.as_ref().filter(|(file, _)| *file == map.file) {
            return Some(Arc::clone(open));
        }
        match KeptMap::open(&self.paths.maps().join(&map.file), &map.key) {
            Ok(open) => {
                let open = Arc::new(Mutex::new(open));
                self.open_map = Some((map.file.clone(), Arc::clone(&open)));
                Some(open)
            }
            Err(_) => {
                self.tell(tab, "This map's file is missing or damaged. Delete it and save it again.");
                None
            }
        }
    }

    /// Runs `function(answer)` in the browser's own page shown in `tab`.
    fn answer_page(&self, tab: u64, function: &str, answer: &serde_json::Value) {
        if let Some(webview) = self.webviews.get(tab, Pane::Own) {
            let _ = webview.evaluate_script(&format!("window.{function} && {function}({answer})"));
        }
    }

    fn send_tiles(&mut self, tab: u64, list: &str) {
        let wanted: Vec<Tile> = list.split(' ').filter_map(Tile::parse).take(MOST_TILES).collect();
        let Some(map) = self.map_in(tab) else { return };
        let report = self.reporter();
        self.spawn_blocking(move || {
            for tile in wanted {
                let bytes = map.lock().unwrap_or_else(PoisonError::into_inner).tile(tile);
                let shapes = bytes.ok().flatten().and_then(|b| shapes(&b).ok()).unwrap_or_default();
                let answer = serde_json::json!({ "z": tile.z, "x": tile.x, "y": tile.y, "shapes": shapes });
                report(Box::new(move |app: &mut OpenSearchApp| app.answer_page(tab, "mapTile", &answer)));
            }
            Box::new(|_| {})
        });
    }

    fn find_on_map(&mut self, tab: u64, words: &str) {
        let Some(map) = self.map_in(tab) else { return };
        let words = words.to_string();
        self.spawn_blocking(move || {
            let found = map.lock().unwrap_or_else(PoisonError::into_inner).find(&words, 12).unwrap_or_default();
            let answer = serde_json::json!(found);
            Box::new(move |app| app.answer_page(tab, "mapFound", &answer))
        });
    }
}

/// Takes the area out of the newest map of the world there is.
async fn download(client: &ShieldedClient, area: &Area, progress: impl Fn(u64, u64)) -> Result<Extract, Problem> {
    let today = now();
    for days in 0..DAYS_KEPT {
        let url = format!("{BUILDS}/{}.pmtiles", day(today - days * DAY));
        // Today's may not be out yet.
        if client.fetch_range(&url, 0, 8).await.is_ok() {
            let fetch = |at, len| {
                let (client, url) = (client.clone(), url.clone());
                async move {
                    for wait in [1, 4] {
                        if let Ok(bytes) = client.fetch_range(&url, at, len).await {
                            return Ok(bytes);
                        }
                        tokio::time::sleep(Duration::from_secs(wait)).await;
                    }
                    client.fetch_range(&url, at, len).await.map_err(|_| Problem::Network)
                }
            };
            return extract(area, fetch, progress).await;
        }
    }
    Err(Problem::Network)
}

fn write(folder: &std::path::Path, map: &Extract) -> Result<(String, [u8; 32], u64), DocsError> {
    std::fs::create_dir_all(folder)?;
    let file = format!("{:032x}", rand::random::<u128>());
    let path = folder.join(&file);
    let key = keep(map, &path).inspect_err(|_| {
        let _ = std::fs::remove_file(&path);
    })?;
    Ok((file, key, std::fs::metadata(path)?.len()))
}

/// `20261229`, in UTC.
fn day(time: u64) -> String {
    let (day, month, year) = crate::pages::day_month_year(time);
    format!("{year}{month:02}{day:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_are_named_after_their_day() {
        assert_eq!(day(1_798_502_400), "20261229");
        assert_eq!(day(951_782_400), "20000229");
    }

    /// Uses the real service, so it runs only when asked for: `cargo test -- --ignored real_map`.
    #[tokio::test]
    #[ignore = "needs the internet"]
    async fn a_real_map_is_downloaded() {
        let blocker = opensearch_net::TrackerBlocker::with_builtin_rules();
        let client = ShieldedClient::new(opensearch_net::RoutingPolicy::DirectShielded, blocker, "https://1.1.1.1/dns-query").unwrap();
        let place = find_place("Lisbon").unwrap();
        let area = Area::round(place.lat, place.lon, "town").unwrap();
        let map = download(&client, &area, |done, total| eprintln!("MAP {done} of {total}")).await.map_err(|e| e.to_string()).unwrap();
        let folder = std::env::temp_dir().join(format!("opensearch-real-map-{}", std::process::id()));
        let (file, key, bytes) = write(&folder, &map).unwrap();
        let mut kept = KeptMap::open(&folder.join(file), &key).unwrap();
        let found = kept.find("Rua Augusta", 5).unwrap();
        let layers: std::collections::BTreeSet<String> = shapes(&kept.tile(Tile::at(place.lat, place.lon, 15)).unwrap().unwrap()).unwrap().into_iter().map(|s| format!("{}/{}", s.l, s.k)).collect();
        eprintln!("MAP {} tiles, {bytes} bytes, found {found:?}, drawn {layers:?}", map.tiles.len());
        let _ = std::fs::remove_dir_all(folder);
        assert!(!found.is_empty());
    }
}
