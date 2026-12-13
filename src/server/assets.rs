//! Every file of the page, compiled into the binary. The paths are what the
//! browser asks for, from `/`.

/// One served file.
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
    asset!("/style.css", CSS, include_bytes!("../../web/style.css")),
    asset!("/app.js", JS, include_bytes!("../../web/app.js")),
    asset!("/api.js", JS, include_bytes!("../../web/api.js")),
    asset!("/kit/dom.js", JS, include_bytes!("../../web/kit/dom.js")),
    asset!(
        "/kit/frame.js",
        JS,
        include_bytes!("../../web/kit/frame.js")
    ),
    asset!(
        "/kit/panel.js",
        JS,
        include_bytes!("../../web/kit/panel.js")
    ),
    asset!(
        "/kit/table.js",
        JS,
        include_bytes!("../../web/kit/table.js")
    ),
    asset!(
        "/kit/steps.js",
        JS,
        include_bytes!("../../web/kit/steps.js")
    ),
    asset!(
        "/kit/before.js",
        JS,
        include_bytes!("../../web/kit/before.js")
    ),
    asset!("/kit/run.js", JS, include_bytes!("../../web/kit/run.js")),
    asset!(
        "/kit/release.js",
        JS,
        include_bytes!("../../web/kit/release.js")
    ),
    asset!(
        "/kit/words.js",
        JS,
        include_bytes!("../../web/kit/words.js")
    ),
    asset!(
        "/pages/browse.js",
        JS,
        include_bytes!("../../web/pages/browse.js")
    ),
    asset!(
        "/pages/installed.js",
        JS,
        include_bytes!("../../web/pages/installed.js")
    ),
    asset!(
        "/pages/program.js",
        JS,
        include_bytes!("../../web/pages/program.js")
    ),
    asset!(
        "/pages/sources.js",
        JS,
        include_bytes!("../../web/pages/sources.js")
    ),
    asset!(
        "/pages/storage.js",
        JS,
        include_bytes!("../../web/pages/storage.js")
    ),
    asset!(
        "/pages/run.js",
        JS,
        include_bytes!("../../web/pages/run.js")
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
pub fn find(path: &str) -> Option<&'static Asset> {
    ASSETS.iter().find(|asset| asset.path == path)
}
