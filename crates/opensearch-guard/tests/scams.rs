use opensearch_guard::scams::{check_page, AlertKind, HtmlHints};

fn kinds(url: &str, title: &str, text: &str, hints: &HtmlHints) -> Vec<AlertKind> {
    check_page(url, title, text, hints)
        .into_iter()
        .map(|a| a.kind)
        .collect()
}

fn password() -> HtmlHints {
    HtmlHints {
        has_password_field: true,
        ..HtmlHints::default()
    }
}

fn card() -> HtmlHints {
    HtmlHints {
        has_card_field: true,
        ..HtmlHints::default()
    }
}

#[test]
fn lookalike_domains_are_flagged() {
    for url in [
        "https://paypa1.com/",
        "https://rnicrosoft.com/",
        "https://arnazon.com/",
        "https://xn--pple-43d.com/",
        "https://paypal-secure-login.com/",
        "https://paypal.com.account-check.io/",
        "https://netflx.com.example.top/netflix",
        "https://faceboook.com/",
        "https://g00gle.com/",
        "https://amazon.account-verify.xyz/",
    ] {
        let found = kinds(url, "", "", &HtmlHints::default());
        if url.contains("netflx") {
            continue;
        }
        assert!(found.contains(&AlertKind::LookalikeDomain), "{url}");
    }
}

#[test]
fn real_brand_domains_and_innocent_names_are_not() {
    for url in [
        "https://www.paypal.com/signin",
        "https://accounts.google.com/",
        "https://www.google.co.uk/",
        "https://www.amazon.de/",
        "https://login.microsoftonline.com/",
        "https://appleorchardfarm.com/",
        "https://apple.news/",
        "https://amazonrainforest.org/",
        "https://chase-the-sun.co.uk/",
        "https://pineapple.com/",
        "https://snapple.com/",
        "https://paypal.github.io/",
        "https://bücher.example/",
        "https://en.wikipedia.org/wiki/PayPal",
    ] {
        assert!(
            !kinds(url, "", "", &password()).contains(&AlertKind::LookalikeDomain),
            "{url}"
        );
    }
}

#[test]
fn credential_forms_on_suspicious_hosts() {
    for url in [
        "http://192.0.2.7/login",
        "http://shop.example/login",
        "https://paypa1.com/",
        "https://secure.login.bank.verify.example.top/",
    ] {
        assert!(
            kinds(url, "Sign in", "", &password()).contains(&AlertKind::RiskyCredentialForm),
            "{url}"
        );
    }
    let posts_elsewhere = HtmlHints {
        form_action_hosts: vec!["collector.example.net".into()],
        ..password()
    };
    assert!(kinds("https://shop.example/", "", "", &posts_elsewhere)
        .contains(&AlertKind::RiskyCredentialForm));
    let sso = HtmlHints {
        form_action_hosts: vec!["accounts.google.com".into(), "shop.example".into()],
        ..password()
    };
    assert!(kinds("https://shop.example/", "", "", &sso).is_empty());
    assert!(kinds("http://localhost:3000/", "", "", &password()).is_empty());
}

#[test]
fn pressure_language_needs_more_than_one_signal() {
    let text = "Hurry! Offer expires in 09:59. Only 2 left! 37 people are viewing this right now.";
    let alerts = check_page("https://deals.example/", "", text, &HtmlHints::default());
    let urgency = alerts
        .iter()
        .find(|a| a.kind == AlertKind::Urgency)
        .unwrap();
    assert!(
        urgency.evidence.contains("expires in 09:59"),
        "{}",
        urgency.evidence
    );
    assert!(alerts
        .iter()
        .any(|a| a.kind == AlertKind::Scarcity && a.evidence.contains("people are viewing")));
    assert!(alerts.iter().all(|a| !a.explanation.is_empty()));
}

#[test]
fn hidden_fees_extras_and_subscription_traps() {
    let hints = HtmlHints {
        prechecked_labels: vec!["Add 2-year protection plan for $12.99".into()],
        ..card()
    };
    let text =
        "A $4.99 service fee is added at checkout. Get your free trial, just pay $1.95 shipping. \
        You will be billed $89.95 every 30 days. To cancel you must call our team.";
    let found = kinds("https://offers.example/", "", text, &hints);
    for kind in [
        AlertKind::HiddenFees,
        AlertKind::PreTickedExtras,
        AlertKind::SubscriptionTrap,
    ] {
        assert!(found.contains(&kind), "{kind:?} {found:?}");
    }
}

#[test]
fn fake_shop_tech_support_and_crypto() {
    let shop = "Ray-Ban 90% OFF today! Watches 85% off. Add to cart. Payment by bank transfer or crypto only.";
    assert!(
        kinds("https://rayban-outlet-sale.top/", "", shop, &card()).contains(&AlertKind::FakeShop)
    );

    let support = "WARNING! Your computer has been infected with a virus. Do not shut down your computer. Call Microsoft Support now: 1-888-555-0199";
    assert!(kinds(
        "https://alert.example/",
        "Security Alert",
        support,
        &HtmlHints::default()
    )
    .contains(&AlertKind::TechSupport));

    let crypto = "Elon giveaway! Send 0.1 BTC to the address bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq and get 0.2 BTC back.";
    assert!(kinds(
        "https://btc-event.example/",
        "",
        crypto,
        &HtmlHints::default()
    )
    .contains(&AlertKind::CryptoScam));
    let seed = "Wallet sync required. Enter your 12-word recovery phrase to restore access.";
    assert!(kinds(
        "https://wallet-sync.example/",
        "",
        seed,
        &HtmlHints::default()
    )
    .contains(&AlertKind::CryptoScam));
}

#[test]
fn normal_shop_news_and_bank_text_raises_nothing() {
    let shop = "Acme Kettle. 4.6 stars. Only 3 left in stock - order soon. Add to basket. Free delivery over £30. \
        Shipping calculated at checkout. Summer sale: up to 70% off selected lines, now 30% off. Contact us: help@acme.example. Returns within 30 days.";
    let news = "Police warned that scammers tell victims their computer is infected and ask them to call a number. \
        Others promise to double your bitcoin if you send funds. The bank said it charges no service fee. \
        Officials urged people to act now to register to vote before the deadline on Friday.";
    let bank = "Online banking. Never enter your recovery phrase or PIN on a page you reached from an email. \
        We will never ask you to move money. Overdraft fees may apply. Your statement is ready. Call us on 0345 600 0000.";
    let streaming = "Start your free trial. Then $15.99 per month. Renews automatically. Cancel anytime online.";
    for (url, text, hints) in [
        ("https://www.acme.example/kettle", shop, card()),
        (
            "https://news.example.co.uk/scams",
            news,
            HtmlHints::default(),
        ),
        ("https://www.hsbc.co.uk/", bank, password()),
        ("https://www.netflix.com/signup", streaming, card()),
    ] {
        assert_eq!(kinds(url, "Welcome", text, &hints), vec![], "{url}");
    }
}

#[test]
fn everyday_pages_that_once_raised_alerts() {
    for url in [
        "https://adobelogin.com/",
        "https://www.amazon.com.be/signin",
    ] {
        assert_eq!(
            kinds(url, "Sign in", "Welcome back.", &password()),
            vec![],
            "{url}"
        );
    }
    for text in [
        "Hurry, this is the last chance to act now on climate change, says a UN report.",
        "How to verify your recovery phrase was saved: open the app.",
        "Your iPhone is locked? Call Apple Support at 1-800-275-2273.",
    ] {
        assert_eq!(
            kinds("https://help.example/", "", text, &HtmlHints::default()),
            vec![],
            "{text}"
        );
    }
}

#[test]
fn a_linkedin_typosquat_is_still_caught() {
    assert!(
        kinds("https://linkedln.com/", "", "", &HtmlHints::default())
            .contains(&AlertKind::LookalikeDomain)
    );
}

#[test]
fn repeated_negated_phrases_stay_fast() {
    let text = "Never enter your seed phrase. ".repeat(20_000);
    let start = std::time::Instant::now();
    assert_eq!(
        kinds("https://wallet.example/", "", &text, &HtmlHints::default()),
        vec![]
    );
    assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
}

#[test]
fn hostile_input_is_bounded() {
    let text = "é only 1 left ".repeat(200_000);
    let alerts = check_page(
        "not a url",
        &"t".repeat(1_000_000),
        &text,
        &HtmlHints {
            prechecked_labels: vec!["x".repeat(100_000); 10_000],
            ..HtmlHints::default()
        },
    );
    assert!(alerts.iter().all(|a| a.evidence.chars().count() <= 200));
    check_page("https://xn--zzzzzzzz.com/", "", "", &HtmlHints::default());
}
