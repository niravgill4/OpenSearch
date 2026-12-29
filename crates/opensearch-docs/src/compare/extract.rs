//! Reads attributes from structured data first, then from visible tables.

use scraper::{ElementRef, Html};
use serde_json::{Map, Value};

use super::names::canonical;
use crate::html::{element_text, meta_content, select};
use crate::text::{collapse_whitespace, truncate_chars};

const MAX_ATTRIBUTES: usize = 200;
const MAX_NAME_CHARS: usize = 60;
const MAX_VALUE_CHARS: usize = 500;
const MAX_JSON_DEPTH: usize = 6;

const TYPES: &[&str] = &[
    "product",
    "offer",
    "scholarlyarticle",
    "article",
    "newsarticle",
    "book",
    "recipe",
    "event",
    "realestatelisting",
    "residence",
    "apartment",
    "house",
    "singlefamilyresidence",
    "accommodation",
    "vehicle",
    "car",
    "jobposting",
    "movie",
    "softwareapplication",
    "hotel",
    "course",
];
const IGNORED_KEYS: &[&str] = &[
    "name",
    "description",
    "image",
    "url",
    "logo",
    "review",
    "text",
    "articleBody",
];

#[derive(Default)]
struct Attributes(Vec<(String, String)>);

impl Attributes {
    /// The first source to name an attribute wins.
    fn add(&mut self, name: &str, value: &str) {
        let value = collapse_whitespace(truncate_chars(value, MAX_VALUE_CHARS * 2));
        if name.chars().count() > MAX_NAME_CHARS
            || value.is_empty()
            || self.0.len() >= MAX_ATTRIBUTES
        {
            return;
        }
        let name = canonical(name);
        if !name.is_empty() && !self.0.iter().any(|(n, _)| *n == name) {
            self.0
                .push((name, truncate_chars(&value, MAX_VALUE_CHARS).to_string()));
        }
    }
}

pub(super) fn attributes(doc: &Html) -> Vec<(String, String)> {
    let mut found = Attributes::default();
    json_ld(doc, &mut found);
    microdata(doc, &mut found);
    tables(doc, &mut found);
    definition_lists(doc, &mut found);
    meta(doc, &mut found);
    found.0
}

fn json_ld(doc: &Html, found: &mut Attributes) {
    for script in select(doc, r#"script[type="application/ld+json"]"#) {
        let source = script.text().collect::<String>();
        if let Ok(value) = serde_json::from_str::<Value>(&source) {
            nodes(&value, 0, found);
        }
    }
}

fn nodes(value: &Value, depth: usize, found: &mut Attributes) {
    if depth > MAX_JSON_DEPTH {
        return;
    }
    match value {
        Value::Array(items) => items.iter().for_each(|v| nodes(v, depth + 1, found)),
        Value::Object(object) => {
            let types = object
                .get("@type")
                .map(|t| scalar_list(t).to_lowercase())
                .unwrap_or_default();
            if types.split(", ").any(|t| TYPES.contains(&t)) {
                properties(object, depth, found);
            }
            for key in ["@graph", "mainEntity"] {
                if let Some(child) = object.get(key) {
                    nodes(child, depth + 1, found);
                }
            }
        }
        _ => {}
    }
}

fn properties(object: &Map<String, Value>, depth: usize, found: &mut Attributes) {
    if depth > MAX_JSON_DEPTH {
        return;
    }
    if let Some(price) = object
        .get("price")
        .map(scalar_list)
        .filter(|p| !p.is_empty())
    {
        let currency = object
            .get("priceCurrency")
            .map(scalar_list)
            .unwrap_or_default();
        found.add("price", &format!("{price} {currency}"));
    }
    for (key, value) in object {
        if key.starts_with('@') || IGNORED_KEYS.contains(&key.as_str()) {
            continue;
        }
        match key.as_str() {
            "price" | "priceCurrency" => {}
            "offers" | "aggregateRating" | "nutrition" => {
                let first = value.as_array().and_then(|a| a.first()).unwrap_or(value);
                if let Some(nested) = first.as_object() {
                    properties(nested, depth + 1, found);
                }
            }
            "additionalProperty" => property_values(value, found),
            "availability" => {
                let value = scalar_list(value);
                found.add(key, value.rsplit('/').next().unwrap_or(&value));
            }
            "bestRating" | "worstRating" | "priceValidUntil" | "itemReviewed" => {}
            _ => found.add(key, &scalar_list(value)),
        }
    }
}

fn property_values(value: &Value, found: &mut Attributes) {
    let items = value
        .as_array()
        .map_or(std::slice::from_ref(value), Vec::as_slice);
    for item in items {
        if let (Some(name), Some(value)) =
            (item.get("name").and_then(Value::as_str), item.get("value"))
        {
            let unit = item.get("unitText").and_then(Value::as_str).unwrap_or("");
            found.add(name, &format!("{} {unit}", scalar_list(value)));
        }
    }
}

/// A short text form of a value: scalars as they are, objects by their name,
/// quantity or address, arrays joined.
fn scalar_list(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Array(items) => {
            let parts: Vec<String> = items
                .iter()
                .take(20)
                .map(scalar_list)
                .filter(|s| !s.is_empty())
                .collect();
            parts.join(", ")
        }
        Value::Object(object) => {
            let pick = |keys: &[&str]| {
                let parts: Vec<&str> = keys
                    .iter()
                    .filter_map(|k| object.get(*k)?.as_str())
                    .collect();
                parts.join(", ")
            };
            if let Some(quantity) = object.get("value") {
                let unit = pick(&["unitText"]);
                return format!("{} {unit}", scalar_list(quantity))
                    .trim()
                    .to_string();
            }
            let name = pick(&["name"]);
            if !name.is_empty() {
                return name;
            }
            match object.get("address") {
                Some(address) => scalar_list(address),
                None => pick(&[
                    "streetAddress",
                    "addressLocality",
                    "addressRegion",
                    "postalCode",
                    "addressCountry",
                ]),
            }
        }
        Value::Null => String::new(),
    }
}

fn microdata(doc: &Html, found: &mut Attributes) {
    let elements = select(doc, "[itemscope] [itemprop]");
    let price_currency = elements
        .iter()
        .find(|e| e.value().attr("itemprop") == Some("priceCurrency"))
        .map(|e| item_value(*e))
        .unwrap_or_default();
    for element in elements.into_iter().take(MAX_ATTRIBUTES * 4) {
        let Some(property) = element.value().attr("itemprop") else {
            continue;
        };
        if element.value().attr("itemscope").is_some() || property == "priceCurrency" {
            continue;
        }
        // `name` inside a brand or author scope names that property, not the item.
        let outer = element
            .ancestors()
            .take(8)
            .filter_map(ElementRef::wrap)
            .find(|a| a.value().attr("itemscope").is_some())
            .and_then(|scope| scope.value().attr("itemprop"));
        match (property, outer) {
            ("name", Some(outer)) => found.add(outer, &item_value(element)),
            (key, _) if IGNORED_KEYS.contains(&key) => {}
            ("price", _) => found.add(
                "price",
                &format!("{} {price_currency}", item_value(element)),
            ),
            (key, _) => found.add(key, &item_value(element)),
        }
    }
}

fn item_value(element: ElementRef) -> String {
    let attrs = element.value();
    let value = ["content", "datetime"].iter().find_map(|a| attrs.attr(a));
    let value = value.map(str::to_string).unwrap_or_else(|| {
        match attrs.attr("href").filter(|_| attrs.name() == "link") {
            Some(link) => link.rsplit('/').next().unwrap_or(link).to_string(),
            None => element_text(element),
        }
    });
    value.trim().to_string()
}

fn child_elements<'a>(element: ElementRef<'a>) -> impl Iterator<Item = ElementRef<'a>> {
    element.children().filter_map(ElementRef::wrap)
}

/// Two-cell rows are read as name and value.
fn tables(doc: &Html, found: &mut Attributes) {
    for row in select(doc, "table tr").into_iter().take(MAX_ATTRIBUTES * 4) {
        let cells: Vec<ElementRef> = child_elements(row)
            .filter(|c| matches!(c.value().name(), "th" | "td"))
            .take(3)
            .collect();
        let [name, value] = cells[..] else { continue };
        if value.value().name() == "td" {
            found.add(
                element_text(name).trim_end_matches(':'),
                &element_text(value),
            );
        }
    }
}

fn definition_lists(doc: &Html, found: &mut Attributes) {
    for term in select(doc, "dl dt").into_iter().take(MAX_ATTRIBUTES * 4) {
        let values: Vec<String> = term
            .next_siblings()
            .filter_map(ElementRef::wrap)
            .take_while(|e| e.value().name() == "dd")
            .take(10)
            .map(element_text)
            .collect();
        found.add(element_text(term).trim_end_matches(':'), &values.join(", "));
    }
}

const META: &[(&str, &[&str])] = &[
    ("brand", &["product:brand"]),
    ("availability", &["product:availability", "og:availability"]),
    (
        "date published",
        &[
            "citation_publication_date",
            "citation_date",
            "article:published_time",
        ],
    ),
    (
        "journal",
        &["citation_journal_title", "citation_conference_title"],
    ),
    ("publisher", &["citation_publisher"]),
    ("doi", &["citation_doi"]),
];

fn meta(doc: &Html, found: &mut Attributes) {
    if let Some(price) = meta_content(doc, &["product:price:amount", "og:price:amount"]) {
        let currency =
            meta_content(doc, &["product:price:currency", "og:price:currency"]).unwrap_or_default();
        found.add("price", &format!("{price} {currency}"));
    }
    let authors: Vec<&str> = select(doc, r#"meta[name="citation_author"]"#)
        .iter()
        .filter_map(|m| m.value().attr("content"))
        .take(50)
        .collect();
    found.add("author", &authors.join(", "));
    if let Some(author) = meta_content(doc, &["author"]) {
        found.add("author", &author);
    }
    for (name, keys) in META {
        if let Some(value) = meta_content(doc, keys) {
            found.add(name, &value);
        }
    }
}
