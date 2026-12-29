//! Saved maps, drawn by a small viewer of our own.

use super::{link, small_button, when};
use crate::features::own_address;
use crate::private_data::SavedMap;
use crate::search_page::{escape_html, page_shell};

const VIEWER: &str = include_str!("../../assets/ui/map.js");

pub(super) fn map_size(name: &str, label: &str, optional: bool) -> String {
    let none = if optional { r#"<option value="">No map</option>"# } else { "" };
    format!(
        r#"<label for="{name}">{label}</label><select id="{name}" name="{name}">{none}
<option value="town">A town: 10 km across, every path and building</option>
<option value="city" selected>A city: 30 km across, every street</option>
<option value="region">A region: 120 km across, main roads</option></select>"#
    )
}

pub(super) fn saved_maps(maps: &[SavedMap], now: u64) -> String {
    let rows: String = maps
        .iter()
        .enumerate()
        .map(|(n, map)| {
            format!(
                "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                link(&own_address("map", &[("map", &n.to_string())]), &map.name),
                super::size(map.bytes),
                when(now, map.saved_at),
                small_button(&format!("map_delete:{n}"), "Delete"),
            )
        })
        .collect();
    if rows.is_empty() {
        return String::new();
    }
    format!("<table><thead><tr><th>Map</th><th>Size</th><th>Saved</th><th></th></tr></thead><tbody>{rows}</tbody></table>")
}

pub fn map(map: &SavedMap) -> String {
    let area = &map.area;
    page_shell(
        &map.name,
        &format!(
            r#"<style>
#map {{ position: relative; height: min(70vh, 40rem); margin: 1rem 0 .5rem; }}
#map canvas {{ width: 100%; height: 100%; display: block; touch-action: none; cursor: grab; border: 1px solid var(--line); }}
#map .zoom {{ position: absolute; right: .75rem; top: .75rem; display: grid; gap: .25rem; }}
</style>
<h1>{name}</h1>
<form id="map-find"><label for="find">Find a street or place on this map</label>
<div class="row"><input id="find" autocomplete="off" spellcheck="false"><button>Find</button></div></form>
<ul id="map-found" aria-live="polite"></ul>
<div id="map" data-lat="{lat}" data-lon="{lon}" data-reach="{reach}" data-deepest="{deepest}">
<canvas tabindex="0" role="img" aria-label="Map of {name}. Arrow keys move it, plus and minus change how close it is."></canvas>
<div class="zoom"><button type="button" data-zoom="1" aria-label="Closer">+</button><button type="button" data-zoom="-1" aria-label="Further away">−</button></div>
</div>
<p class="quiet">© OpenStreetMap contributors, prepared by Protomaps. This map works without a connection, and nobody is told where you look.</p>
<script>{VIEWER}</script>"#,
            name = escape_html(&map.name),
            lat = area.lat,
            lon = area.lon,
            reach = area.reach,
            deepest = area.max_zoom,
        ),
    )
}
