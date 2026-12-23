// A and B: what recab says of the two roots, in the words of the Recab app
// (gui/recab/src/{status,window}.cpp), and the parts the pages draw it with.
//
// The booted root is locked and the other one is open. A change goes into the
// other one, the person restarts into it, and later it is copied over the
// older one. recab names what differs since they were last the same; the pages
// repeat that and work nothing out themselves.

import { el } from "./dom.js";
import { button } from "./panel.js";
import { counted, list } from "./words.js";

// The one form of `recab status --json` recweb reads.
const SCHEMA = 13;

// recab's status, or why it cannot be shown: { status, problem }.
export function readStatus(answer) {
  const refuse = (kind, text) => ({ status: null, problem: { kind, text } });
  if (!answer || typeof answer !== "object") return refuse("failed", "recab gave no answer.");
  if (answer.available === false) {
    return refuse("failed", answer.why || "recab, which reads A and B, is not on this system.");
  }
  if (Number(answer.schema_version) !== SCHEMA) {
    const came = answer.schema_version === undefined || answer.schema_version === null ? "missing" : answer.schema_version;
    return refuse("refused", `recab answered in a form recweb does not know (schema ${came}; it reads schema ${SCHEMA}).`);
  }
  if (!answer.booted || !answer.other) {
    return refuse("failed", "recab did not say which root is used and which is the other one.");
  }
  return { status: answer, problem: null };
}

// ------------------------------------------------------------- the words

const listed = (value) => (Array.isArray(value) ? value : []);

export const changesOf = (status, root) => listed(status.changes).filter((change) => change.root === root);

export const changesWords = (count) => counted(count, "change", "changes");

export const holdsRelease = (changes) => changes.some((change) => change.kind === "release");

export const changeKey = (change) => `${change.root}|${change.kind}|${change.name}`;

export function changeName(change) {
  if (change.kind === "files") return `${counted(Number(change.count) || 0, "file", "files")} in ${change.name}`;
  if (change.kind === "release") return "System release";
  return String(change.name || "");
}

export function changeWords(change) {
  const action = change.action;
  if (change.by_hand) {
    if (action === "removed") return "removed by hand";
    return action === "added" ? "added by hand" : "changed by hand";
  }
  if (action === "removed") return "removed";
  if (action === "installed") return change.to ? `${change.to} installed` : "installed";
  if (action === "updated") return change.to ? `updated to ${change.to}` : "updated";
  return action === "added" ? "added" : "changed";
}

// A unit that failed, as a person would call it: "Bluetooth".
export function serviceName(unit) {
  const name = String(unit || "").replace(/\.service$/, "");
  return name.charAt(0).toUpperCase() + name.slice(1);
}

// The booted root is not the one that starts next, and the other one can be
// started: until the booted one is kept, recab writes nothing into the other.
export const notDefault = (status) => status.booted_is_default === false;
export const waitsForKeep = (status) => notDefault(status) && status.other_bootable === true;

export const startsNext = (status) => status.next_boot_once || status.boot_default || "";

export const goesBackByItself = (other, booted) =>
  `If ${other} does not start, this computer starts ${booted} again by itself.`;

// What recab says can name a command to type. That is for an agent or for the
// output; the person reads the rest.
const COMMAND = new RegExp(
  [
    "['`](recab|recipe|recupdate)\\b",
    "\\brecab (status|changes|copy|combine|keep|boot-other|update|compare|settings)\\b",
    "(^|\\s|')--[a-z]",
  ].join("|"),
);

export const namesCommand = (text) => COMMAND.test(String(text));

// `text` without the sentences that name a command.
export function withoutCommands(text) {
  const words = String(text || "").trim();
  if (!namesCommand(words)) return words;
  return words
    .split(/(?<=[.!?])\s+|\n+/)
    .filter((sentence) => sentence && !namesCommand(sentence) && !sentence.endsWith(":"))
    .join(" ");
}

export const eachWithoutCommands = (lines) => listed(lines).map(withoutCommands).filter(Boolean);

// recab's refusals (exit 21), told apart by its words as client.cpp does.
const refusedWith = (words) => (code, text) => Number(code) === 21 && String(text).includes(words);
export const refusedForKeep = refusedWith("recab keep");
export const refusedForChanges = refusedWith("--discard-changes");
export const refusedForHealth = refusedWith("--unchecked");

// What a restart into `starts` would leave behind, for the page before a
// restart. "" when nothing is known to be missing.
export function missingWords(status, starts) {
  if (starts !== status.other) return "";
  const missing = changesOf(status, status.booted);
  if (status.relation === "unknown") {
    return `recab cannot tell which changes of ${status.booted} are missing in ${status.other}.`;
  }
  if (!missing.length) return "";
  const names = missing.slice(0, 6).map(changeName);
  if (missing.length > names.length) names.push(`${missing.length - names.length} more`);
  const unchecked = status.by_hand_checked ? "" : " Changes made by hand were not looked for, so there may be more.";
  return `${status.other} is older than ${status.booted}. You will not have these until you go back to ${status.booted}: ${list(names)}.${unchecked}`;
}

// ------------------------------------------------------------- the parts

const svg = (...shapes) =>
  el(
    "svg",
    { viewBox: "0 0 16 16", fill: "none", stroke: "currentColor", "stroke-width": "1.6", "aria-hidden": "true" },
    ...shapes,
  );

const lock = (open) =>
  svg(
    el("rect", { x: "3", y: "7", width: "10", height: "7", rx: "1.5", fill: open ? "none" : "currentColor" }),
    el("path", { d: open ? "M5 7V5a3 3 0 0 1 5.6-1.5" : "M5 7V5a3 3 0 0 1 6 0v2" }),
  );

// More dots than this say nothing, so the number alone is there.
const MOST_DOTS = 12;

function lane({ letter, booted, note, side, warn, full, ring }) {
  const dots = [];
  if (full + ring > 0 && full + ring <= MOST_DOTS) {
    for (let i = 0; i < full; i += 1) dots.push(el("i", { class: "full" }));
    for (let i = 0; i < ring; i += 1) dots.push(el("i", {}));
  }
  return el(
    "div",
    { class: booted ? "lane on" : "lane" },
    el("b", { class: "letter" }, letter),
    el("div", {}, el("strong", { class: "state" }, lock(!booted), booted ? "Locked" : "Open"), el("span", {}, note)),
    el("span", { class: "dots", "aria-hidden": "true" }, ...dots),
    el("strong", { class: warn ? "differs warn" : "differs" }, side),
  );
}

// The two bands, A above B. They touch when A and B are the same and part when
// they differ, with a dot for each change. `combine`, on the page before a
// combine, is the number of changes of each kind the other root will have:
// { full, ring }.
export function bands(status, combine = null) {
  const { booted, other } = status;
  const mine = changesOf(status, booted).length;
  const its = changesOf(status, other).length;
  const unfinished = status.other_bootable === false || status.unfinished === "combine";
  const apart = unfinished || mine > 0 || its > 0;
  const own = (count) => (mine && its ? `${changesWords(count)} of its own` : changesWords(count));

  const here = {
    letter: booted,
    booted: true,
    note: "You are using this one",
    side: unfinished || !apart ? "" : mine ? own(mine) : "No changes",
    warn: false,
    full: unfinished ? 0 : mine,
    ring: 0,
  };
  const there = { letter: other, booted: false, full: 0, ring: 0, warn: false };
  if (unfinished) Object.assign(there, { note: "Cannot be started yet", side: "Not finished", warn: true });
  else {
    there.note = mine ? "The system from before" : "Changes go in here";
    if (combine) Object.assign(there, combine, { side: "Will have all of this" });
    else {
      there.ring = its;
      there.side = its ? own(its) : mine ? `Missing ${changesWords(mine)}` : "";
      there.warn = mine > 0;
    }
  }
  const both = booted === "A" ? [here, there] : [there, here];
  return el("div", { class: apart ? "ab apart" : "ab" }, ...both.map(lane));
}

const page = () =>
  svg(el("path", { d: "M3.5 1.5h6l3 3v10h-9z" }), el("path", { d: "M9.5 1.5v3h3M5.5 8.5h5M5.5 11h5" }));

// One change: its mark, its name, what happened to it, and `where` at the end.
// `lines` is what "Show files" or "Compare" opens: [words before, text] each.
export function changeRow(change, { what, where, toggle, lines, below } = {}) {
  const name = changeName(change);
  const row = el(
    "div",
    { class: "r ch" },
    el("span", { class: "tile", "aria-hidden": "true" }, change.by_hand ? page() : name.slice(0, 1).toUpperCase()),
    el("div", {}, el("strong", {}, name), el("small", {}, what || changeWords(change))),
    el("div", { class: "end" }, toggle ? named(button(toggle.label, { onPress: toggle.go }), `${toggle.label}: ${name}`) : null, where),
  );
  if (below) row.append(el("div", { class: "under" }, below));
  if (lines && lines.length) {
    row.append(
      el(
        "ul",
        { class: "under files" },
        ...lines.map(([from, text]) => el("li", {}, from ? el("strong", {}, `${from} `) : null, el("span", { class: "m" }, text))),
      ),
    );
  }
  return row;
}

function named(node, label) {
  node.setAttribute("aria-label", label);
  return node;
}

// recab is looking, for as long as it takes.
export const waiting = (words) => el("p", { class: "waiting", role: "status" }, el("i", { "aria-hidden": "true" }), words);

// The lines "Show files" opens, for a group of files.
export function fileLines(change) {
  const lines = listed(change.paths).map((path) => ["", path]);
  if (Number(change.more) > 0) lines.push(["", `and ${change.more} more`]);
  return lines;
}
