//! Maps the many spellings of an attribute to one row name.

const ALIASES: &[(&str, &[&str])] = &[
    (
        "price",
        &[
            "product price",
            "list price",
            "sale price",
            "offer price",
            "price amount",
            "cost",
        ],
    ),
    ("brand", &["brand name", "manufacturer", "make"]),
    ("weight", &["item weight", "product weight", "net weight"]),
    ("color", &["colour"]),
    (
        "screen size",
        &["display size", "screen", "standing screen display size"],
    ),
    (
        "model",
        &["model number", "model name", "item model number"],
    ),
    (
        "dimensions",
        &["product dimensions", "item dimensions", "size dimensions"],
    ),
    (
        "rating",
        &["rating value", "average rating", "customer rating"],
    ),
    (
        "reviews",
        &["review count", "rating count", "number of reviews"],
    ),
    ("availability", &["stock", "stock status"]),
    ("author", &["authors", "creator"]),
    (
        "date published",
        &[
            "publication date",
            "published",
            "datepublished",
            "published time",
            "publish date",
        ],
    ),
    ("journal", &["journal title", "is part of"]),
    (
        "bedrooms",
        &["number of bedrooms", "beds", "number of rooms"],
    ),
    (
        "bathrooms",
        &["number of bathrooms total", "number of bathrooms", "baths"],
    ),
    (
        "floor size",
        &["floor area", "square footage", "living area", "area"],
    ),
    ("servings", &["recipe yield", "yield", "serves"]),
    ("calories", &["nutrition calories", "energy"]),
];

/// Lower-cases, splits camelCase, strips punctuation and applies the aliases.
pub(super) fn canonical(name: &str) -> String {
    let mut spaced = String::new();
    let mut after_lower = false;
    for c in name.chars() {
        if after_lower && c.is_uppercase() {
            spaced.push(' ');
        }
        after_lower = c.is_lowercase();
        let keep = c.is_alphanumeric();
        spaced.extend(if keep { c } else { ' ' }.to_lowercase());
    }
    let plain = crate::text::collapse_whitespace(&spaced);
    ALIASES
        .iter()
        .find(|(main, others)| *main == plain || others.contains(&plain.as_str()))
        .map_or(plain, |(main, _)| main.to_string())
}
