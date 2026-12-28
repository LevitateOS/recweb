//! Every static file of the console, compiled into the binary. The paths are
//! what the browser asks for, from `/`. `/style.css` is reused directly from
//! `recmcp::web::SHARED` so recweb keeps identical design tokens with Recipe.

/// One served file.
#[derive(Clone, Copy)]
pub struct Asset {
    pub path: &'static str,
    pub content_type: &'static str,
    pub bytes: &'static [u8],
}

const CSS: &str = "text/css; charset=utf-8";
const JS: &str = "text/javascript; charset=utf-8";
const WOFF2: &str = "font/woff2";
const TEXT: &str = "text/plain; charset=utf-8";

/// The builder finds the embedded files by reading this source, so each
/// `include_bytes!` names its file as one plain string, on one line.
macro_rules! asset {
    ($path:literal, $kind:expr, $bytes:expr) => {
        Asset {
            path: $path,
            content_type: $kind,
            bytes: $bytes,
        }
    };
}

pub static ASSETS: &[Asset] = &[
    asset!("/server.css", CSS, include_bytes!("../../web/server.css")),
    asset!("/recweb.js", JS, include_bytes!("../../web/recweb.js")),
    asset!("/terminal.js", JS, include_bytes!("../../web/terminal.js")),
    asset!(
        "/vendor/htmx.min.js",
        JS,
        include_bytes!("../../web/vendor/htmx.min.js")
    ),
    asset!(
        "/vendor/sse.min.js",
        JS,
        include_bytes!("../../web/vendor/sse.min.js")
    ),
    asset!(
        "/vendor/xterm.mjs",
        JS,
        include_bytes!("../../web/vendor/xterm.mjs")
    ),
    asset!(
        "/vendor/xterm.css",
        CSS,
        include_bytes!("../../web/vendor/xterm.css")
    ),
    asset!(
        "/vendor/addon-fit.mjs",
        JS,
        include_bytes!("../../web/vendor/addon-fit.mjs")
    ),
    asset!(
        "/fonts/noto-sans.woff2",
        WOFF2,
        include_bytes!("../../web/fonts/noto-sans.woff2")
    ),
    asset!(
        "/fonts/noto-sans-mono.woff2",
        WOFF2,
        include_bytes!("../../web/fonts/noto-sans-mono.woff2")
    ),
    asset!(
        "/vendor/LICENSE-htmx",
        TEXT,
        include_bytes!("../../web/vendor/LICENSE-htmx")
    ),
    asset!(
        "/vendor/LICENSE-htmx-ext-sse",
        TEXT,
        include_bytes!("../../web/vendor/LICENSE-htmx-ext-sse")
    ),
    asset!(
        "/vendor/LICENSE-xterm",
        TEXT,
        include_bytes!("../../web/vendor/LICENSE-xterm")
    ),
    asset!(
        "/vendor/LICENSE-addon-fit",
        TEXT,
        include_bytes!("../../web/vendor/LICENSE-addon-fit")
    ),
    asset!(
        "/fonts/OFL.txt",
        TEXT,
        include_bytes!("../../web/fonts/OFL.txt")
    ),
];

/// The static asset a browser asked for, by path.
pub fn find(path: &str) -> Option<Asset> {
    ASSETS
        .iter()
        .find(|asset| asset.path == path)
        .copied()
        .or_else(|| {
            if path != "/style.css" {
                return None;
            }
            let (path, bytes) = recmcp::web::SHARED.iter().find(|file| file.0 == "/style.css")?;
            Some(Asset {
                path,
                content_type: CSS,
                bytes,
            })
        })
}

/// Content-based ETag for an embedded asset (FNV-1a 64-bit, quoted).
pub fn etag(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("\"{h:016x}\"")
}
