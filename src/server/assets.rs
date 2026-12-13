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

macro_rules! asset {
    ($path:literal, $kind:expr, $file:literal) => {
        Asset {
            path: $path,
            content_type: $kind,
            bytes: include_bytes!(concat!("../../web/", $file)),
        }
    };
}

pub static ASSETS: &[Asset] = &[
    asset!("/index.html", HTML, "index.html"),
    asset!("/style.css", CSS, "style.css"),
    asset!("/app.js", JS, "app.js"),
    asset!("/api.js", JS, "api.js"),
    asset!("/kit/dom.js", JS, "kit/dom.js"),
    asset!("/kit/frame.js", JS, "kit/frame.js"),
    asset!("/kit/panel.js", JS, "kit/panel.js"),
    asset!("/kit/table.js", JS, "kit/table.js"),
    asset!("/kit/steps.js", JS, "kit/steps.js"),
    asset!("/kit/before.js", JS, "kit/before.js"),
    asset!("/kit/run.js", JS, "kit/run.js"),
    asset!("/kit/release.js", JS, "kit/release.js"),
    asset!("/kit/words.js", JS, "kit/words.js"),
    asset!("/pages/browse.js", JS, "pages/browse.js"),
    asset!("/pages/installed.js", JS, "pages/installed.js"),
    asset!("/pages/program.js", JS, "pages/program.js"),
    asset!("/pages/sources.js", JS, "pages/sources.js"),
    asset!("/pages/storage.js", JS, "pages/storage.js"),
    asset!("/pages/run.js", JS, "pages/run.js"),
    asset!("/pages/roots.js", JS, "pages/roots.js"),
    asset!("/pages/updater.js", JS, "pages/updater.js"),
    asset!("/pages/overview.js", JS, "pages/overview.js"),
    asset!("/pages/services.js", JS, "pages/services.js"),
    asset!("/pages/logs.js", JS, "pages/logs.js"),
    asset!("/pages/disks.js", JS, "pages/disks.js"),
    asset!("/pages/network.js", JS, "pages/network.js"),
    asset!("/pages/terminal.js", JS, "pages/terminal.js"),
    asset!("/vendor/xterm.mjs", JS, "vendor/xterm.mjs"),
    asset!("/vendor/xterm.css", CSS, "vendor/xterm.css"),
    asset!("/vendor/addon-fit.mjs", JS, "vendor/addon-fit.mjs"),
    asset!("/fonts/noto-sans.woff2", WOFF2, "fonts/noto-sans.woff2"),
    asset!(
        "/fonts/noto-sans-mono.woff2",
        WOFF2,
        "fonts/noto-sans-mono.woff2"
    ),
    asset!("/vendor/LICENSE-xterm", TEXT, "vendor/LICENSE-xterm"),
    asset!("/vendor/LICENSE-addon-fit", TEXT, "vendor/LICENSE-addon-fit"),
    asset!("/fonts/OFL.txt", TEXT, "fonts/OFL.txt"),
];

/// The file a browser asked for, by the path it asked for.
pub fn find(path: &str) -> Option<&'static Asset> {
    ASSETS.iter().find(|asset| asset.path == path)
}
