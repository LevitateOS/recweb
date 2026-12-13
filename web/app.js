// The frame, the router (#/installed), signing in and administrator access.
//
// The parts are the desktop apps' frame (tools/gui/kit/frame.*): the bar with
// the server, who is signed in and whether administrator access is on; the
// rail of pages; the page; the status line. Every page is one module of
// web/pages, read when it is opened, on "Read again", when the tab comes back
// and after a run ends.

import { add, el, modal } from "./kit/dom.js";
import { button, problem } from "./kit/panel.js";
import * as api from "./api.js";

const LOOK_KEY = "recweb.look";
const DEFAULT_PATH = "/installed";

// The pages, and the design's screens they are: Browse, Installed, Program,
// Remove, Sources, Storage, Running; Roots and Updater; the server's own.
const PAGES = {
  "/browse": () => import("./pages/browse.js"),
  "/installed": () => import("./pages/installed.js"),
  "/program": () => import("./pages/program.js"),
  "/sources": () => import("./pages/sources.js"),
  "/storage": () => import("./pages/storage.js"),
  "/run": () => import("./pages/run.js"),
  "/roots": () => import("./pages/roots.js"),
  "/updater": () => import("./pages/updater.js"),
  "/overview": () => import("./pages/overview.js"),
  "/services": () => import("./pages/services.js"),
  "/logs": () => import("./pages/logs.js"),
  "/disks": () => import("./pages/disks.js"),
  "/network": () => import("./pages/network.js"),
  "/terminal": () => import("./pages/terminal.js"),
};

// The three looks come from the system, one path per shape in the design.
const LOGOS = {
  emberos: [
    {
      d: "M12 2.4C15.2 5.9 18.2 8.9 18.2 12.9C18.2 16.4 15.5 18.6 12 18.6C8.5 18.6 5.8 16.4 5.8 12.9C5.8 10.2 7.3 8.1 9.1 6.4C9.1 8.1 9.9 9.2 10.9 9.7C10.4 7.3 10.8 4.7 12 2.4ZM12 10.8C13.5 12.3 14.3 13.5 14.3 14.8C14.3 16.1 13.3 17 12 17C10.7 17 9.7 16.1 9.7 14.8C9.7 13.5 10.5 12.3 12 10.8Z",
      fill: "currentColor",
      "fill-rule": "evenodd",
    },
    { d: "M5.2 21.1H18.8", fill: "none", stroke: "currentColor", "stroke-width": "1.9", "stroke-linecap": "round" },
  ],
  levitateos: [
    {
      d: "M3.1 13.4C3.8 7.4 8.4 4.6 14.6 4.6c2.8 0 4.6-.7 6.8-2.2-.2 6.2-3.5 11.1-8.4 12.4-2.5.7-4.9.3-6.5-.8 1.9-2.5 4.2-4.2 7.4-5.7-4.1.9-7 2.7-9.3 5.4-.6.7-1.6.7-1.5-.3Z",
      fill: "currentColor",
    },
    { d: "M4.1 20.5c4.8-2.5 10.9-2.5 15.7-.2", fill: "none", stroke: "currentColor", "stroke-width": "1.9", "stroke-linecap": "round" },
  ],
  acornos: [
    {
      d: "M8.725 5.657 C7.308 3.983 7.814 1.757 9.984 1.343 L10.865 2.963 C9.712 3.294 9.644 4.145 10.551 5.133 C14.492 4.003 18.051 5.167 19.73 8.119 C20.17 8.929 19.223 9.617 18.221 10.112 C19.626 14.287 18.654 18.518 15.498 21.296 C15.127 21.818 14.523 21.888 13.96 21.737 C9.688 21.714 6.553 18.763 5.725 14.424 C4.461 14.37 3.362 14.165 3.196 12.86 C2.863 9.522 5.196 6.773 8.725 5.657 Z M5.846 11.58 C9.72 12.03 13.785 10.968 16.777 9.07 C15.256 12.107 10.367 13.925 5.846 11.58 Z M8.253 15.259 C8.64 18.061 10.593 19.79 12.928 19.952 C11.347 18.429 10.287 16.548 10.066 15.051 C9.517 15.313 8.913 15.382 8.253 15.259 Z",
      fill: "currentColor",
      "fill-rule": "evenodd",
    },
  ],
};

const state = {
  hello: null,
  signedIn: false,
  admin: false,
  busy: false,
  offline: false,
  saidOffline: false,
  root: null,
  header: null,
  menu: null,
  body: null,
  main: null,
  statusEl: null,
  said: null,
  lookButton: null,
  accessButton: null,
  whoLabel: null,
  outButton: null,
  runningButton: null,
  gate: null,
  gateUser: null,
  veil: null,
  closeVeil: null,
  railLinks: [],
  badges: new Map(),
  limitedPanels: [],
  route: null,
  params: null,
  page: null,
  seq: 0,
  runs: [],
  statusText: "",
  flashText: "",
  flashTimer: 0,
  pollTimer: 0,
  heartbeatTimer: 0,
};

// ---- words about this server ------------------------------------------------

function systemLook() {
  const hello = state.hello || {};
  const id = hello.look || (hello.os && hello.os.id) || "emberos";
  return Object.prototype.hasOwnProperty.call(LOGOS, id) ? id : "emberos";
}

function hostWords() {
  const hello = state.hello || {};
  const os = hello.os || {};
  return {
    host: hello.host || hello.hostname || "this server",
    name: os.name || "",
    version: os.version || "",
  };
}

function signedInNow() {
  return !!(state.hello && (state.hello.signed_in || state.hello.signedIn));
}

function twoRoots() {
  const roots = state.hello && state.hello.roots;
  return roots === undefined || roots === null ? true : Number(roots) !== 1;
}

// ---- the look ---------------------------------------------------------------

function mode() {
  try {
    const saved = localStorage.getItem(LOOK_KEY);
    if (saved === "light" || saved === "dark") return saved;
  } catch {
    // Private windows may say no; dark is the default.
  }
  return "dark";
}

function paintLook() {
  if (state.root) state.root.className = `rw rel ${systemLook()} ${mode()}`;
  if (state.lookButton) state.lookButton.textContent = mode() === "light" ? "Dark look" : "Light look";
}

function setMode(next) {
  try {
    localStorage.setItem(LOOK_KEY, next === "light" ? "light" : "dark");
  } catch {
    // Not remembered, but the page still changes.
  }
  paintLook();
}

// ---- the frame --------------------------------------------------------------

function logo(look) {
  const paths = LOGOS[look] || LOGOS.emberos;
  return el("svg", { viewBox: "0 0 24 24", "aria-hidden": "true" }, ...paths.map((path) => el("path", path)));
}

function lock(unlocked) {
  return el(
    "svg",
    { viewBox: "0 0 16 16", fill: "none", stroke: "currentColor", "stroke-width": "1.6", "aria-hidden": "true" },
    el("rect", { x: "3", y: "7", width: "10", height: "7", rx: "1.5" }),
    el("path", { d: unlocked ? "M5 7V5a3 3 0 0 1 5.6-1.5" : "M5 7V5a3 3 0 0 1 6 0v2" }),
  );
}

function rail() {
  const nav = el("nav", { class: "rail", "aria-label": "Pages" });
  for (const group of railGroups()) {
    nav.append(el("div", { class: "g" }, group.title));
    for (const [path, title] of group.entries) {
      const badge = el("span", { class: "badge gone" });
      const link = el("a", { href: `#${path}` }, el("span", {}, title), badge);
      nav.append(link);
      const entry = { path, link, badge };
      state.railLinks.push(entry);
      paintBadge(entry, state.badges.get(path) || 0);
    }
  }
  return nav;
}

function railGroups() {
  return [
    {
      title: "Recipe",
      entries: [
        ["/browse", "Browse"],
        ["/installed", "Installed"],
        ["/sources", "Sources"],
        ["/storage", "Storage"],
      ],
    },
    {
      title: "Recab",
      entries: twoRoots() ? [["/roots", "The two roots"]] : [["/updater", "Updater"]],
    },
    {
      title: "Server",
      entries: [
        ["/overview", "Overview"],
        ["/services", "Services"],
        ["/logs", "Logs"],
        ["/disks", "Disks"],
        ["/network", "Network"],
        ["/terminal", "Terminal"],
      ],
    },
  ];
}

function paintBadge(entry, count) {
  const number = Number(count) || 0;
  if (number > 0) {
    entry.badge.textContent = String(number);
    entry.badge.className = "badge";
    entry.badge.setAttribute("aria-label", `${number} can be updated`);
  } else {
    entry.badge.textContent = "";
    entry.badge.className = "badge gone";
    entry.badge.removeAttribute("aria-label");
  }
}

function build() {
  if (state.closeVeil) state.closeVeil();
  document.documentElement.style.overflow = "";
  document.body.textContent = "";
  const words = hostWords();
  const root = el("div", { class: `rw rel ${systemLook()} ${mode()}` });
  state.root = root;
  state.railLinks = [];

  const id = el(
    "a",
    { class: "id", href: "#/overview" },
    logo(systemLook()),
    el("span", {}, el("b", {}, words.host), el("span", { class: "who" }, [words.name, words.version].filter(Boolean).join(" "))),
  );

  const running = el("button", { class: "acc run gone", type: "button" });
  running.addEventListener("click", () => {
    if (state.runs.length) go(`/run/${state.runs.map((run) => run.id).join(",")}`);
  });

  const access = el("button", { class: "acc", type: "button" });
  access.addEventListener("click", () => {
    if (state.admin) askToTurnOff();
    else askForAdmin().catch(() => {});
  });

  const who = el("span", { class: "who" });
  const out = el("button", { class: "acc out", type: "button" }, "Sign out");
  out.addEventListener("click", signOut);

  const header = el("header", { class: "top" }, id, el("span", { class: "sp hp" }), running, access, who, out);

  const menuRail = rail();
  const menu = el("details", { class: "mbtn" }, el("summary", {}, "Pages"), menuRail);

  const main = el("main", { class: "page" });
  const body = el("div", { class: "body" }, rail(), main);

  const said = el("span", { role: "status", "aria-live": "polite" });
  const again = el("button", { type: "button" }, "Read again");
  again.addEventListener("click", () => readAgain(false));  const lookButton = el("button", { type: "button" });
  lookButton.addEventListener("click", () => setMode(mode() === "light" ? "dark" : "light"));
  const release = el("a", { href: `#${twoRoots() ? "/roots" : "/updater"}` }, "Check for updates");
  const status = el("footer", { class: "status" }, said, again, el("span", { class: "sp" }), release, lookButton);

  const gate = buildGate();
  const veil = el("div", { class: "veil", hidden: true });

  root.append(header, menu, body, status, gate, veil);
  document.body.append(root);

  state.header = header;
  state.menu = menu;
  state.body = body;
  state.main = main;
  state.statusEl = status;
  state.said = said;
  state.lookButton = lookButton;
  state.againButton = again;
  state.accessButton = access;
  state.whoLabel = who;
  state.outButton = out;
  state.runningButton = running;
  state.gate = gate;
  state.veil = veil;

  paintStatus();
  paintLook();
  updateBar();
  updateRunning();
}

// ---- signing in -------------------------------------------------------------

function buildGate() {
  const words = hostWords();
  const user = el("input", { class: "f", type: "text", name: "user", autocomplete: "username", required: "" });
  const password = el("input", {
    class: "f",
    type: "password",
    name: "password",
    autocomplete: "current-password",
    required: "",
  });
  const error = el("p", { class: "err gone", role: "alert" });
  const submit = el("button", { class: "b p", type: "submit" }, "Sign in");

  const form = el(
    "form",
    {},
    el("h1", {}, `Sign in to ${words.host}`),
    el("label", { class: "lab" }, "User name", user),
    el("label", { class: "lab" }, "Password", password),
    submit,
    el("p", { class: "dim" }, "Use your account on this server. You start with limited access."),
    error,
  );

  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    if (state.busy) return;
    state.busy = true;
    submit.disabled = true;
    submit.textContent = "Signing in…";
    error.classList.add("gone");
    try {
      await api.signIn(user.value.trim(), password.value);
      password.value = "";
      state.hello = await api.hello();
      render();
    } catch (failure) {
      error.textContent = signInProblem(failure);
      error.classList.remove("gone");
    } finally {
      state.busy = false;
      if (submit.isConnected) {
        submit.disabled = false;
        submit.textContent = "Sign in";
      }
    }
  });

  state.gateUser = user;
  const gate = el("div", { class: "gate" }, form);
  gate.hidden = true;
  return gate;
}

function signInProblem(failure) {
  const text = failure && failure.text ? failure.text : "";
  if (failure && failure.kind === "bad-password") {
    return `${text || "That password is not right."} If your password has expired, or you use a second factor, recweb cannot sign in: sign in over SSH to change it, then try again.`;
  }
  return text || "Signing in did not work.";
}

async function signOut() {
  try {
    await api.signOut();
  } catch {
    // The session may have ended already; the page still goes to sign-in.
  }
  try {
    state.hello = await api.hello();
  } catch {
    goOffline();
    return;
  }
  render();
}

// ---- administrator access ---------------------------------------------------

function openVeil(content, { onEscape } = {}) {
  const veil = state.veil;
  if (!veil) return { close() {} };
  veil.textContent = "";
  // The frame is size-contained, so an absolute veil is placed where the
  // person is looking, and the page behind it does not scroll away.
  veil.style.top = `${window.scrollY || 0}px`;
  document.documentElement.style.overflow = "hidden";
  veil.hidden = false;
  veil.append(content);
  const trap = modal(veil, { onEscape });
  trap.focus(content);
  const close = () => {
    trap.close();
    veil.hidden = true;
    veil.textContent = "";
    veil.style.top = "";
    document.documentElement.style.overflow = "";
    if (state.closeVeil === close) state.closeVeil = null;
  };
  state.closeVeil = close;
  return { close };
}

let adminAsk = null;

// One question at a time: a change() that needs the password and the bar's
// button wait on the same one rather than opening a second over the first.
function askForAdmin() {
  if (adminAsk) return adminAsk;
  const asking = openAdminQuestion();
  adminAsk = asking;
  const clear = () => {
    if (adminAsk === asking) adminAsk = null;
  };
  asking.then(clear, clear);
  return asking;
}

function openAdminQuestion() {
  return new Promise((resolve, reject) => {
    const password = el("input", { class: "f", type: "password", autocomplete: "current-password", required: "" });
    const error = el("p", { class: "err gone", role: "alert" });
    const on = button("Turn on", { main: true });
    const cancel = button("Cancel");
    const ask = el(
      "div",
      {
        class: "ask",
        role: "dialog",
        "aria-modal": "true",
        "aria-label": "Turn on administrator access",
        tabindex: "-1",
      },
      el("h2", {}, "Turn on administrator access"),
      el(
        "p",
        {},
        `Enter the password of ${(state.hello && state.hello.user) || "your account"} once. Until you turn it off or sign out, changes to this server run as root without asking again.`,
      ),
      el("label", { class: "lab" }, "Password", password),
      el("p", { class: "dim" }, "Reading pages and changing your own software keep running as you."),
      error,
      el("div", { class: "row", style: "justify-content:flex-end" }, cancel, on),
    );

    const veil = openVeil(ask, { onEscape: () => close(false) });
    let busy = false;

    function close(ok) {
      veil.close();
      if (ok) resolve();
      else reject(new api.Refusal("cancelled", "Nothing was started."));
    }

    async function submit(event) {
      if (event) event.preventDefault();
      if (busy) return;
      if (!password.value) {
        password.focus();
        return;
      }
      busy = true;
      on.disabled = true;
      on.textContent = "Turning on…";
      error.classList.add("gone");
      try {
        await api.adminOn(password.value);
        password.value = "";
        if (state.hello) state.hello.admin = true;
        state.admin = true;
        updateBar();
        close(true);
      } catch (failure) {
        error.textContent = (failure && failure.text) || "That did not work.";
        error.classList.remove("gone");
        password.select();
      } finally {
        busy = false;
        on.disabled = false;
        on.textContent = "Turn on";
      }
    }

    on.addEventListener("click", submit);
    cancel.addEventListener("click", () => close(false));
    password.addEventListener("keydown", (event) => {
      if (event.key === "Enter") submit(event);
    });
    password.focus();
  });
}

function askToTurnOff() {
  return new Promise((resolve) => {
    const keep = button("Keep it on");
    const off = button("Turn off", { main: true });
    const ask = el(
      "div",
      {
        class: "ask",
        role: "dialog",
        "aria-modal": "true",
        "aria-label": "Administrator access is on",
        tabindex: "-1",
      },
      el("h2", {}, "Administrator access is on"),
      el(
        "p",
        {},
        "Changes to this server run as root. It turns off by itself when you sign out, when this session ends, and after 15 minutes without a click.",
      ),
      el("p", {}, "A run that has started finishes either way."),
      el("div", { class: "row", style: "justify-content:flex-end" }, keep, off),
    );

    const veil = openVeil(ask, {
      onEscape: () => {
        veil.close();
        resolve();
      },
    });

    keep.addEventListener("click", () => {
      veil.close();
      resolve();
    });
    off.addEventListener("click", async () => {
      off.disabled = true;
      off.textContent = "Turning off…";
      try {
        await api.adminOff();
        if (state.hello) state.hello.admin = false;
        state.admin = false;
        updateBar();
      } catch {
        // The session may have ended already; the bar follows the next hello.
      }
      veil.close();
      resolve();
    });
    off.focus();
  });
}

function updateBar() {
  const access = state.accessButton;
  if (access) {
    const admin = !!state.admin;
    access.className = `acc${admin ? " on" : ""}`;
    access.replaceChildren(lock(admin), el("span", {}, admin ? "Administrator" : "Limited", el("i", {}, " access")));
    access.setAttribute(
      "aria-label",
      admin ? "Administrator access is on. Press to turn it off." : "Limited access. Press to turn on administrator access.",
    );
  }
  if (state.whoLabel) state.whoLabel.textContent = (state.hello && state.hello.user) || "";
  placeLimited();
}

// The design's Limited screen: what limited access means, and the one button
// that changes it. It sits after the page's own heading, as it does there.
function placeLimited() {
  if (!state.main || !state.page) return;
  for (const node of state.limitedPanels) node.remove();
  state.limitedPanels = [];
  if (state.admin) return;
  const notice = el(
    "section",
    { class: "panel" },
    el(
      "div",
      { class: "row" },
      el(
        "p",
        { style: "flex:1 1 420px" },
        "You have limited access. You can read everything and change your own software. Changes for everyone need administrator access.",
      ),
      button("Turn on administrator access…", {
        main: true,
        onPress: () => {
          askForAdmin().catch(() => {});
        },
      }),
    ),
  );
  const heading = state.main.querySelector(".hd");
  if (heading) {
    // After the page's heading and the line or two that belong to it, before
    // its content: where the design puts it.
    let anchor = heading;
    while (anchor.nextElementSibling && anchor.nextElementSibling.matches("p.dim")) {
      anchor = anchor.nextElementSibling;
    }
    anchor.after(notice);
  } else {
    state.main.prepend(notice);
  }
  state.limitedPanels.push(notice);
}

// ---- a run in progress, one press away --------------------------------------

function updateRunning() {
  const node = state.runningButton;
  if (!node) return;
  if (!state.runs.length) {
    node.classList.add("gone");
    node.replaceChildren();
    node.removeAttribute("aria-label");
    node.removeAttribute("title");
    return;
  }
  node.classList.remove("gone");
  const words = state.runs.length === 1 ? "A change is running" : `${state.runs.length} changes are running`;
  const titles = state.runs.map((run) => run.title || run.op || run.id).join("; ");
  node.replaceChildren(el("span", {}, words));
  node.setAttribute("aria-label", `${words}: ${titles}. Go to ${state.runs.length === 1 ? "it" : "them"}.`);
  node.title = titles;
}

async function pollRuns() {
  if (!state.signedIn || document.hidden) return;
  let list;
  try {
    // The page asking by itself: not the person, so not use of administrator access.
    list = await api.automatic(() => api.runs());
  } catch {
    return;
  }
  const active = list.filter((run) => run && !run.end && run.running !== false);
  const before = state.runs.length;
  state.runs = active;
  updateRunning();
  if (before > 0 && active.length === 0 && state.route && state.route.path !== "/run") {
    readAgain(true);
  }
}

function startPolling() {
  stopPolling();
  pollRuns();
  state.pollTimer = setInterval(pollRuns, 5000);
  state.heartbeatTimer = setInterval(heartbeat, 15000);
}

function stopPolling() {
  clearInterval(state.pollTimer);
  clearInterval(state.heartbeatTimer);
  state.pollTimer = 0;
  state.heartbeatTimer = 0;
}

// ---- the server going away, and coming back ---------------------------------

async function heartbeat() {
  if (state.offline || !state.hello) return;
  try {
    const hello = await api.automatic(() => api.hello());
    if (state.saidOffline) {
      state.saidOffline = false;
      paintStatus();
    }
    adopt(hello);
  } catch {
    goOffline();
  }
}

function noticeFailure() {
  if (state.offline || state.saidOffline) return;
  state.saidOffline = true;
  paintStatus();
  heartbeat();
}

function adopt(hello) {
  const before = state.hello || {};
  const beforeSigned = !!(before.signed_in || before.signedIn);
  state.hello = hello;
  if (signedInNow() !== beforeSigned || before.user !== hello.user || before.roots !== hello.roots) {
    render();
    return;
  }
  state.admin = !!hello.admin;
  if (!!before.admin !== !!hello.admin) updateBar();
  if (state.saidOffline) {
    state.saidOffline = false;
    paintStatus();
  }
}

async function goOffline() {
  if (state.offline) return;
  state.offline = true;
  if (state.closeVeil) state.closeVeil();
  document.documentElement.style.overflow = "";
  leavePage();
  state.signedIn = false;
  stopPolling();
  document.body.textContent = "";
  const root = el(
    "div",
    { class: `rw rel ${mode()}` },
    el(
      "div",
      { class: "gate" },
      el(
        "div",
        { class: "ask", role: "status" },
        el("h1", {}, "Waiting for the server"),
        el("p", {}, "recweb is not answering. It may be restarting. This page keeps trying."),
      ),
    ),
  );
  document.body.append(root);
  document.title = "Waiting for the server";

  while (state.offline) {
    await sleep(2000);
    try {
      const hello = await api.automatic(() => api.hello());
      state.offline = false;
      state.saidOffline = false;
      state.hello = hello;
      render();
      return;
    } catch {
      // Keep asking: the server may be starting.
    }
  }
}

function sleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

// ---- the page and the router ------------------------------------------------

function parseHash() {
  let raw = location.hash.replace(/^#/, "");
  if (!raw || raw === "/") raw = DEFAULT_PATH;
  const [pathPart, queryPart] = raw.split("?");
  const parts = pathPart.split("/").filter(Boolean).map(decode);
  const path = `/${parts.shift() || DEFAULT_PATH.slice(1)}`;
  const query = new URLSearchParams(queryPart || "");
  const first = parts[0] || "";
  const params = {
    path,
    parts,
    query,
    name: first,
    id: first,
    place: query.get("place") || "",
    runs: first.split(",").filter(Boolean),
    raw,
  };
  // Every query key is also a name on the params, for ?unit=… and its kind.
  for (const [key, value] of query) {
    if (params[key] === undefined || params[key] === "") params[key] = value;
  }
  return { path, parts, query, params, raw };
}

function decode(text) {
  try {
    return decodeURIComponent(text);
  } catch {
    return text;
  }
}

export function go(path) {
  const next = `#${String(path).startsWith("/") ? path : `/${path}`}`;
  if (location.hash === next) {
    if (state.signedIn) show(parseHash(), false);
  } else {
    location.hash = next;
  }
}

// The status line: what was read and when, unless a page says something of
// its own (a run in progress, an open shell) while it draws.
let statusFromPage = false;

function readStatus(data) {
  const at = new Date().toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" });
  const list = data && data.list;
  if (list && Array.isArray(list.sources)) {
    const used = new Set((list.recipes || []).map((recipe) => recipe.source));
    const sources = list.sources.filter((source) => used.has(source.name));
    if (sources.length === 0) return `No source has recipes, read at ${at}`;
    if (sources.length === 1) return `Recipes from ${sources[0].title || sources[0].name}, read at ${at}`;
    return `Recipes from ${sources.length} sources, read at ${at}`;
  }
  return `Read at ${at}`;
}

export function setStatus(text) {
  statusFromPage = true;
  state.statusText = text || "";
  paintStatus();
}

export function flash(text) {
  state.flashText = text || "";
  paintStatus();
  clearTimeout(state.flashTimer);
  if (text) {
    state.flashTimer = setTimeout(() => {
      state.flashText = "";
      paintStatus();
    }, 4000);
  }
}

export function setBadge(path, count) {
  state.badges.set(path, Number(count) || 0);
  for (const entry of state.railLinks) {
    if (entry.path === path) paintBadge(entry, state.badges.get(path) || 0);
  }
}

export function readAgain(auto = true) {
  if (!state.signedIn) {
    heartbeat();
    return;
  }
  const route = parseHash();
  // The terminal has nothing to read; asking again would end the person's shell.
  if (route.path === "/terminal") return;
  show(route, auto);
}

function paintStatus() {
  if (!state.said) return;
  if (state.flashText) state.said.textContent = state.flashText;
  else if (state.saidOffline) state.said.textContent = "The server is not answering. Trying again…";
  else state.said.textContent = state.statusText;
}

function leavePage() {
  const page = state.page;
  state.page = null;
  if (page && typeof page.leave === "function") {
    try {
      page.leave();
    } catch {
      // The page is going; nothing it says now is waited for.
    }
  }
}

function markRail(route) {
  const same = route.path === "/run" || route.path === "/program" ? "/installed" : route.path;
  for (const entry of state.railLinks) {
    const on = entry.path === same;
    entry.link.classList.toggle("on", on);
    if (on) entry.link.setAttribute("aria-current", "page");
    else entry.link.removeAttribute("aria-current");
  }
  // On a phone the pages are the menu; choosing one closes it.
  if (state.menu) state.menu.open = false;
}

function setTitle(route) {
  const heading = state.main && state.main.querySelector("h1");
  const words = heading && heading.textContent ? heading.textContent.trim() : "";
  document.title = words || route.path.slice(1) || "recweb";
}

function failWith(error, route) {
  if (!state.main) return;
  state.main.textContent = "";
  state.main.append(problem(error, () => show(route, true)));
  setTitle(route);
}

async function show(route, auto) {
  if (!state.signedIn) return;
  const token = ++state.seq;
  leavePage();
  state.statusText = "";
  paintStatus();
  state.route = route;
  state.params = route.params;
  markRail(route);
  // The terminal has nothing to read again.
  if (state.againButton) state.againButton.hidden = route.path === "/terminal";
  state.main.textContent = "";
  state.main.append(el("p", { class: "dim" }, "Reading…"));

  let module;
  try {
    const load = PAGES[route.path];
    if (!load) throw new api.Refusal("bad-request", `There is no page called ${route.path}.`);
    module = await load();
  } catch (error) {
    if (token === state.seq) failWith(error, route);
    return;
  }
  if (token !== state.seq) return;

  const page = module.page || module;
  state.page = page;
  let data;
  try {
    const read = typeof page.read === "function" ? () => page.read(route.params) : () => undefined;
    data = auto ? await api.automatic(read) : await read();
  } catch (error) {
    if (token !== state.seq) return;
    failWith(error, route);
    return;
  }
  if (token !== state.seq) return;

  state.main.textContent = "";
  statusFromPage = false;
  try {
    const drawn = typeof page.draw === "function" ? page.draw(data, route.params) : undefined;
    if (drawn !== undefined && drawn !== null) add(state.main, drawn);
  } catch (error) {
    failWith(error, route);
    return;
  }
  if (!statusFromPage) {
    state.statusText = readStatus(data);
    paintStatus();
  }
  placeLimited();
  setTitle(route);
}

function render() {
  leavePage();
  state.seq += 1;
  build();
  state.signedIn = signedInNow();
  state.admin = !!(state.hello && state.hello.admin);

  const hide = !state.signedIn;
  state.gate.hidden = !hide;
  for (const node of [state.menu, state.body, state.statusEl]) {
    if (node) node.classList.toggle("gone", hide);
  }
  for (const node of [state.runningButton, state.accessButton, state.whoLabel, state.outButton]) {
    if (node) node.classList.toggle("gone", hide);
  }

  if (hide) {
    stopPolling();
    state.runs = [];
    updateRunning();
    document.title = "Sign in";
    setTimeout(() => {
      if (state.gateUser && state.gateUser.isConnected) state.gateUser.focus();
    }, 0);
    return;
  }

  updateBar();
  startPolling();
  show(parseHash(), false);
}

// ---- starting ---------------------------------------------------------------

api.onNeedsAdmin(askForAdmin);
api.onOffline(noticeFailure);

window.addEventListener("hashchange", () => {
  if (state.signedIn) show(parseHash(), false);
});

document.addEventListener("visibilitychange", () => {
  if (document.hidden || !state.signedIn) return;
  heartbeat();
  pollRuns();
  if (state.route && state.route.path !== "/run" && state.route.path !== "/terminal") {
    readAgain(true);
  }
});

window.addEventListener("recweb:run-end", () => {
  pollRuns();
});

if (!location.hash) history.replaceState(null, "", `#${DEFAULT_PATH}`);

async function boot() {
  try {
    state.hello = await api.hello();
  } catch {
    goOffline();
    return;
  }
  render();
}

boot();
