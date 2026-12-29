//! Add-on styles. A style sheet can make a page load things from anywhere, which would let an
//! add-on send what it read to someone. So instead of looking for the bad parts, only known
//! harmless functions and rules are let through, and anything that could confuse that check
//! (backslash escapes, unfinished comments or strings) refuses the whole sheet.

const MAX_CSS: usize = 64 * 1024;

const AT_RULES: &[&str] = &[
    "media",
    "supports",
    "keyframes",
    "-webkit-keyframes",
    "container",
    "layer",
];

/// Functions that cannot load anything. `url`, `image`, `image-set` and `src` must never be
/// added.
const FUNCTIONS: &[&str] = &[
    "attr",
    "blur",
    "brightness",
    "calc",
    "circle",
    "clamp",
    "color",
    "color-mix",
    "conic-gradient",
    "contrast",
    "counter",
    "counters",
    "cubic-bezier",
    "dir",
    "drop-shadow",
    "ellipse",
    "env",
    "fit-content",
    "grayscale",
    "has",
    "host",
    "hsl",
    "hsla",
    "hue-rotate",
    "hwb",
    "inset",
    "invert",
    "is",
    "lab",
    "lang",
    "lch",
    "linear-gradient",
    "matrix",
    "matrix3d",
    "max",
    "min",
    "minmax",
    "not",
    "nth-child",
    "nth-last-child",
    "nth-last-of-type",
    "nth-of-type",
    "oklab",
    "oklch",
    "opacity",
    "perspective",
    "polygon",
    "radial-gradient",
    "repeat",
    "repeating-conic-gradient",
    "repeating-linear-gradient",
    "repeating-radial-gradient",
    "rgb",
    "rgba",
    "rotate",
    "rotate3d",
    "rotatex",
    "rotatey",
    "rotatez",
    "saturate",
    "scale",
    "scale3d",
    "scalex",
    "scaley",
    "sepia",
    "skew",
    "skewx",
    "skewy",
    "steps",
    "translate",
    "translate3d",
    "translatex",
    "translatey",
    "translatez",
    "var",
    "where",
];

/// The style sheet unchanged if it is harmless, otherwise why not.
pub(crate) fn check(css: &str) -> Result<&str, &'static str> {
    if css.len() > MAX_CSS {
        return Err("it is too long");
    }
    let bytes = css.as_bytes();
    if bytes.iter().any(|&b| b == b'\\' || b == b'<') {
        return Err("it uses a backslash or an angle bracket");
    }
    if bytes
        .iter()
        .any(|&b| (b < 0x20 && !b"\t\n\r\x0c".contains(&b)) || b == 0x7f)
    {
        return Err("it has control characters");
    }
    let is_name = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
    let mut i = 0;
    while i < bytes.len() {
        let byte = bytes[i];
        if byte == b'/' && bytes.get(i + 1) == Some(&b'*') {
            let end = css[i + 2..].find("*/").ok_or("a comment is not finished")?;
            i += end + 4;
        } else if byte == b'"' || byte == b'\'' {
            // A line break ends a string early in a browser, so it must not happen here.
            let end = bytes[i + 1..]
                .iter()
                .position(|&b| b == byte || b"\n\r\x0c".contains(&b))
                .ok_or("a quotation is not finished")?;
            if bytes[i + 1 + end] != byte {
                return Err("a quotation is not finished");
            }
            i += end + 2;
        } else if !byte.is_ascii() {
            return Err("it has unusual characters outside quotation marks");
        } else if byte == b'@' || is_name(byte) {
            let start = if byte == b'@' { i + 1 } else { i };
            let length = bytes[start..].iter().take_while(|&&b| is_name(b)).count();
            let name = css[start..start + length].to_ascii_lowercase();
            i = start + length;
            if byte == b'@' {
                if !AT_RULES.contains(&name.as_str()) {
                    return Err("it uses an @ rule that is not allowed");
                }
            } else if bytes.get(i) == Some(&b'(') && !FUNCTIONS.contains(&name.as_str()) {
                return Err("it uses a function that is not allowed, such as url()");
            }
        } else {
            i += 1;
        }
    }
    Ok(css)
}
