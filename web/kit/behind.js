// Recipe's pause: a change for everyone would go into an other root that lacks
// something of the running one, and nothing copies it first by itself, so Recipe
// changed nothing and ended with exit 21 and the class `other_root_behind`. The
// page says what each root has that the other lacks and offers the ways on that
// Recipe's facts allow; the person chooses. The desktop app does the same
// (pausePanel and copyThenRepeat in gui/recipe).

import * as api from "../api.js";
import { el } from "./dom.js";
import { flash, go } from "./frame.js";
import { button, panel } from "./panel.js";
import { changeKey, changeName, changesOf, readStatus } from "./roots.js";
import { startRun } from "./run.js";
import { quiet, refusalText } from "./words.js";

// The most changes one line shows, as Recipe's own text has it.
const SHOWN = 10;
const AGAIN_MS = 5000;

const listOf = (value) => (Array.isArray(value) ? value : []);

// One change as Recipe names it. `beside` is what the other side has of the same
// program, `besideRoot` that side's name.
function entry(change, beside, besideRoot) {
  const { kind, action } = change;
  const name = changeName(change);
  if (kind === "file" || kind === "files") return `${name}, ${action}${change.by_hand ? " by hand" : ""}`;
  if (action === "removed") return `${name}, removed in ${change.root}`;
  const version = change.to || "";
  if (beside && beside.action === "removed") return `${name} ${version} (removed in ${besideRoot})`;
  const held = beside ? beside.to : change.from;
  return typeof held === "string" && held !== version
    ? `${name} ${version} (${besideRoot} has ${held})`
    : `${name} ${version}`;
}

function shortList(entries) {
  const shown = entries.slice(0, SHOWN);
  if (entries.length > SHOWN) shown.push(`and ${entries.length - SHOWN} more`);
  return shown.join("; ");
}

const sameProgram = (a, b) => a.kind === b.kind && a.name === b.name;

// What the facts say, one sentence for each line.
function factLines(facts) {
  const { other_root: other, running_root: running, relation } = facts;
  const missing = listOf(facts.missing);
  const theirs = listOf(facts.only_other);
  const notThere = missing.map((change) => entry(change, theirs.find((their) => sameProgram(their, change)), other));
  // Where the running root has another version, the line above says so.
  const onlyThere = theirs
    .filter((their) => !missing.some((own) => own.action !== "removed" && sameProgram(own, their)))
    .map((change) => entry(change, undefined, running));
  return [
    relation === "both"
      ? `${running} and ${other} each have changes the other does not.`
      : `${other} does not have everything ${running}, the one you are using, has.`,
    notThere.length ? `Not in ${other}: ${shortList(notThere)}.` : "",
    onlyThere.length ? `Only in ${other}: ${shortList(onlyThere)}.` : "",
    relation === "unknown" ? "recab cannot tell how they compare, so there may be more." : "",
    facts.by_hand_checked ? "" : "Changes made by hand were not looked for. The page A and B looks for them.",
    `If you change ${other} now and start it, you will not have these there.`,
  ].filter(Boolean);
}

// Recipe's own ways on, from its message: what stands after "If you change …",
// without the one that has a button here.
function recipeWays(message) {
  const lines = String(message || "")
    .split("\n")
    .map((line) => line.trim().replace(/\s+/g, " "))
    .filter(Boolean);
  const from = lines.findIndex((line) => line.startsWith("If you change "));
  return lines.slice(from + 1).filter((line) => !line.startsWith("Go on as it is:"));
}

// The result of a run that Recipe paused, or null for any other. `back` is the
// address of the page the change came from.
export function pausePanel({ code, failure, record, back }) {
  const facts = failure && failure.class === "other_root_behind" ? failure.other_root_behind : null;
  if (code !== 21 || !facts || typeof facts !== "object" || !record || !record.args) return null;
  const { other_root: other, running_root: running } = facts;
  // An answer was for one pause: a repeated change asks again when it must.
  const { without_copy: _, ...args } = record.args;
  const change = { op: record.op, args };
  const ways = facts.copy || facts.combine ? [] : recipeWays(failure.message);
  return panel(
    "Nothing was changed yet",
    { tone: "open" },
    ...factLines(facts).map((line) => el("p", {}, line)),
    facts.copy
      ? el("p", { class: "dim" }, `Copy first makes ${other} a copy of ${running}, then makes your change. What ${other} holds now is then gone.`)
      : null,
    facts.combine
      ? el("p", { class: "dim" }, `Combine keeps the changes of both in ${other}. Answer what it asks, then make your change again.`)
      : null,
    ways.length ? el("strong", {}, "What Recipe suggests") : null,
    ...ways.map((line) => el("p", { class: "m" }, line)),
    el(
      "div",
      { class: "row" },
      facts.copy ? button("Copy first", { main: true, onPress: () => copyFirst(facts, change) }) : null,
      facts.combine ? button("Combine…", { main: true, onPress: () => go("/roots?ask=combine") }) : null,
      facts.copy || facts.combine ? null : el("a", { class: "b p", href: "#/roots" }, "See A and B"),
      facts.go_on === "--without-copy" ? button("Go on without the copy", { onPress: () => goOn(facts, change) }) : null,
      el("a", { class: "b", href: `#${back}` }, "Back"),
    ),
  );
}

// A paused run stays in the list of runs, and the roots may have changed since:
// what the panel says is asked for only while it is still true. The status now,
// and whether the facts still hold; null when recab could not be read, and then
// nothing is started.
async function rootsNow(facts) {
  const { status } = readStatus(await quiet(api.ask("recab.status")));
  if (!status) {
    flash("recab could not be read, so it is not known how A and B are now. Nothing was started. Try again.");
    return null;
  }
  const same =
    status.other === facts.other_root &&
    status.booted === facts.running_root &&
    status.relation === facts.relation &&
    status.booted_is_default !== false &&
    !status.unfinished;
  return { status, same };
}

// Then the change is made as it was asked for: Recipe looks at the roots again
// and pauses again when there is something to say.
async function askAgain(change) {
  if (await startRun(change.op, change.args)) flash("A and B have changed since. Recipe looked at them again.");
}

const keysOf = (changes) => changes.map(changeKey).sort().join("\n");

async function goOn(facts, change) {
  const now = await rootsNow(facts);
  if (!now) return undefined;
  const { status } = now;
  // Then the change begins with the copy, whatever was answered here.
  if (status.relation === "behind" && (status.copy_when || {}).mode !== "days") {
    flash(`${status.booted} is now copied to ${status.other} right before every change. Choose another moment on the page A and B first. Nothing was started.`);
    return undefined;
  }
  // The answer was about what the panel lists.
  const listed =
    keysOf(changesOf(status, status.booted)) === keysOf(listOf(facts.missing)) &&
    keysOf(changesOf(status, status.other)) === keysOf(listOf(facts.only_other));
  if (!now.same || !listed) return askAgain(change);
  return startRun(change.op, { ...change.args, without_copy: true });
}

// ---- the copy, and the change after it ----------------------------------------

// What waits for a copy, by the copy's run. It is this page's: the server
// starts nothing by itself, and closing the page leaves the change unmade.
const waiting = new Map();

window.addEventListener("run-stop", (event) => {
  const chain = waiting.get(event.detail.id);
  if (chain) chain.stopped = true;
});

async function copyFirst(facts, change) {
  const now = await rootsNow(facts);
  if (!now) return undefined;
  if (!now.same) return askAgain(change);
  let answer;
  try {
    answer = await api.change("recab.copy", {});
  } catch (failure) {
    flash(refusalText(failure));
    return undefined;
  }
  if (!answer || !answer.run) return undefined;
  const chain = { change, other: facts.other_root, stopped: false, over: false, about: null, box: el("div") };
  waiting.set(answer.run, chain);
  go(`/run/${answer.run}`);
  // Not awaited: the person may go to another page while the copy runs.
  thenChange(answer.run, chain);
  return undefined;
}

// The copy's end, also when the connection breaks in between. Null when the
// server cannot say it.
async function endOf(id) {
  let next = 0;
  for (;;) {
    try {
      return await api.follow(id, next, (line) => {
        if (typeof line.n === "number") next = line.n + 1;
      });
    } catch (failure) {
      const lost = failure && failure.kind !== "signed-out" && (failure.status === undefined || failure.status >= 500);
      if (!lost) return null;
      await new Promise((resolve) => setTimeout(resolve, AGAIN_MS));
    }
  }
}

async function thenChange(id, chain) {
  const { change } = chain;
  const end = await endOf(id);
  chain.over = true;
  // What was going to happen is no longer to come.
  if (chain.about && chain.about.parentNode) chain.about.parentNode.remove();
  const copied = Boolean(end && end.code === 0);
  if (!copied || chain.stopped) {
    notMade(chain, copied ? "The copy is done. Your change was not started." : "Your change was not started.", copied);
    return;
  }
  try {
    const answer = await api.change(change.op, change.args);
    if (!answer || !answer.run) throw new Error("The change did not start.");
    waiting.delete(id);
    if (location.hash === `#/run/${id}`) go(`/run/${answer.run}`);
    else flash("The copy is done. Your change runs now.");
  } catch (failure) {
    notMade(chain, `The copy is done. Your change was not started: ${refusalText(failure)}`, true);
  }
}

// Said under the copy's own result, with the change one press away when only
// that is left to do.
function notMade(chain, text, copied) {
  const { change } = chain;
  chain.box.replaceChildren(
    panel(
      null,
      {},
      el("p", {}, text),
      copied ? el("div", { class: "row" }, button("Make the change", { main: true, onPress: () => startRun(change.op, change.args) })) : null,
    ),
  );
  if (location.hash.startsWith("#/run/")) return;
  flash(text);
}

// The line under the title of a copy that a change waits for, or "".
export function copyAbout(record) {
  const chain = record && waiting.get(record.id);
  if (!chain || chain.over) return "";
  chain.about = el(
    "span",
    {},
    `What ${chain.other} holds now is replaced. Your change starts when the copy is done; keep this browser page open until then.`,
  );
  return chain.about;
}

// What is said under the result of such a copy, or null.
export function afterCopy(record) {
  const chain = record && waiting.get(record.id);
  return chain ? chain.box : null;
}
