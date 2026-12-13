// The frame, the router, the status line and the badges. The frame itself is
// app.js: it owns the shell, so the pages reach it through these names only,
// and app.js never imports a page at load time.
export { adminIsOn, flash, go, readAgain, setBadge, setRail, setStatus } from "../app.js";
