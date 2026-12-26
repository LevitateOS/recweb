//! Every file of the page, compiled into the binary. The paths are what the
//! browser asks for, from `/`. The kit and Recipe's pages are recmcp's, at the
//! same addresses as if they were here.

/// One served file.
#[derive(Clone, Copy)]
pub struct Asset {
    pub path: &'static str,
    pub content_type: &'static str,
    pub bytes: &'static [u8],
}

/// The page itself.
pub const INDEX: &str = "/index.html";

const HTML: &str = "text/html; charset=utf-8";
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
    asset!("/index.html", HTML, include_bytes!("../../web/index.html")),
    asset!("/app.js", JS, include_bytes!("../../web/app.js")),
    asset!("/server.css", CSS, include_bytes!("../../web/server.css")),
    asset!("/api.js", JS, include_bytes!("../../web/api.js")),
    asset!(
        "/kit/frame.js",
        JS,
        include_bytes!("../../web/kit/frame.js")
    ),
    asset!(
        "/kit/shell.js",
        JS,
        include_bytes!("../../web/kit/shell.js")
    ),
    asset!(
        "/kit/release.js",
        JS,
        include_bytes!("../../web/kit/release.js")
    ),
    asset!(
        "/kit/roots.js",
        JS,
        include_bytes!("../../web/kit/roots.js")
    ),
    asset!(
        "/pages/roots.js",
        JS,
        include_bytes!("../../web/pages/roots.js")
    ),
    asset!(
        "/pages/updater.js",
        JS,
        include_bytes!("../../web/pages/updater.js")
    ),
    asset!(
        "/pages/overview.js",
        JS,
        include_bytes!("../../web/pages/overview.js")
    ),
    asset!(
        "/pages/services.js",
        JS,
        include_bytes!("../../web/pages/services.js")
    ),
    asset!(
        "/pages/logs.js",
        JS,
        include_bytes!("../../web/pages/logs.js")
    ),
    asset!(
        "/pages/disks.js",
        JS,
        include_bytes!("../../web/pages/disks.js")
    ),
    asset!(
        "/pages/network.js",
        JS,
        include_bytes!("../../web/pages/network.js")
    ),
    asset!(
        "/pages/firewall.js",
        JS,
        include_bytes!("../../web/pages/firewall.js")
    ),
    asset!(
        "/pages/terminal.js",
        JS,
        include_bytes!("../../web/pages/terminal.js")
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

/// The file a browser asked for, by the path it asked for.
pub fn find(path: &str) -> Option<Asset> {
    ASSETS
        .iter()
        .find(|asset| asset.path == path)
        .copied()
        .or_else(|| {
            let (path, bytes) = recmcp::web::SHARED.iter().find(|file| file.0 == path)?;
            Some(Asset {
                path,
                content_type: if path.ends_with(".css") { CSS } else { JS },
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
