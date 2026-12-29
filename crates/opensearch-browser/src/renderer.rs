use scraper::{Html, Node};

/// A styled semantic block in the pure-Rust Phase 5B render tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenderNode {
    Heading { level: u8, text: String },
    Paragraph(String),
    Link { text: String, href: String },
    CodeBlock(String),
    ListItem(String),
}

/// Pure-Rust parsed representation of a web page for native GPU rendering.
#[derive(Debug, Clone, Default)]
pub struct RenderTree {
    pub title: String,
    pub nodes: Vec<RenderNode>,
}

impl RenderTree {
    /// Parses the page at `address` into a clean, script-stripped `RenderTree` ready for `egui`/`wgpu` layout.
    pub fn from_html(address: &str, html: &str) -> Self {
        let base = url::Url::parse(address).ok();
        let doc = Html::parse_document(html);
        let title_sel = scraper::Selector::parse("title").unwrap();
        let title = doc
            .select(&title_sel)
            .next()
            .map(|el| el.text().collect::<String>().trim().to_string())
            .unwrap_or_else(|| "Untitled".to_string());

        let mut nodes = Vec::new();
        let body_sel = scraper::Selector::parse("body").unwrap();
        let root = doc.select(&body_sel).next().unwrap_or_else(|| doc.root_element());
        walk_element(root, base.as_ref(), &mut nodes);

        Self { title, nodes }
    }
}

fn walk_element(el: scraper::ElementRef<'_>, base: Option<&url::Url>, out: &mut Vec<RenderNode>) {
    let tag = el.value().name();
    if matches!(tag, "script" | "style" | "noscript" | "svg") {
        return;
    }

    match tag {
        "h1" | "h2" | "h3" | "h4" => {
            let level = tag[1..].parse::<u8>().unwrap_or(2);
            let text = clean_text(el);
            if !text.is_empty() {
                out.push(RenderNode::Heading { level, text });
            }
        }
        "p" => {
            let text = clean_text(el);
            if !text.is_empty() {
                out.push(RenderNode::Paragraph(text));
            }
        }
        "pre" | "code" => {
            let text = el.text().collect::<String>();
            if !text.trim().is_empty() {
                out.push(RenderNode::CodeBlock(text.trim().to_string()));
            }
        }
        "li" => {
            let text = clean_text(el);
            if !text.is_empty() {
                out.push(RenderNode::ListItem(text));
            }
        }
        "a" => {
            if let Some(href) = el.value().attr("href") {
                let text = clean_text(el);
                if !text.is_empty() {
                    out.push(RenderNode::Link {
                        text,
                        // The page is shown without its address, so links must be complete.
                        href: base
                            .and_then(|b| b.join(href).ok())
                            .map_or_else(|| href.to_string(), |u| u.to_string()),
                    });
                }
            }
        }
        _ => {
            for child in el.children() {
                if let Node::Element(_) = child.value() {
                    if let Some(child_el) = scraper::ElementRef::wrap(child) {
                        walk_element(child_el, base, out);
                    }
                }
            }
        }
    }
}

fn clean_text(el: scraper::ElementRef<'_>) -> String {
    el.text()
        .collect::<Vec<_>>()
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
