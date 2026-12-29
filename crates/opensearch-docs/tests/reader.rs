use opensearch_docs::reader::{
    apply_highlights, extract_article, extract_article_with, sanitize_html, Highlight, ImagePolicy,
};

const BASE: &str = "https://news.example.com/2026/story.html";

fn page() -> String {
    let para =
        "The harbour authority said on Tuesday that dredging would resume, after months of delay, \
                once the new survey of the channel had been completed and published.";
    format!(
        r##"<!doctype html><html><head>
<title>Harbour dredging resumes | Example News</title>
<meta property="og:title" content="Harbour dredging resumes">
<meta property="og:site_name" content="Example News">
<meta name="author" content="Mara Quill">
<meta property="article:published_time" content="2026-11-02T09:30:00Z">
<meta property="og:image" content="/img/harbour.jpg">
<style>.x{{color:red}}</style></head><body>
<nav><a href="/">Home</a> <a href="/world">World</a> <a href="/sport">Sport</a></nav>
<div class="sidebar"><p>Subscribe to our newsletter today, it is very good, honestly, you will like it.</p></div>
<article><h1>Harbour dredging resumes</h1>
<p>{para}</p>
<p>{para} See the <a href="report.pdf">full report</a> and <a href="#costs">costs</a>.</p>
<figure><img src="/img/dredger.jpg" alt="A dredger at work"><figcaption>Dredger</figcaption></figure>
<h2 id="costs">Costs</h2>
<p>{para}</p>
</article>
<div id="comments"><p>First comment, which is long enough to be scored as a paragraph, truly, yes.</p></div>
<footer><p>Copyright Example News, all rights reserved, forever and ever and ever.</p></footer>
<script>alert("tracking")</script>
</body></html>"##
    )
}

#[test]
fn extracts_article_body_and_metadata() {
    let article = extract_article(BASE, &page());
    assert_eq!(article.title, "Harbour dredging resumes");
    assert_eq!(article.byline.as_deref(), Some("Mara Quill"));
    assert_eq!(article.site.as_deref(), Some("Example News"));
    assert_eq!(article.published.as_deref(), Some("2026-11-02T09:30:00Z"));
    assert_eq!(
        article.lead_image.as_deref(),
        Some("https://news.example.com/img/harbour.jpg")
    );
    assert!(article.text.contains("dredging would resume"));
    for junk in [
        "newsletter",
        "First comment",
        "Copyright",
        "tracking",
        "World",
        "color:red",
    ] {
        assert!(
            !article.text.contains(junk),
            "{junk} leaked into: {}",
            article.text
        );
    }
    assert!(
        article.word_count > 70 && article.word_count < 110,
        "{}",
        article.word_count
    );
}

#[test]
fn links_are_absolute_and_images_omitted_by_default() {
    let article = extract_article(BASE, &page());
    assert!(
        article
            .html
            .contains(r#"href="https://news.example.com/2026/report.pdf""#),
        "{}",
        article.html
    );
    assert!(article
        .html
        .contains(r#"href="https://news.example.com/2026/story.html#costs""#));
    assert!(!article.html.contains("<img"));
    assert!(!article.html.contains("dredger.jpg"));
}

#[test]
fn images_can_be_kept_as_links() {
    let article = extract_article_with(BASE, &page(), ImagePolicy::Links);
    assert!(
        article
            .html
            .contains(r#"href="https://news.example.com/img/dredger.jpg""#),
        "{}",
        article.html
    );
    assert!(article.html.contains("A dredger at work"));
    assert!(!article.html.contains("<img"));
}

#[test]
fn hostile_markup_never_survives() {
    let vectors = [
        r#"<script>alert(1)</script>"#,
        r#"<img src=x onerror=alert(1)>"#,
        r#"<a href="javascript:alert(1)">a</a>"#,
        r#"<a href="JaVaScRiPt:alert(1)">a</a>"#,
        r#"<a href="  javascript:alert(1)">a</a>"#,
        "<a href=\"java\tscript:alert(1)\">a</a>",
        r#"<a href="&#106;avascript:alert(1)">a</a>"#,
        r#"<a href="data:text/html,<script>alert(1)</script>">a</a>"#,
        r#"<a href="vbscript:msgbox(1)">a</a>"#,
        r#"<a href="file:///etc/passwd">a</a>"#,
        r#"<iframe src="https://evil.example"></iframe>"#,
        r#"<iframe srcdoc="<script>alert(1)</script>"></iframe>"#,
        r#"<object data="https://evil.example"></object><embed src="https://evil.example">"#,
        r#"<svg><script>alert(1)</script></svg>"#,
        r#"<svg onload=alert(1)></svg>"#,
        r#"<math><mtext><table><mglyph><style><img src=x onerror=alert(1)>"#,
        r#"<noscript><p title="</noscript><img src=x onerror=alert(1)>">"#,
        r#"<p onclick="alert(1)" style="background:url(javascript:alert(1))">hi</p>"#,
        r#"<form action="https://evil.example"><input name=p type=password><button formaction=javascript:alert(1)>go</button></form>"#,
        r#"<meta http-equiv="refresh" content="0;url=https://evil.example">"#,
        r#"<base href="https://evil.example/">"#,
        r#"<link rel="stylesheet" href="https://evil.example/x.css">"#,
        r#"<style>@import 'https://evil.example/x.css';</style>"#,
        r#"<video src="https://evil.example/a.mp4" autoplay poster="https://evil.example/p.png"></video>"#,
        r#"<audio><source src="https://evil.example/a.mp3"></audio>"#,
        r#"<template><script>alert(1)</script></template>"#,
        r#"<!--><script>alert(1)</script>-->"#,
        r#"<p id="location" name="cookie">clobber</p>"#,
        r#"<a href="https://ok.example/" target="_top" ping="https://evil.example/t">x</a>"#,
        r#"<table background="https://evil.example/b.png"><tr><td>x</td></tr></table>"#,
    ];
    let bad = [
        "<script",
        "onerror",
        "onclick",
        "onload",
        "javascript:",
        "vbscript:",
        "data:",
        "file:",
        "<iframe",
        "<svg",
        "<style",
        "style=",
        "<img",
        "<form",
        "<input",
        "<meta",
        "<base",
        "<link",
        "<video",
        "<audio",
        "<object",
        "<embed",
        "id=",
        "name=",
        "target=",
        "ping=",
        "background=",
        "srcdoc",
    ];
    for vector in vectors {
        let filler =
            "Ordinary words, repeated to make this paragraph long enough to score well. ".repeat(3);
        let html = format!("<article><p>{filler}</p><p>{filler}</p>{vector}</article>");
        for out in [
            extract_article(BASE, &html).html,
            extract_article_with(BASE, &html, ImagePolicy::Links).html,
            sanitize_html(BASE, vector, ImagePolicy::Links),
        ] {
            let lower = out.to_lowercase();
            for needle in bad {
                assert!(
                    !lower.contains(needle),
                    "{needle} survived from {vector}: {out}"
                );
            }
        }
    }
}

#[test]
fn bad_base_drops_relative_links() {
    let out = sanitize_html(
        "javascript:alert(1)",
        r#"<a href="x">a</a> <a href="https://ok.example/">b</a>"#,
        ImagePolicy::Omit,
    );
    assert!(!out.contains("javascript"));
    assert!(out.contains("https://ok.example/"));
}

#[test]
fn deeply_nested_input_is_bounded() {
    for tag in ["<div>", "<ul><li>", "<b>", "<div></x>"] {
        let html = tag.repeat(200_000);
        let started = std::time::Instant::now();
        let _ = extract_article(BASE, &html);
        assert!(
            started.elapsed().as_secs() < 20,
            "{tag} took {:?}",
            started.elapsed()
        );
    }
}

#[test]
fn depth_limit_cannot_be_hidden_from() {
    for unit in [
        "<div a='<!--'>",
        "<!--x--!><div>",
        "<!--><div>",
        "<div a=\">\"><!--",
        "<svg><style><g>",
    ] {
        let html = unit.repeat(100_000);
        let started = std::time::Instant::now();
        let _ = sanitize_html(BASE, &html, ImagePolicy::Omit);
        assert!(
            started.elapsed().as_secs() < 10,
            "{unit} took {:?}",
            started.elapsed()
        );
    }
}

/// The parser re-opens unclosed formatting elements in every later paragraph,
/// so a small page can ask for hundreds of millions of nodes.
#[test]
fn reopened_formatting_elements_are_bounded() {
    let openers: String = (0..300).map(|i| format!("<b class={i}>")).collect();
    let html = format!("<p>{openers}</p>{}", "<p>x</p>".repeat(5000));
    let out = sanitize_html(BASE, &html, ImagePolicy::Omit);
    assert!(out.len() < 2 << 20, "{}", out.len());
}

#[test]
fn ordinary_unclosed_formatting_is_not_cut_short() {
    let html = format!(
        "{}<p>the end</p>",
        "<p><font face=x><b>word</p>".repeat(2000)
    );
    assert!(sanitize_html(BASE, &html, ImagePolicy::Omit).contains("the end"));
}

/// The tokenizer compares each attribute with all the earlier ones of its tag.
#[test]
fn enormous_attribute_lists_are_bounded() {
    let attributes: String = (0..150_000).map(|i| format!(" a{i}=1")).collect();
    let one = format!("<p>kept</p><div{attributes}>x</div>");
    let many = format!("<div{}>x</div>", &attributes[..80_000]).repeat(40);
    for html in [one, many] {
        let started = std::time::Instant::now();
        let _ = extract_article(BASE, &html);
        assert!(started.elapsed().as_secs() < 30, "{:?}", started.elapsed());
    }
}

#[test]
fn large_data_uris_and_scripts_do_not_truncate_the_page() {
    let html = format!(
        "<img src=\"data:image/png;base64,{}\"><script>{}</script><p>the end</p>",
        "A".repeat(1 << 20),
        "var a = 1; ".repeat(50_000)
    );
    assert!(sanitize_html(BASE, &html, ImagePolicy::Omit).contains("the end"));
}

#[test]
fn text_after_many_scripts_and_comments_is_kept() {
    let html = format!(
        "{}<p>the end</p>",
        "<script>a='<div>'</script><!-- <div> --><br><div></div>".repeat(5000)
    );
    assert!(sanitize_html(BASE, &html, ImagePolicy::Omit).contains("the end"));
}

#[test]
fn a_page_that_is_mostly_links_is_not_emptied() {
    let links: String = (0..20)
        .map(|i| format!("<li><a href=\"p{i}\">Chapter number {i}</a></li>"))
        .collect();
    let article = extract_article(BASE, &format!("<body><ul>{links}</ul></body>"));
    assert!(
        article.text.contains("Chapter number 7"),
        "{}",
        article.text
    );
}

#[test]
fn empty_and_garbage_input_do_not_panic() {
    for html in [
        "",
        "<",
        "</",
        "<!--",
        "<a href='",
        "\u{0}\u{1}\u{2}",
        "<p>\u{feff}é漢字</p>",
    ] {
        let _ = extract_article("not a url", html);
    }
}

fn highlight(text: &str, note: Option<&str>) -> Highlight {
    Highlight {
        url: BASE.into(),
        text: text.into(),
        note: note.map(Into::into),
        created: 1,
    }
}

#[test]
fn highlights_wrap_text_across_elements() {
    let html = "<p>Alpha beta <em>gamma</em> delta.</p><p>Epsilon zeta.</p>";
    let out = apply_highlights(
        html,
        &[highlight("beta gamma delta", Some("key \"point\""))],
    );
    assert_eq!(out.matches("<mark").count(), 3, "{out}");
    assert!(
        out.contains(r#"<mark title="key &quot;point&quot;">beta </mark>"#),
        "{out}"
    );
    assert!(out.contains("<em><mark"), "{out}");

    let across = apply_highlights(html, &[highlight("delta.\nEpsilon", None)]);
    assert!(
        across.contains("<mark>delta.</mark></p><p><mark>Epsilon</mark>"),
        "{across}"
    );
}

#[test]
fn highlights_ignore_missing_text_and_cannot_inject() {
    let html = "<p>5 &lt; 6 &amp; 7</p>";
    assert_eq!(apply_highlights(html, &[highlight("absent", None)]), html);
    let out = apply_highlights(
        html,
        &[highlight("5 < 6 & 7", Some("\"><script>x</script>"))],
    );
    assert!(out.contains("<mark title="), "{out}");
    assert!(!out.contains("<script"), "{out}");
    let hostile = apply_highlights(
        "<p onclick=x()>hello<script>bad()</script></p>",
        &[highlight("hello", None)],
    );
    assert_eq!(hostile, "<p><mark>hello</mark></p>");
}
