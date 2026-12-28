// Minimal local helper for capabilities HTML/HTMX cannot express alone:
// look toggle (localStorage), clipboard copy, logs file download, modal
// Escape/focus, heading focus on nav, offline retry, and lazy xterm.js mount.

const LOOK_KEY = "recweb.look";
let termMod = null;
let offlineTimer = 0;
let offlineSince = 0;

function readLook() {
  try {
    const saved = localStorage.getItem(LOOK_KEY);
    if (saved === "light" || saved === "dark") return saved;
  } catch {
    // Private windows may refuse localStorage.
  }
  return "dark";
}

function applyLook(mode) {
  const root = document.getElementById("rw-root");
  if (!root) return;
  const look = root.dataset.look || "emberos";
  root.className = `rw rel ${look} ${mode}`;
  document.documentElement.style.colorScheme = mode;
  document.documentElement.style.background = getComputedStyle(root).getPropertyValue("--surface");
  const btn = document.getElementById("look-btn");
  if (btn) btn.textContent = mode === "light" ? "Dark look" : "Light look";
}

function toggleLook() {
  const next = readLook() === "light" ? "dark" : "light";
  try {
    localStorage.setItem(LOOK_KEY, next);
  } catch {
    // Applies for this tab even if storage is blocked.
  }
  applyLook(next);
}

async function copyText(text) {
  if (navigator.clipboard && navigator.clipboard.writeText) {
    try {
      await navigator.clipboard.writeText(text);
      return;
    } catch {
      // Fallback below.
    }
  }
  const prev = document.activeElement;
  const area = document.createElement("textarea");
  area.style.position = "fixed";
  area.style.left = "-2000px";
  area.style.top = "0";
  area.setAttribute("aria-hidden", "true");
  area.value = text;
  document.body.append(area);
  area.select();
  try {
    if (!document.execCommand("copy")) throw new Error("copy refused");
  } finally {
    area.remove();
    if (prev && prev.focus) prev.focus({ preventScroll: true });
  }
}

function textFromElement(selector) {
  const node = document.querySelector(selector);
  if (!node) return "";
  const lines = node.querySelectorAll(".ln");
  if (lines.length) return Array.from(lines, (el) => el.textContent || "").join("\n");
  return node.textContent || "";
}

function closeVeil() {
  const veil = document.getElementById("veil");
  if (!veil) return;
  veil.replaceChildren();
  veil.style.top = "";
  document.documentElement.style.overflow = "";
  setBehindInert(false);
}

function setBehindInert(inert) {
  const root = document.getElementById("rw-root");
  if (!root) return;
  for (const child of root.children) {
    if (child.id === "veil" || child.id === "offline-banner" || child.id === "poll-hook") continue;
    child.inert = inert;
  }
}

function syncVeilState() {
  const veil = document.getElementById("veil");
  if (!veil) return;
  if (veil.children.length > 0) {
    veil.style.top = `${window.scrollY || 0}px`;
    document.documentElement.style.overflow = "hidden";
    setBehindInert(true);
    const focusable = veil.querySelector("input, button, select, textarea, [tabindex]");
    if (focusable) focusable.focus({ preventScroll: true });
  } else {
    veil.style.top = "";
    document.documentElement.style.overflow = "";
    setBehindInert(false);
  }
}

function syncTerminal() {
  const box = document.querySelector("#slot [data-terminal-box]");
  if (box) {
    if (!termMod) {
      import("/terminal.js").then((mod) => {
        termMod = mod;
        if (document.querySelector("#slot [data-terminal-box]")) mod.mount();
      }).catch(() => {});
    } else {
      termMod.mount();
    }
  } else if (termMod) {
    termMod.unmount();
  }
}

function showOffline() {
  const banner = document.getElementById("offline-banner");
  if (!banner || !banner.hidden) return;
  banner.hidden = false;
  offlineSince = Date.now();
  const longEl = document.getElementById("offline-long");
  offlineTimer = window.setInterval(async () => {
    if (longEl && Date.now() - offlineSince > 5 * 60 * 1000) longEl.hidden = false;
    try {
      const res = await fetch("/ui/ping", {
        credentials: "same-origin",
        cache: "no-store",
        headers: { "X-Recweb-Auto": "1" },
      });
      if (res.ok || res.status === 401) {
        window.clearInterval(offlineTimer);
        offlineTimer = 0;
        banner.hidden = true;
        if (longEl) longEl.hidden = true;
        if (res.status === 401) window.location.assign("/sign-in");
      }
    } catch {
      // Keep retrying.
    }
  }, 2000);
}

// Keep output scrolled to bottom if user was already at the bottom.
function stickOutputScroll(pre) {
  if (!pre || !pre.classList.contains("out")) return;
  if (pre.scrollTop + pre.clientHeight >= pre.scrollHeight - 40) {
    pre.scrollTop = pre.scrollHeight;
  }
}

document.addEventListener("click", async (event) => {
  const lookBtn = event.target.closest("[data-toggle-look]");
  if (lookBtn) {
    toggleLook();
    return;
  }
  const copyBtn = event.target.closest("[data-copy], [data-copy-from]");
  if (copyBtn) {
    const label = copyBtn.dataset.origLabel || copyBtn.textContent || "Copy for agent";
    copyBtn.dataset.origLabel = label;
    const text = copyBtn.hasAttribute("data-copy")
      ? copyBtn.getAttribute("data-copy") || ""
      : textFromElement(copyBtn.getAttribute("data-copy-from") || "");
    try {
      await copyText(text);
      copyBtn.textContent = "Copied";
    } catch {
      copyBtn.textContent = "Could not copy";
    }
    window.setTimeout(() => {
      if (copyBtn.isConnected) copyBtn.textContent = label;
    }, 2000);
    return;
  }
  const dlBtn = event.target.closest("[data-download-from]");
  if (dlBtn) {
    const text = textFromElement(dlBtn.getAttribute("data-download-from") || "");
    const blob = new Blob([`${text}\n`], { type: "text/plain" });
    const url = URL.createObjectURL(blob);
    const link = document.createElement("a");
    link.href = url;
    link.download = dlBtn.getAttribute("data-download-name") || "recweb-logs.txt";
    document.body.append(link);
    link.click();
    link.remove();
    window.setTimeout(() => URL.revokeObjectURL(url), 10000);
    return;
  }
  if (event.target.closest("[data-close-veil]")) {
    closeVeil();
    return;
  }
  if (event.target.closest("[data-term-new]") && termMod) {
    termMod.restart();
    return;
  }
  if (event.target.closest("[data-term-close]") && termMod) {
    termMod.close();
  }
});

document.addEventListener("keydown", (event) => {
  if (event.key === "Escape") {
    const veil = document.getElementById("veil");
    if (veil && veil.children.length > 0) closeVeil();
  }
});

document.addEventListener("htmx:beforeRequest", (event) => {
  const elt = event.detail && event.detail.elt;
  if (document.hidden && elt && elt.hasAttribute && elt.hasAttribute("data-poll-visible")) {
    event.preventDefault();
  }
});

document.addEventListener("htmx:confirm", (event) => {
  if (!termMod || !termMod.isBusy()) return;
  const target = event.detail.elt;
  const nav = target && target.closest("a[href], button[hx-post='/sign-out']");
  if (!nav) return;
  const href = nav.getAttribute("href") || "";
  if (href.startsWith("#") || nav.getAttribute("target") === "_blank") return;
  const path = event.detail.path || href;
  if (path.startsWith("/terminal")) return;
  event.preventDefault();
  termMod.confirmLeave(() => event.detail.issueRequest(true));
});

document.addEventListener("htmx:afterSwap", (event) => {
  const target = event.detail && event.detail.target;
  const menu = document.getElementById("mobile-menu");
  if (menu && target && target.id === "slot") menu.open = false;
  if (target && target.id === "veil") syncVeilState();
  if (target && target.id === "slot") {
    syncTerminal();
    const h1 = target.querySelector("h1");
    if (h1 && !h1.hasAttribute("tabindex")) h1.setAttribute("tabindex", "-1");
    if (h1 && event.detail.requestConfig && event.detail.requestConfig.verb === "get") {
      h1.focus({ preventScroll: true });
    }
  }
  if (target && target.classList && target.classList.contains("out")) {
    stickOutputScroll(target);
  }
});

document.addEventListener("htmx:oobAfterSwap", (event) => {
  const target = event.detail && event.detail.target;
  if (target && target.id === "veil") syncVeilState();
});

document.addEventListener("htmx:sendError", () => {
  showOffline();
});

document.addEventListener("htmx:responseError", (event) => {
  const xhr = event.detail && event.detail.xhr;
  if (xhr && xhr.status === 401 && !window.location.pathname.startsWith("/sign-in")) {
    window.location.assign("/sign-in");
  }
});

document.addEventListener("DOMContentLoaded", () => {
  applyLook(readLook());
  syncVeilState();
  syncTerminal();
});
