// Logs.
//
// journalctl through `logs.read`: filter by service, level, time and text, load
// older lines on request and follow new ones. The answer is oldest first; the
// page shows the newest at the top.

import { ask, automatic } from "../api.js";
import { el } from "../kit/dom.js";
import { flash } from "../kit/frame.js";
import { button, copyForAgent, head, panel, select, stack } from "../kit/panel.js";
import { day, refusalText } from "../kit/words.js";

// What the person chose: kept across "Read again", and set by another page's
// "Open its log". `priority` is journalctl's number or "any"; `since` is in
// journalctl's own form, "boot" for this start-up, or "any".
const filters = { unit: "", priority: "4", since: "yesterday", text: "" };

let lines = [];
let oldest = "";
// Where new lines are read from: how far the journal was read, also where no
// line matched, or the last line's cursor when the answer does not say it.
let newest = "";
let partial = false;
let available = true;
let why = "";

let following = false;
let timer = null;
let pending = null;
// Each filter change starts a new reading; an answer to an older one is dropped.
let generation = 0;
let ticking = false;

// The most lines that stay on the page while new ones come in: a browser gets
// slow with more. "Older lines" makes more room for what it reads.
const MOST = 5000;
let room = MOST;
let dropped = false;
// The generation whose older lines are being read now.
let readingOlder = null;

let summary = null;
let partialNote = null;
let pre = null;
// The language and time zone of the times in `pre`.
let drawnIn = "";
let olderSlot = null;
let followSlot = null;

// Another page asks for one unit's log. Both modules are in the page's one
// module graph, so this reaches the next read.
export function showUnit(unit) {
  filters.unit = String(unit || "");
}

function field(label, control, style) {
  return el("label", { class: "lab", style }, label, control);
}

const SINCE_WORDS = {
  "-1h": "an hour ago",
  yesterday: "yesterday",
  boot: "this start-up",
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

// The times and days of lines, in this browser's language and time zone as they
// are now. Making a formatter is slow, so one serves a whole drawing, and a day
// is put into words once for all its lines.
function times() {
  const format = new Intl.DateTimeFormat([], { hour: "2-digit", minute: "2-digit", second: "2-digit", hour12: false });
  const { locale, timeZone } = format.resolvedOptions();
  let date = null;
  let words = "";
  return {
    place: `${locale} ${timeZone}`,
    clock: (seconds) => format.format(new Date(Number(seconds) * 1000)),
    day(seconds) {
      const its = Number(seconds) > 0 ? new Date(Number(seconds) * 1000).toDateString() : "";
      if (its !== date) {
        date = its;
        words = day(seconds);
      }
      return words;
    },
  };
}

const LEVELS = ["Emergency", "Alert", "Critical", "Error", "Warning", "Notice", "Info", "Debug"];

function level(priority) {
  const number = Number(priority);
  if (!(number >= 0 && number <= 7)) return "";
  if (number <= 3) return el("s", null, LEVELS[number]);
  if (number === 4) return el("em", null, LEVELS[number]);
  return "";
}

function lineNode(line, time) {
  const children = [
    el("span", { class: "dim" }, time.clock(line.at)),
    el("span", null, "  "),
    el("span", { style: "display:inline-block;width:78px" }, level(line.priority)),
  ];
  if (line.unit) children.push(el("i", null, `${line.unit}: `));
  children.push(line.text);
  return el("span", { class: "ln" }, ...children);
}

// The rows of some lines (oldest first), the newest at the top, with a heading
// where a day begins. `above` is the day of the row they come under.
function rows(some, time, above = "") {
  const nodes = [];
  let lastDay = above;
  for (let index = some.length - 1; index >= 0; index -= 1) {
    const line = some[index];
    const label = time.day(line.at);
    if (label !== lastDay) {
      lastDay = label;
      nodes.push(el("span", { class: "ln" }, el("b", null, label)));
    }
    nodes.push(lineNode(line, time));
  }
  return nodes;
}

const isHeading = (row) => row?.firstElementChild?.localName === "b";

function renderLines() {
  if (!pre) return;
  if (!available) {
    pre.replaceChildren(el("span", { class: "ln" }, el("span", { class: "dim" }, why || "The journal is not available.")));
    return;
  }
  if (lines.length === 0) {
    pre.replaceChildren(
      el("span", { class: "ln" }, el("span", { class: "dim" }, "Nothing in the journal matches these filters.")),
    );
    return;
  }
  const time = times();
  drawnIn = time.place;
  pre.replaceChildren(...rows(lines, time));
}

// Draw only the last `count` of the lines, which are new, on top of the others.
function renderNewer(count) {
  if (!pre) return;
  const time = times();
  if (count === lines.length || time.place !== drawnIn) {
    renderLines();
    return;
  }
  const first = lines.length - count;
  const nodes = rows(lines.slice(first), time);
  // The heading of a day that goes on moves up, above its new lines.
  if (time.day(lines[first].at) === time.day(lines[first - 1].at) && isHeading(pre.firstElementChild)) {
    pre.firstElementChild.remove();
  }
  pre.prepend(...nodes);
}

// Draw only the first `count` of the lines, which are older, under the others.
function renderOlderLines(count) {
  if (!pre) return;
  const time = times();
  if (count === lines.length || time.place !== drawnIn) {
    renderLines();
    return;
  }
  pre.append(...rows(lines.slice(0, count), time, time.day(lines[count].at)));
}

// Let go of the oldest lines when there are more than the page has room for.
// Not while older ones are being read: those have to join on.
function dropOldest() {
  const extra = lines.length - room;
  if (extra <= 0 || readingOlder === generation) return;
  lines = lines.slice(extra);
  oldest = lines[0].cursor || "";
  dropped = true;
  if (!pre) return;
  for (let left = extra; left > 0; left -= 1) {
    if (isHeading(pre.lastElementChild)) pre.lastElementChild.remove();
    pre.lastElementChild.remove();
  }
  if (isHeading(pre.lastElementChild)) pre.lastElementChild.remove();
}

function lineText(line, time) {
  const parts = [time.day(line.at), time.clock(line.at)];
  const number = Number(line.priority);
  if (number >= 0 && number <= 7) parts.push(LEVELS[number]);
  if (line.unit) parts.push(`${line.unit}:`);
  parts.push(line.text);
  return parts.join(" ");
}

function allText() {
  const time = times();
  return lines.map((line) => lineText(line, time)).join("\n");
}

function updateSummary() {
  if (!summary) return;
  const unit = filters.unit.trim();
  const since = SINCE_WORDS[filters.since] || "";
  const count = `${lines.length} line${lines.length === 1 ? "" : "s"}`;
  summary.textContent = `${count}${unit ? ` from ${unit}` : ""}${since ? ` since ${since}` : ""}. New lines appear at the top.${
    dropped ? ` Only the newest ${lines.length} stay here while new ones come in; "Older lines" reads the ones before them.` : ""
  }`;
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
  if (!oldest || readingOlder === generation) return;
  const mine = generation;
  readingOlder = mine;
  try {
    const answer = await ask("logs.read", args({ before: oldest }), { auto: false });
    if (mine !== generation) return;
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
    room = Math.max(room, lines.length);
    dropped = false;
    renderOlderLines(more.length);
    renderOlder();
    updateSummary();
  } catch (error) {
    flash(refusalText(error) || "The older lines could not be read.");
  } finally {
    if (readingOlder === mine) readingOlder = null;
  }
}

// What an answer of `logs.read` says, as the page's lines.
function take(answer) {
  available = answer?.available !== false;
  why = answer?.why || "";
  partial = answer?.partial === true;
  lines = available && Array.isArray(answer?.lines) ? answer.lines.slice() : [];
  oldest = lines.length > 0 ? lines[0].cursor || "" : "";
  newest = answer?.read_to || (lines.length > 0 ? lines[lines.length - 1].cursor || "" : "");
  room = MOST;
  dropped = false;
}

// A filter changed: read the lines again, and only the lines. The fields stay
// as they are, and so does following.
async function reload() {
  const mine = ++generation;
  try {
    const answer = await ask("logs.read", args(), { auto: false });
    if (mine !== generation) return;
    take(answer);
    renderLines();
    renderOlder();
    updateSummary();
  } catch (error) {
    if (mine === generation) flash(refusalText(error) || "The journal could not be read.");
  }
}

async function tick() {
  if (ticking || document.hidden) return;
  ticking = true;
  const mine = generation;
  try {
    // 200 lines at a time, until none are left.
    for (;;) {
      const answer = await automatic(() => ask("logs.read", args(newest ? { after: newest } : {})));
      if (mine !== generation || !following) return;
      if (answer?.available === false) {
        stopFollowing();
        flash(answer.why || "The journal is not available.");
        return;
      }
      const more = Array.isArray(answer?.lines) ? answer.lines : [];
      const known = new Set(lines.map((line) => line.cursor));
      const fresh = more.filter((line) => line.cursor && !known.has(line.cursor));
      newest = answer?.read_to || (fresh.length > 0 ? fresh[fresh.length - 1].cursor : newest);
      if (fresh.length === 0) return;
      lines = lines.concat(fresh);
      if (!oldest) oldest = lines[0].cursor || "";
      renderNewer(fresh.length);
      dropOldest();
      renderOlder();
      updateSummary();
      if (more.length < 200) return;
    }
  } catch (error) {
    if (mine === generation) {
      stopFollowing();
      flash(refusalText(error) || "Following the journal stopped: it could not be read.");
    }
  } finally {
    ticking = false;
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
    generation += 1;
    take(await ask("logs.read", args()));
    return {};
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
      view.append(panel("The journal is not available", {}, el("p", null, why || "journalctl could not be read.")));
      return view;
    }

    // The lines are read again a moment after the last change; the fields
    // are not drawn again.
    function later() {
      if (pending !== null) clearTimeout(pending);
      pending = setTimeout(() => {
        pending = null;
        reload();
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
        ["-1h", "An hour ago"],
        ["yesterday", "Yesterday"],
        ["boot", "This start-up"],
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
    return view;
  },

  // Following is not turned off by a reading of the page's own.
  holds: () => following,

  leave() {
    following = false;
    stopTimer();
    generation += 1;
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
