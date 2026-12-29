//! Spotting passwords, payment details and personal data. These are guesses that lean
//! towards asking: a needless question costs a click, a missed one costs more.

use super::ElementKind;

/// The words of a label or field name: `cardNumber` and `card_number` both give
/// `" card number "`.
pub(crate) fn spaced(s: &str) -> String {
    let mut out = String::from(" ");
    let mut lower_before = false;
    for c in s.chars() {
        if c.is_alphanumeric() {
            if c.is_uppercase() && lower_before {
                out.push(' ');
            }
            lower_before = c.is_lowercase();
            out.extend(c.to_lowercase());
        } else {
            lower_before = false;
            if !out.ends_with(' ') {
                out.push(' ');
            }
        }
    }
    if !out.ends_with(' ') {
        out.push(' ');
    }
    out
}

/// Whether any of `phrases` appears as whole words in text made by [`spaced`].
pub(crate) fn mentions(spaced: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|p| spaced.contains(&format!(" {p} ")))
}

const PASSWORD: &[&str] = &[
    "password",
    "passwd",
    "pwd",
    "passcode",
    "passphrase",
    "pass word",
    "pin",
    "otp",
    "one time code",
    "verification code",
    "secret",
    "recovery phrase",
    "seed phrase",
    "private key",
    "passwort",
    "kennwort",
    "mot de passe",
    "contraseña",
    "senha",
    "wachtwoord",
    "пароль",
];

/// Scripts without spaces between words.
const PASSWORD_ANYWHERE: &[&str] = &["密码", "密碼", "パスワード", "비밀번호"];

const PAYMENT: &[&str] = &[
    "card number",
    "cardnumber",
    "cardnum",
    "card no",
    "credit card",
    "debit card",
    "cc number",
    "cc num",
    "ccnumber",
    "ccnum",
    "cvv",
    "cvc",
    "csc",
    "cvv2",
    "security code",
    "card code",
    "expiry",
    "expiration",
    "exp date",
    "iban",
    "sort code",
    "routing number",
    "account number",
];

/// A field that must never be filled in by the assistant.
pub(crate) fn secret_field(autocomplete: &str, name: &str, label: &str) -> Option<ElementKind> {
    let words = format!("{}{}", spaced(name), spaced(label));
    if autocomplete.contains("password")
        || autocomplete.contains("one-time-code")
        || mentions(&words, PASSWORD)
        || PASSWORD_ANYWHERE.iter().any(|p| words.contains(p))
    {
        Some(ElementKind::PasswordField)
    } else if autocomplete
        .split_whitespace()
        .any(|a| a.starts_with("cc-"))
        || mentions(&words, PAYMENT)
    {
        Some(ElementKind::CardField)
    } else {
        None
    }
}

/// Whether a field is one that asks who or where the person is.
pub(crate) fn personal_field(
    input_type: &str,
    autocomplete: &str,
    name: &str,
    label: &str,
) -> bool {
    const AUTOCOMPLETE: &[&str] = &[
        "name",
        "email",
        "tel",
        "address",
        "street",
        "postal",
        "bday",
        "username",
        "organization",
        "sex",
        "country",
    ];
    const WORDS: &[&str] = &[
        "email",
        "e mail",
        "mail address",
        "phone",
        "telephone",
        "mobile",
        "name",
        "first name",
        "firstname",
        "last name",
        "lastname",
        "surname",
        "fullname",
        "username",
        "user name",
        "address",
        "street",
        "city",
        "postcode",
        "post code",
        "zip",
        "zipcode",
        "birth",
        "birthday",
        "dob",
        "ssn",
        "social security",
        "national insurance",
        "passport",
        "licence number",
        "license number",
        "login",
    ];
    let words = format!("{}{}", spaced(name), spaced(label));
    matches!(input_type, "email" | "tel")
        || AUTOCOMPLETE.iter().any(|a| autocomplete.contains(a))
        || mentions(&words, WORDS)
}

/// Whether text holds what looks like a payment card number.
pub(crate) fn has_card_number(text: &str) -> bool {
    digit_runs(text).iter().any(|digits| {
        (13..=19).contains(&digits.len()) && {
            let sum: u32 = digits
                .iter()
                .rev()
                .enumerate()
                .map(|(i, &d)| {
                    let d = if i % 2 == 1 { d * 2 } else { d };
                    if d > 9 {
                        d - 9
                    } else {
                        d
                    }
                })
                .sum();
            sum.is_multiple_of(10)
        }
    })
}

/// Digits written together, allowing the separators used in phone and card numbers.
fn digit_runs(text: &str) -> Vec<Vec<u32>> {
    let mut runs = vec![Vec::new()];
    for c in text.chars() {
        // Digits of other scripts count too.
        if let Some(d) = digit_value(c) {
            if let Some(run) = runs.last_mut() {
                run.push(d);
            }
        } else if !" -().+/\u{a0}".contains(c) {
            runs.push(Vec::new());
        }
    }
    runs
}

fn digit_value(c: char) -> Option<u32> {
    match c {
        '0'..='9' => c.to_digit(10),
        '٠'..='٩' => Some(u32::from(c) - u32::from('٠')),
        '۰'..='۹' => Some(u32::from(c) - u32::from('۰')),
        '０'..='９' => Some(u32::from(c) - u32::from('０')),
        _ => None,
    }
}

/// What in `text` looks personal, in plain words, or `None`.
pub(crate) fn personal(text: &str) -> Option<&'static str> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let email = words.iter().any(|w| {
        w.split_once('@')
            .is_some_and(|(user, host)| !user.is_empty() && host.contains('.'))
    });
    if email {
        return Some("an email address");
    }
    if digit_runs(text).iter().any(|r| r.len() >= 7) {
        return Some("a long number, such as a phone or account number");
    }
    let said = spaced(text);
    if mentions(
        &said,
        &[
            "my name",
            "my address",
            "my phone",
            "my email",
            "my birthday",
            "my password",
            "password",
            "i live",
            "i am called",
            "born on",
            "date of birth",
        ],
    ) {
        return Some("details about you");
    }
    // "12 Baker Street".
    let parts: Vec<&str> = said.split_whitespace().collect();
    let street = parts.iter().enumerate().any(|(i, w)| {
        w.chars().any(|c| c.is_ascii_digit())
            && parts.iter().skip(i + 1).take(4).any(|s| {
                [
                    "street",
                    "st",
                    "road",
                    "rd",
                    "avenue",
                    "ave",
                    "lane",
                    "drive",
                    "close",
                    "court",
                    "boulevard",
                    "blvd",
                    "terrace",
                    "crescent",
                ]
                .contains(s)
            })
    });
    if street
        || words
            .windows(2)
            .any(|pair| is_uk_postcode(pair[0], pair[1]))
    {
        return Some("a postal address");
    }
    let iban = words.iter().any(|w| {
        let w: Vec<char> = w.chars().collect();
        w.len() >= 15
            && w[..2].iter().all(char::is_ascii_uppercase)
            && w[2..4].iter().all(char::is_ascii_digit)
            && w[4..].iter().all(char::is_ascii_alphanumeric)
    });
    if iban {
        return Some("a bank account number");
    }
    let key = words.iter().any(|w| {
        w.len() >= 20
            && !w.contains("://")
            && w.chars().any(|c| c.is_ascii_digit())
            && w.chars().any(|c| c.is_ascii_alphabetic())
            && w.chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_+=/.".contains(c))
    });
    if key {
        return Some("what looks like a secret key or code");
    }
    None
}

fn is_uk_postcode(out: &str, inward: &str) -> bool {
    let out: Vec<char> = out.chars().collect();
    let inward: Vec<char> = inward.trim_end_matches([',', '.']).chars().collect();
    (2..=4).contains(&out.len())
        && out[0].is_ascii_uppercase()
        && out.iter().any(char::is_ascii_digit)
        && inward.len() == 3
        && inward[0].is_ascii_digit()
        && inward[1..].iter().all(char::is_ascii_uppercase)
}
