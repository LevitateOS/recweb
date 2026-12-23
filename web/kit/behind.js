// Recipe's pause: a change for everyone would go into an other root that still
// holds the previous system, so Recipe changed nothing and ended with exit 21
// and the class `other_root_behind`. The page says what differs and has the two
// ways on; the person chooses. The desktop app does the same (pausePanel and
// copyThenRepeat in gui/recipe).

import * as api from "../api.js";
import { el } from "./dom.js";
import { flash, go } from "./frame.js";
import { button, panel } from "./panel.js";
import { startRun } from "./run.js";
import { quiet, refusalText } from "./words.js";

// The most names one line shows, as Recipe's own text has it.
const SHOWN = 10;
const AGAIN_MS = 5000;

const shortList = (names) =>
  names.length > SHOWN ? `${names.slice(0, SHOWN).join(", ")} and ${names.length - SHOWN} more` : names.join(", ");

// What the event says, one sentence for each line.
function factLines(facts) {
  const other = facts.other_root;
  const running = facts.running_root;
  const lines = [];
  if (facts.release) lines.push(`Release: ${facts.release.other} in ${other}, ${facts.release.running} in ${running}`);
  const different = (facts.different || []).map((one) => `${one.name} ${one.other} (${running} has ${one.running})`);
  if (different.length) lines.push(`Different in ${other}: ${shortList(different)}`);
  if ((facts.missing || []).length) lines.push(`Not in ${other}: ${shortList(facts.missing)}`);
  const lost = lines.length > 0;
  if ((facts.only_other || []).length) lines.push(`Only in ${other}: ${shortList(facts.only_other)}`);
  const same = lines.length === 0;
  lines.push(
    facts.running_changed_by_hand
      ? `${running} was also changed by hand; 'recab compare' lists every file.`
      : "Files changed by hand are not checked here; 'recab compare' lists every file.",
  );
  if (facts.other_changed_by_hand) lines.push(`${other} was changed by hand too.`);
  if (lost) lines.push(`If you change ${other} now and start it, you will not have these there.`);
  else if (same) lines.push("Recipe's packages are the same in both.");
  return lines;
}

// The result of a run that Recipe paused, or null for any other. `back` is the
// address of the page the change came from.
export function pausePanel({ code, failure, record, back }) {
  const facts = failure && failure.class === "other_root_behind" ? failure.other_root_behind : null;
  if (code !== 21 || !facts || typeof facts !== "object" || !record || !record.args) return null;
  const other = facts.other_root;
  const running = facts.running_root;
  // An answer was for one pause: a repeated change asks again when it must.
  const { without_copy: _, ...args } = record.args;
  const change = { op: record.op, args };
  return panel(
    "Nothing was changed yet",
    { tone: "open" },
    el("p", {}, `Root ${other} holds the previous system, not a copy of the running one (${running}).`),
    ...factLines(facts).map((line) => el("p", {}, line)),
    el(
      "p",
      { class: "dim" },
      `Copy first makes root ${other} a copy of root ${running}, then makes your change. The previous system in ${other} is then gone.`,
    ),
    el(
      "div",
      { class: "row" },
      button("Copy first", { main: true, onPress: () => copyFirst(facts, change) }),
      button("Go on without the copy", { onPress: () => goOn(facts, change) }),
      el("a", { class: "b", href: `#${back}` }, "Back"),
    ),
  );
}

// A paused run stays in the list of runs, and the roots may have changed since:
// what the panel says is asked for only while it is still true. False when it
// is known not to be.
async function stillSo(facts) {
  const status = await quiet(api.ask("recab.status"));
  if (!status || !status.other || !status.other_holds) return true;
  return status.other === facts.other_root && status.other_holds === "previous";
}

// Then the change is made as it was asked for: Recipe looks at the roots again
// and pauses again when there is something to say.
async function askAgain(change) {
  if (await startRun(change.op, change.args)) flash("The two roots have changed since. Recipe looked at them again.");
}

async function goOn(facts, change) {
  if (!(await stillSo(facts))) return askAgain(change);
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
  if (!(await stillSo(facts))) return askAgain(change);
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
    `The previous system in root ${chain.other} is replaced. Your change starts when the copy is done; keep this browser page open until then.`,
  );
  return chain.about;
}

// What is said under the result of such a copy, or null.
export function afterCopy(record) {
  const chain = record && waiting.get(record.id);
  return chain ? chain.box : null;
}
