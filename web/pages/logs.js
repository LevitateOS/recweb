// Logs. Brief 6.
//
// journalctl through `logs.read`: filter by service, level, time and text, load
// older lines on request and follow new ones. The answer is oldest first; the
// page shows the newest at the top, as the design does.

import { ask } from "../api.js";
import { el } from "../kit/dom.js";
import { flash, readAgain } from "../kit/frame.js";
import { button, copyForAgent, panel } from "../kit/panel.js";

// What the person chose: kept across "Read again", and set by another page's
// "Open its log". `priority` is journalctl's number or "any"; `since` is in
// journalctl's own form or "any".
const filters = { unit: "", priority: "4", since: "yesterday", text: "" };

let lines = [];
let oldest = "";
let newest = "";
let partial = false;
let available = true;
let why = "";

let following = false;
let timer = null;
let pending = null;

let summary = null;
let partialNote = null;
let pre = null;
let olderSlot = null;
let followSlot = null;

// Another page asks for one unit's log. Both modules are in the page's one
// module graph, so this reaches the next read.
export function showUnit(unit) {
  filters.unit = String(unit || "");
}

function stack(...children) {
  return el(
    "div",
    { style: "display:flex;flex-direction:column;gap:14px;width:100%;min-width:0" },
    ...children,
  );
}

function head(title, detail, actions) {
  const left = el("div", null, el("h1", null, title));
  if (typeof detail === "string" && detail) left.append(el("p", null, detail));
  else if (detail) left.append(detail);
  const node = el("div", { class: "hd" }, left);
  if (actions && actions.length) node.append(el("div", { class: "row" }, ...actions));
  return node;
}

function select(options, value, onPick, label) {
  const node = el(
    "select",
    { class: "f", "aria-label": label, onchange: () => onPick(node.value) },
    ...options.map(([key, words]) => el("option", { value: key }, words)),
  );
  node.value = value;
  return node;
}

function field(label, control, style) {
  return el("label", { class: "lab", style }, label, control);
}

const SINCE_WORDS = {
  "-1 hour": "an hour ago",
  yesterday: "yesterday",
  "-7 days": "a week ago",
};

function args(extra) {
  const answer = {};
  if (filters.unit.trim()) answer.unit = filters.unit.trim();
  if (filters.text.trim()) answer.text = filters.text.trim();
  if (filters.priority !== "any") answer.priority = Number(filters.priority);
  if (filters.since !== "any") answer.since = filters.since;
  return Object.assign(answer, extra);
}

function clock(seconds) {
  const at = new Date(Number(seconds) * 1000);
  return at.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit", hour12: false });
}

function dayWords(seconds) {
  const at = new Date(Number(seconds) * 1000);
  return at.toLocaleDateString(undefined, { day: "numeric", month: "long", year: "numeric" });
}

const LEVELS = ["Emergency", "Alert", "Critical", "Error", "Warning", "Notice", "Info", "Debug"];

function level(priority) {
  const number = Number(priority);
  if (!(number >= 0 && number <= 7)) return "";
  if (number <= 3) return el("s", null, LEVELS[number]);
  if (number === 4) return el("em", null, LEVELS[number]);
  return "";
}

function lineNode(line) {
  const children = [
    el("span", { class: "dim" }, clock(line.at)),
    el("span", null, "  "),
    el("span", { style: "display:inline-block;width:78px" }, level(line.priority)),
  ];
  if (line.unit) children.push(el("i", null, `${line.unit}: `));
  children.push(line.text);
  return el("span", { class: "ln" }, ...children);
}

function renderLines() {
  if (!pre) return;
  if (!available) return;
  if (lines.length === 0) {
    pre.replaceChildren(
      el("span", { class: "ln" }, el("span", { class: "dim" }, "Nothing in the journal matches these filters.")),
    );
    return;
  }
  const nodes = [];
  let day = "";
  for (let index = lines.length - 1; index >= 0; index -= 1) {
    const line = lines[index];
    const label = dayWords(line.at);
    if (label !== day) {
      day = label;
      nodes.push(el("span", { class: "ln" }, el("b", null, label)));
    }
    nodes.push(lineNode(line));
  }
  pre.replaceChildren(...nodes);
}

function lineText(line) {
  const parts = [dayWords(line.at), clock(line.at)];
  const number = Number(line.priority);
  if (number >= 0 && number <= 7) parts.push(LEVELS[number]);
  if (line.unit) parts.push(`${line.unit}:`);
  parts.push(line.text);
  return parts.join(" ");
}

function allText() {
  return lines.map(lineText).join("\n");
}

function updateSummary() {
  if (!summary) return;
  const unit = filters.unit.trim();
  const since = SINCE_WORDS[filters.since] || "";
  const count = `${lines.length} line${lines.length === 1 ? "" : "s"}`;
  summary.textContent = `${count}${unit ? ` from ${unit}` : ""}${since ? ` since ${since}` : ""}. New lines appear at the top.`;
  if (partialNote) partialNote.style.display = partial ? "" : "none";
}

function renderOlder() {
  if (!olderSlot) return;
  olderSlot.replaceChildren(
    button("Older lines", { off: !oldest, onPress: () => loadOlder() }),
  );
}

function renderFollow() {
  if (!followSlot) return;
  followSlot.replaceChildren(
    button(following ? "Stop following" : "Follow new lines", {
      onPress: () => toggleFollow(),
    }),
  );
}

function stopTimer() {
  if (timer !== null) {
    clearInterval(timer);
    timer = null;
  }
}

async function loadOlder() {
  if (!oldest) return;
  try {
    const answer = await ask("logs.read", args({ before: oldest }));
    if (answer?.available === false) {
      flash(answer.why || "The journal is not available.");
      return;
    }
    const more = Array.isArray(answer?.lines) ? answer.lines : [];
    if (more.length === 0) {
      flash("No older lines match.");
      return;
    }
    lines = more.concat(lines);
    oldest = lines[0].cursor || "";
    renderLines();
    renderOlder();
    updateSummary();
  } catch (error) {
    flash(error?.text || "The older lines could not be read.");
  }
}

async function tick() {
  try {
    const answer = await ask("logs.read", args(newest ? { after: newest } : {}));
    if (answer?.available === false) {
      stopFollowing();
      flash(answer.why || "The journal is not available.");
      return;
    }
    const more = Array.isArray(answer?.lines) ? answer.lines : [];
    const known = new Set(lines.map((line) => line.cursor));
    const fresh = more.filter((line) => line.cursor && !known.has(line.cursor));
    if (fresh.length > 0) {
      lines = lines.concat(fresh);
      newest = lines[lines.length - 1].cursor || newest;
      if (!oldest) oldest = lines[0].cursor || "";
      renderLines();
      renderOlder();
      updateSummary();
    }
  } catch (error) {
    stopFollowing();
    flash(error?.text || "Following the journal stopped: it could not be read.");
  }
}

function startTimer() {
  stopTimer();
  timer = setInterval(tick, 4000);
}

function stopFollowing() {
  following = false;
  stopTimer();
  renderFollow();
}

function toggleFollow() {
  following = !following;
  if (following) startTimer();
  else stopTimer();
  renderFollow();
}

function save() {
  const blob = new Blob([`${allText()}\n`], { type: "text/plain" });
  const url = URL.createObjectURL(blob);
  const link = el("a", { href: url, download: "recweb-logs.txt" });
  document.body.append(link);
  link.click();
  link.remove();
  setTimeout(() => URL.revokeObjectURL(url), 10000);
}

export const page = {
  path: "/logs",

  async read(params) {
    stopTimer();
    if (pending !== null) {
      clearTimeout(pending);
      pending = null;
    }
    if (params && typeof params === "object" && params.unit) filters.unit = String(params.unit);
    const answer = await ask("logs.read", args());
    available = answer?.available !== false;
    why = answer?.why || "";
    partial = answer?.partial === true;
    lines = available && Array.isArray(answer?.lines) ? answer.lines.slice() : [];
    oldest = lines.length > 0 ? lines[0].cursor || "" : "";
    newest = lines.length > 0 ? lines[lines.length - 1].cursor || "" : "";
    return { answer };
  },

  draw() {
    const view = stack();
    summary = el("p", null, "");
    partialNote = el(
      "p",
      { class: "dim" },
      "You see fewer lines than an administrator sees. Turn on administrator access to read them all.",
    );
    partialNote.style.display = partial ? "" : "none";
    const actions = [];
    if (available) {
      actions.push(button("Save as a file", { onPress: () => save() }));
      actions.push(copyForAgent(() => allText()));
    }
    view.append(head("Logs", summary, actions), partialNote);

    if (!available) {
      summary.textContent = "The journal could not be read.";
      view.append(
        panel("The journal is not available", {}, el("p", null, why || "journalctl could not be read.")),
      );
      return view;
    }

    function later() {
      if (pending !== null) clearTimeout(pending);
      pending = setTimeout(() => {
        pending = null;
        readAgain();
      }, 400);
    }

    const service = el("input", {
      class: "f",
      type: "text",
      "aria-label": "Service",
      oninput: () => {
        filters.unit = service.value;
        later();
      },
    });
    service.value = filters.unit;

    const priority = select(
      [
        ["3", "Error"],
        ["4", "Warning"],
        ["any", "Everything"],
      ],
      filters.priority,
      (value) => {
        filters.priority = value;
        later();
      },
      "At least",
    );

    const since = select(
      [
        ["-1 hour", "An hour ago"],
        ["yesterday", "Yesterday"],
        ["-7 days", "A week ago"],
        ["any", "Everything"],
      ],
      filters.since,
      (value) => {
        filters.since = value;
        later();
      },
      "Since",
    );

    const text = el("input", {
      class: "f",
      type: "search",
      "aria-label": "Containing",
      placeholder: "Any text",
      oninput: () => {
        filters.text = text.value;
        later();
      },
    });
    text.value = filters.text;

    view.append(
      el(
        "div",
        { class: "row", style: "align-items:flex-end" },
        field("Service", service, "flex:1 1 220px"),
        field("At least", priority, "flex:0 1 140px"),
        field("Since", since, "flex:0 1 150px"),
        field("Containing", text, "flex:1 1 220px"),
      ),
    );

    pre = el("pre", {
      class: "code",
      style: "min-height:420px",
      tabindex: "0",
      "aria-label": "Log lines",
    });
    view.append(pre);
    renderLines();
    updateSummary();

    olderSlot = el("span");
    followSlot = el("span");
    renderOlder();
    renderFollow();
    view.append(el("div", { class: "row" }, olderSlot, el("span", { class: "sp" }), followSlot));

    if (following) startTimer();
    return view;
  },

  leave() {
    following = false;
    stopTimer();
    if (pending !== null) {
      clearTimeout(pending);
      pending = null;
    }
    summary = null;
    partialNote = null;
    pre = null;
    olderSlot = null;
    followSlot = null;
  },
};
