//! The operations a browser may ask for: the table of docs/how-it-works.md 2.2.
//!
//! The rows' form, the checks of their arguments, Recipe's own rows and the
//! sets for recab, releases, services, logs, disks and the network (recmcp's
//! feature `system`) are recmcp's. Here is what lists them for a server.
//!
//! The helper asks two things: [`find`] for the row of a name, whose `who`
//! says which helper runs it, and [`prepare`] for what carries it out.

pub use recmcp::ops::{Prepared, Who};

use crate::wire::Failure;
use recmcp::ops::{self, Context, Op};
use recmcp::wire::By;
use recmcp::Surface;
use serde_json::Value;

/// Everything recweb can do. It refuses any name that is not in here.
pub static SURFACE: Surface = Surface {
    program: "recweb",
    version: env!("CARGO_PKG_VERSION"),
    sets: &[
        ops::recipe::OPS,
        ops::recipe::SYSTEM_SOURCES,
        ops::recab::OPS,
        ops::system::OPS,
    ],
    files: &[],
    // Where Recipe keeps the system's store and its sources. `--dev` names
    // another with RECWEB_RECIPE_STORE, as RECIPE_GUI_PACKAGE_ROOT does for
    // the apps.
    store: Some("/var/lib/recipe"),
};

/// The row of an operation, by the name the browser asked for.
pub fn find(name: &str) -> Option<&'static Op> {
    SURFACE.find(name)
}

/// Check an ask that came from a browser against the table, and work out what
/// carries it out.
pub fn prepare(name: &str, args: Value, dev: bool) -> Result<Prepared, Failure> {
    let op = find(name).ok_or_else(|| ops::unknown(name))?;
    ops::prepare(op, &args, &Context::new(&SURFACE, dev, By::Browser))
}
