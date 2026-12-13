// The frame, the router, the status line and the badges. The frame itself is
// app.js: it owns the shell, so the pages reach it through these names only,
// and app.js never imports a page at load time.
export { flash, go, readAgain, setBadge, setStatus } from "../app.js";
