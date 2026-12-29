//! A small, hand-written map from host suffixes to the companies behind them.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Category {
    #[default]
    Advertising,
    Analytics,
    SocialTracking,
    ContentDelivery,
    Payments,
    SignIn,
    Media,
}

impl Category {
    pub fn is_tracking(self) -> bool {
        matches!(
            self,
            Category::Advertising | Category::Analytics | Category::SocialTracking
        )
    }

    pub fn words(self) -> &'static str {
        match self {
            Category::Advertising => "advertising",
            Category::Analytics => "analytics",
            Category::SocialTracking => "social tracking",
            Category::ContentDelivery => "content delivery",
            Category::Payments => "payments",
            Category::SignIn => "sign-in",
            Category::Media => "embedded media",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Company {
    pub name: &'static str,
    pub category: Category,
}

use Category::{
    Advertising as Ad, Analytics as An, ContentDelivery as Cd, Media as Md, Payments as Pay,
    SignIn as Id, SocialTracking as So,
};

/// (host suffix, company, category). The longest matching suffix wins.
const KNOWN: &[(&str, &str, Category)] = &[
    ("doubleclick.net", "Google", Ad),
    ("googlesyndication.com", "Google", Ad),
    ("googleadservices.com", "Google", Ad),
    ("googletagservices.com", "Google", Ad),
    ("2mdn.net", "Google", Ad),
    ("adservice.google.com", "Google", Ad),
    ("google-analytics.com", "Google", An),
    ("googletagmanager.com", "Google", An),
    ("app-measurement.com", "Google", An),
    ("fonts.googleapis.com", "Google", Cd),
    ("ajax.googleapis.com", "Google", Cd),
    ("gstatic.com", "Google", Cd),
    ("googleusercontent.com", "Google", Cd),
    ("youtube.com", "Google", Md),
    ("youtube-nocookie.com", "Google", Md),
    ("ytimg.com", "Google", Md),
    ("accounts.google.com", "Google", Id),
    ("connect.facebook.net", "Meta", So),
    ("facebook.com", "Meta", So),
    ("instagram.com", "Meta", So),
    ("fbcdn.net", "Meta", Cd),
    ("ads-twitter.com", "X", Ad),
    ("analytics.twitter.com", "X", An),
    ("platform.twitter.com", "X", So),
    ("twimg.com", "X", Cd),
    ("px.ads.linkedin.com", "LinkedIn (Microsoft)", Ad),
    ("snap.licdn.com", "LinkedIn (Microsoft)", So),
    ("bat.bing.com", "Microsoft", Ad),
    ("clarity.ms", "Microsoft", An),
    ("login.microsoftonline.com", "Microsoft", Id),
    ("analytics.tiktok.com", "TikTok (ByteDance)", So),
    ("tr.snapchat.com", "Snap", So),
    ("sc-static.net", "Snap", So),
    ("ct.pinterest.com", "Pinterest", So),
    ("mc.yandex.ru", "Yandex", An),
    ("amazon-adsystem.com", "Amazon", Ad),
    ("cloudfront.net", "Amazon", Cd),
    ("amazonaws.com", "Amazon", Cd),
    ("adnxs.com", "Microsoft Advertising (Xandr)", Ad),
    ("adsrvr.org", "The Trade Desk", Ad),
    ("criteo.com", "Criteo", Ad),
    ("criteo.net", "Criteo", Ad),
    ("taboola.com", "Taboola", Ad),
    ("outbrain.com", "Outbrain", Ad),
    ("pubmatic.com", "PubMatic", Ad),
    ("rubiconproject.com", "Magnite", Ad),
    ("openx.net", "OpenX", Ad),
    ("casalemedia.com", "Index Exchange", Ad),
    ("indexww.com", "Index Exchange", Ad),
    ("smartadserver.com", "Equativ", Ad),
    ("adform.net", "Adform", Ad),
    ("mgid.com", "MGID", Ad),
    ("revcontent.com", "RevContent", Ad),
    ("demdex.net", "Adobe", An),
    ("omtrdc.net", "Adobe", An),
    ("everesttech.net", "Adobe", Ad),
    ("bluekai.com", "Oracle", Ad),
    ("moatads.com", "Oracle", Ad),
    ("rlcdn.com", "LiveRamp", Ad),
    ("scorecardresearch.com", "Comscore", An),
    ("quantserve.com", "Quantcast", An),
    ("hotjar.com", "Hotjar", An),
    ("mixpanel.com", "Mixpanel", An),
    ("mxpnl.com", "Mixpanel", An),
    ("segment.io", "Twilio Segment", An),
    ("segment.com", "Twilio Segment", An),
    ("fullstory.com", "FullStory", An),
    ("mouseflow.com", "Mouseflow", An),
    ("crazyegg.com", "Crazy Egg", An),
    ("chartbeat.com", "Chartbeat", An),
    ("chartbeat.net", "Chartbeat", An),
    ("nr-data.net", "New Relic", An),
    ("cloudflareinsights.com", "Cloudflare", An),
    ("cloudflare.com", "Cloudflare", Cd),
    ("jsdelivr.net", "jsDelivr", Cd),
    ("unpkg.com", "unpkg", Cd),
    ("akamaihd.net", "Akamai", Cd),
    ("akamaized.net", "Akamai", Cd),
    ("fastly.net", "Fastly", Cd),
    ("jquery.com", "jQuery", Cd),
    ("bootstrapcdn.com", "BootstrapCDN", Cd),
    ("stripe.com", "Stripe", Pay),
    ("stripe.network", "Stripe", Pay),
    ("paypal.com", "PayPal", Pay),
    ("paypalobjects.com", "PayPal", Pay),
    ("adyen.com", "Adyen", Pay),
    ("braintreegateway.com", "PayPal", Pay),
    ("appleid.apple.com", "Apple", Id),
    ("auth0.com", "Okta", Id),
    ("okta.com", "Okta", Id),
    ("vimeo.com", "Vimeo", Md),
    ("vimeocdn.com", "Vimeo", Md),
];

pub fn company_of(host: &str) -> Option<Company> {
    let mut suffix = host;
    loop {
        if let Some(&(_, name, category)) = KNOWN.iter().find(|(known, ..)| *known == suffix) {
            return Some(Company { name, category });
        }
        suffix = suffix.split_once('.')?.1;
    }
}
