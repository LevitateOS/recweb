// The two roots: `recab status --json`, the copy of the booted root, the pick
// for the next boot, the restart, the release of the other root and the
// settings in /etc. Brief 5.
//
// Every state of `gui/recab/fixtures/recab` has its page here: booted-b, once,
// not-mounted, not-bootable, no-default, copy-failing, changed, fstab, saved,
// temporary, locked, older, starting, held-back, not-default, unhealthy, menu
// and up-to-date.

import { ask, change, hello, runs } from "../api.js";
import { el } from "../kit/dom.js";
import { button, copyForAgent, head, panel, problem, say, stack } from "../kit/panel.js";
import { before } from "../kit/before.js";
import {
  askRestart,
  releaseCard,
  releaseState,
  restartNow,
  unfinishedWords,
  whatRunSaid,
  whenText,
} from "../kit/release.js";
import { adminLine } from "../kit/shell.js";
import { flash, go, readAgain, setStatus } from "../kit/frame.js";
import { bytes, quiet, refusalText } from "../kit/words.js";

const dim = (text) => say(text, "dim");

let data = null;
let root = null;

function startsNext(s) {
  return s.next_boot_once || s.boot_default || "";
}

function notDefault(s) {
  return s.booted_is_default === false;
}

function waitsForKeep(s) {
  return notDefault(s) && s.other_bootable === true;
}

function otherUnhealthy(s) {
  return s.other_healthy === false;
}

function rollbackPromise(previous) {
  return (
    `If it does not finish starting, the computer starts root ${previous} again on its own. If it finishes ` +
    `starting with a service failing that worked on root ${previous}, it stays running but is not kept: ` +
    `the next start goes back to root ${previous}, unless you choose to keep it.`
  );
}

function savedBefore(saved, release) {
  const serial = Number(saved.serial || 0);
  if (serial > 0 && serial === Number(release.serial || 0) && release.version) return release.version;
  return `release serial ${serial}`;
}

function etcRelative(path) {
  let relative = String(path || "");
  if (relative.startsWith("/etc/")) relative = relative.slice(5);
  return relative.replace(/^\/+/, "");
}

// What a command answered in words: its text, or nothing.
function wordsOf(answer) {
  if (typeof answer === "string") return answer.trim();
  if (answer && typeof answer === "object" && typeof answer.text === "string") return answer.text.trim();
  return "";
}

// recab's refusals, told apart by its words as client.cpp does.
const CHANGED = "changed after recab or Recipe last wrote it";

// A failure to show instead of the page: the reason, the command, its offers.
function refusal(title, error, offers = [], panelTitle = "It stopped") {
  const text = refusalText(error) || "It stopped without saying why.";
  const command = error && error.command ? String(error.command) : "";
  return stack(
    head(title),
    panel(
      panelTitle,
      { tone: "wrong" },
      say(text),
      command ? say(`The command: ${command}`) : null,
      el(
        "div",
        { class: "row" },
        copyForAgent(() => [text, command].filter(Boolean).join("\n\n")),
        ...offers,
        button("Back", { onPress: () => show() }),
      ),
    ),
  );
}

// What a change said when it went well, before going back to the roots.
function succeeded(title, lines) {
  replacePage(
    stack(
      head(title),
      panel(
        "Done",
        { tone: "ready" },
        ...lines.filter(Boolean).map((line) => say(line)),
        el("div", { class: "row" }, button("Back", { onPress: () => readAgain() })),
      ),
    ),
  );
}

function rootCard(letter, booted, lines) {
  const card = panel(
    `Root ${letter}`,
    { tone: booted ? "on" : "plain" },
    el("p", {}, el("strong", {}, booted ? "Booted — locked" : "Other — unlocked")),
    ...lines.map((line) => say(line)),
  );
  card.classList.add("root");
  return card;
}

// ---------------------------------------------------------------- what happened last

// The newest copy or update decides what is told of the past: a refusal of
// recab (exit 21) with its way on, and the settings an update's `hidden_settings`
// named. Both are read from the runs' folders, so they are the same after
// "Read again", after another page and after a reload.
async function readPast(into, bootedAt) {
  const listed = await quiet(runs());
  if (!Array.isArray(listed)) return;
  const newest = listed.find((one) => one.op === "recab.copy" || one.op === "recab.update");
  if (newest && newest.end && Number(newest.end.code) !== 0) {
    const seen = await whatRunSaid(newest.id);
    into.last = {
      run: newest,
      failed: seen.events.filter((event) => event.event === "failed").pop() || null,
      said: seen.text.filter((line) => String(line).includes("recab:")).pop() || "",
      output: seen.text,
    };
  }
  // The settings of the update that ran since this start: a restart has put
  // them to use.
  const update = listed.find((one) => one.op === "recab.update" && one.end && Number(one.end.code) === 0);
  if (update && (!bootedAt || update.end.ended >= bootedAt)) {
    const seen = await whatRunSaid(update.id);
    const hidden = seen.events.filter((event) => event.event === "hidden_settings").pop();
    if (hidden) into.hidden = hidden;
  }
}

// The refusal or failure to show, only while what it is about is still so.
function lastWords() {
  const s = data.status;
  const last = data.last;
  if (!last) return null;
  const code = Number(last.run.end.code);
  const failed = last.failed || {};
  const said = String(last.said || "").replace(/^recab: (\[[^\]]*\] )?/, "").trim();
  const text = failed.error || said || "recab stopped without saying why.";
  const update = last.run.op === "recab.update";
  const stopped = code === 23 || failed.class === "stopped";
  if (!stopped && code === 21) {
    // recab sets `other_changed` only from its record, so the refusal's own
    // words count as well (the Qt app goes by them too).
    if (text.includes(CHANGED) || s.other_changed) return { text, kind: "changed", update, last };
    if (text.includes("recab keep") || waitsForKeep(s)) return { text, kind: "keep", update, last };
    return null;
  }
  // What an update says is on its own page; a copy that did not finish left the
  // other root unfinished until the next one does.
  if (update || s.other_bootable !== false) return null;
  return { text, kind: stopped ? "stopped" : "failed", update, last };
}

function copyResult(words) {
  const s = data.status;
  const offers = [];
  if (words.kind === "changed") {
    offers.push(
      button("Discard the changes", {
        main: true,
        onPress: () =>
          words.update
            ? askRelease(updateVersion(words.last.run), {
                reinstall: Boolean(words.last.run.args && words.last.run.args.reinstall),
                discard: true,
              })
            : askCopy({ discard: true }),
      }),
    );
  }
  if (words.kind === "keep") offers.push(button("Keep this root", { main: true, onPress: () => askKeep() }));
  const stopped = words.kind === "stopped";
  const title = words.update ? "The update stopped" : stopped ? "The copy was stopped" : "The copy stopped";
  const output = [words.text, ...words.last.output.filter((line) => !String(line).includes(words.text))];
  return panel(
    title,
    { tone: stopped ? "plain" : "wrong" },
    say(stopped ? `Root ${s.other} was not finished. The next copy overwrites it.` : words.text),
    el("div", { class: "row" }, copyForAgent(() => output.join("\n")), ...offers),
  );
}

// The release a refused update was about.
function updateVersion(run) {
  const { state } = releaseState(data.known);
  if (run.args && run.args.reinstall) return state.installedVersion || "";
  return state.version || "";
}

// ---------------------------------------------------------------- drawing

function replacePage(element) {
  root.replaceChildren(element);
}

function show() {
  if (!data.status) {
    showProblem();
    return;
  }
  root.replaceChildren(...sections().filter(Boolean));
}

function showProblem() {
  const error = data.problem || { kind: "failed", text: "The two roots could not be read." };
  const children = [head("The two roots could not be read")];
  if (data.permission) {
    children.push(
      say("recab could not read the boot entries without administrator access. Turn on administrator access in the top bar, then read again."),
    );
  }
  children.push(problem(error, () => readAgain()));
  root.replaceChildren(...children);
}

function sections() {
  const s = data.status;
  const parts = [head("The two roots")];
  const words = lastWords();
  if (words) parts.push(copyResult(words));
  if (s.settings_set_aside && s.settings_set_aside.fstab) parts.push(fstabNotice());
  parts.push(...startupNotice());
  parts.push(...cards());
  parts.push(...otherSection());
  parts.push(actions());
  parts.push(el("h2", {}, "Updates"), updates());
  parts.push(...settings());
  return parts;
}

function fstabNotice() {
  const aside = data.status.settings_set_aside;
  return panel(
    "Your change to /etc/fstab was set aside",
    { tone: "open" },
    say(
      `Your change to /etc/fstab was set aside ${aside.this_boot ? "at this boot" : "at an earlier boot"}: ${aside.fstab}. ` +
        "On an A/B system, mounts are part of the root. Put the line into /run/recab/other/etc/fstab and start " +
        "that root ('recab boot-other').",
    ),
    say(`The set-aside file: ${aside.fstab}`),
    say("Where the line goes: /run/recab/other/etc/fstab"),
  );
}

function startupNotice() {
  const s = data.status;
  const heldBack = s.startup === "held_back";
  if (!heldBack && !notDefault(s)) return [];
  const back = !s.boot_default || s.boot_default === s.booted ? s.other : s.boot_default;
  const lines = [];
  let title = `Root ${s.booted} is not the boot default`;
  if (heldBack) {
    setStatus(`Root ${s.booted} is running and not kept`);
    title = `Root ${s.booted} is held back`;
    lines.push(
      s.new_failures && s.new_failures.length
        ? `Root ${s.booted} finished starting, but these failed, which worked on root ${back}: ${s.new_failures.join(", ")}.`
        : `Root ${s.booted} finished starting, but a service failed that worked on root ${back}.`,
    );
    lines.push(`It stays running but is not kept: the next start goes back to root ${back}, unless you choose to keep it.`);
  } else if (s.startup === "starting") {
    title = `Root ${s.booted} is still starting`;
    lines.push(
      `When it finishes starting with no service failing that worked on root ${back}, it becomes the boot ` +
        `default on its own. If it does not finish starting, the computer starts root ${back} again on its ` +
        "own. You can keep it now instead of waiting.",
    );
  } else {
    lines.push(
      !s.boot_default
        ? "The boot default names neither root."
        : `The next start goes back to root ${s.boot_default}, unless you choose to keep root ${s.booted}.`,
    );
  }
  if (waitsForKeep(s)) {
    lines.push(
      `Making the other root a copy, installing an update and Recipe's system changes wait until root ${s.booted} is kept.`,
    );
  }
  return [
    panel(
      title,
      { tone: "open" },
      ...lines.map((line) => say(line)),
      el(
        "div",
        { class: "row" },
        button("Keep this root", { main: true, onPress: () => askKeep() }),
        button("Open its log", { onPress: () => go("/logs") }),
        copyForAgent(() => lines.join("\n")),
      ),
    ),
  ];
}

function cards() {
  const s = data.status;
  const booted = [];
  const other = [];
  const starts = startsNext(s);
  if (s.startup === "starting") booted.push("Still starting: it is not the boot default yet.");
  else if (s.startup === "held_back")
    booted.push(
      s.new_failures && s.new_failures.length
        ? `Held back: these failed: ${s.new_failures.join(", ")}.`
        : "Held back: a service failed that worked on the default root.",
    );
  else if (s.startup === "restarting") booted.push("Did not finish starting: the computer restarts into the boot default.");
  else if (s.startup === "inconclusive") booted.push("It could not be told whether it finished starting.");
  if (notDefault(s) && s.startup !== "held_back" && s.startup !== "starting") booted.push("Not the boot default.");
  if (starts === s.booted) booted.push(s.next_boot_once ? "Starts at the next boot, once." : "Starts at the next boot.");
  if (starts === s.other) other.push(s.next_boot_once ? "Starts at the next boot, once." : "Starts at the next boot.");
  other.push(s.other_mount ? ["Mounted at ", el("span", { class: "m" }, s.other_mount), "."] : "Not mounted.");
  if (s.other_bootable === false) other.push("It cannot be started: a copy into it did not finish.");
  else if (otherUnhealthy(s)) other.push("It should not be started: its checks found a problem.");
  if (s.other_holds === "copy") other.push("Holds a copy of the booted root.");
  else if (s.other_holds === "update")
    other.push(
      Number(s.other_serial || 0) > 0
        ? `Holds an update (release serial ${s.other_serial}) that has not run yet.`
        : "Holds an update that has not run yet.",
    );
  else if (s.other_holds === "previous") other.push("Holds the previous system: the one that ran before this one.");
  if (s.other_holds && s.other_recorded) other.push(`Recorded ${whenText(s.other_recorded)}.`);
  if (s.other_changed) other.push("Changed by hand since recab or Recipe last wrote it.");
  if (s.other_writing && s.other_writing.since) {
    other.push(
      `A Recipe write into it began ${whenText(s.other_writing.since)} and is not recorded as finished: it ` +
        "is still running, or it was interrupted. What it wrote stays; making it a copy overwrites it.",
    );
    if (s.other_writing.by) other.push(`The write: ${s.other_writing.by}`);
  }
  const two = el("div", { class: "two" }, rootCard(s.booted, true, booted), rootCard(s.other, false, other));
  return [two, starts ? null : dim("Neither root is the boot default.")];
}

function otherSection() {
  const s = data.status;
  const parts = [];
  if (otherUnhealthy(s)) {
    parts.push(el("strong", {}, `Root ${s.other} should not be started`));
    const problems = Array.isArray(s.other_problems) ? s.other_problems : [];
    if (!problems.length) parts.push(say("Its checks at this boot found a problem."));
    for (const issue of problems) parts.push(say(issue));
    parts.push(
      el(
        "div",
        { class: "row" },
        el(
          "span",
          {},
          waitsForKeep(s)
            ? `Making root ${s.other} a copy of root ${s.booted} fixes this, once root ${s.booted} is kept.`
            : `Making root ${s.other} a copy of root ${s.booted} fixes this.`,
        ),
        button(`Make root ${s.other} a copy`, { off: waitsForKeep(s), onPress: () => askCopy() }),
      ),
    );
  }
  for (const note of Array.isArray(s.other_notes) ? s.other_notes : []) parts.push(dim(`Root ${s.other}: ${note}`));
  return parts;
}

function actions() {
  const s = data.status;
  const waits = waitsForKeep(s);
  const once = Boolean(s.next_boot_once);
  const startable = once || (s.other_bootable === true && !otherUnhealthy(s));
  const rows = [button("Make the other root a copy of the booted root", { off: waits, onPress: () => askCopy() })];
  if (waits) rows.push(dim(`Root ${s.booted} is not kept yet: the copy waits until you keep root ${s.booted} (above).`));
  rows.push(
    button(once ? "Do not start the other root at the next boot" : "Start the other root at the next boot", {
      off: !startable || (!once && startsNext(s) === s.other),
      onPress: () => (once ? doNotStartOther() : pickOther(false)),
    }),
  );
  if (!startable) {
    rows.push(
      dim(
        s.other_bootable === false
          ? `Root ${s.other} cannot be started: a copy into it did not finish. Make it a copy of the booted root first.`
          : `Root ${s.other} should not be started: its checks found the problems listed above. Make it a copy of the booted root first, or pick it anyway.`,
      ),
    );
  }
  if (!once && s.other_bootable === true && otherUnhealthy(s)) {
    rows.push(button("Pick anyway", { onPress: () => askPickAnyway() }));
  }
  rows.push(button("Restart now", { onPress: () => askRestartQuestion() }));
  return el("div", { class: "col" }, ...rows);
}

// What the system runs, for the words about saved settings: the check's own
// answer first, as the app does, then the release file.
function releaseWords() {
  const { state, installed } = releaseState(data.known);
  return {
    version: state.installedVersion || (installed ? installed.version : ""),
    serial: state.installedSerial || (installed ? installed.serial : 0),
  };
}

// The newer release is in the other root already: what to say instead of
// offering to install it again.
function installedInOther() {
  const s = data.status;
  const { state } = releaseState(data.known);
  if (state.kind !== "available" || s.other_holds !== "update") return null;
  if (Number(s.other_serial || 0) !== state.serial) return null;
  const starts = s.next_boot_once === s.other || (!s.next_boot_once && s.boot_default === s.other);
  return {
    version: state.version,
    note: starts
      ? `Release ${state.version} is already in root ${s.other}. The next start uses it.`
      : `Release ${state.version} is already in root ${s.other}. It was not picked for the next boot: pick it above, or choose it in the boot menu.`,
  };
}

function updates() {
  const parts = [
    releaseCard(data.known, {
      go: "Install %1 into the other root",
      reinstall: true,
      installedHere: installedInOther(),
      onGo: (version, { reinstall }) => askRelease(version, { reinstall }),
    }),
  ];
  if (!data.known && data.knownProblem) {
    parts.push(dim(`What the automatic check found could not be read: ${data.knownProblem.text}`));
  }
  return stack(...parts);
}

function settings() {
  const s = data.status;
  const release = releaseWords();
  const parts = [el("h2", {}, "Settings in /etc")];
  if (s.settings === "shared") parts.push(say(["Shared by both roots. They are stored in ", el("span", { class: "m" }, "/var/lib/recab/etc/upper"), "."]));
  else if (s.settings === "temporary")
    parts.push(
      say(
        "Temporary: this boot started with the settings the root ships. Changes are lost at restart." +
          (s.settings_reason ? ` ${s.settings_reason}` : ""),
      ),
    );
  else if (s.settings === "locked")
    parts.push(say(s.settings_reason ? `Locked: ${s.settings_reason}` : "Locked: they cannot be changed at this boot."));
  else parts.push(say("This boot did not say how they are kept."));

  const aside = s.settings_set_aside;
  if (aside && Array.isArray(aside.paths)) {
    const others = aside.paths.filter((path) => path !== "fstab").map((path) => `/etc/${etcRelative(path)}`);
    if (others.length) {
      parts.push(
        say(
          `Set aside ${aside.this_boot ? "at this boot" : "at an earlier boot"}, because they belong to the root: ` +
            `${others.join(", ")}. They are in ${aside.folder}.`,
        ),
      );
    }
  }
  const requests = Array.isArray(s.settings_requests) ? s.settings_requests : [];
  for (const request of requests) {
    const line = String(request);
    if (line.startsWith("reset ")) {
      parts.push(say(`At the next restart: your change to /etc/${line.slice(6)} is taken away.`));
    } else if (line.startsWith("restore ")) {
      const name = line.slice(8);
      let words = name;
      for (const saved of Array.isArray(s.settings_saved) ? s.settings_saved : []) {
        if (saved.name === name) words = savedBefore(saved, release);
      }
      parts.push(say(`At the next restart: the settings saved before ${words} are put back.`));
    } else {
      parts.push(say(`At the next restart: ${line}`));
    }
  }

  // The settings that hide files the release just installed ships: known from
  // the last update run, which recab said them in (`hidden_settings`).
  const hidden = data.hidden;
  const entries = hidden && Array.isArray(hidden.entries) ? hidden.entries.filter((entry) => entry && entry.path) : [];
  if (entries.length) {
    parts.push(say(`Your settings hide files release ${hidden.version} ships:`));
    for (const entry of entries) {
      const words =
        entry.kind === "whiteout"
          ? `${entry.path}: you removed it; the release ships it.`
          : entry.kind === "opaque"
            ? `${entry.path}: your folder hides every file the release ships in it.`
            : `${entry.path}: your version hides the one the release ships.`;
      parts.push(
        el(
          "div",
          { class: "row" },
          el("span", {}, words),
          requests.includes(`reset ${etcRelative(entry.path)}`)
            ? null
            : button("Reset setting", { onPress: () => askReset(entry.path) }),
        ),
      );
    }
  }

  for (const saved of Array.isArray(s.settings_saved) ? s.settings_saved : []) {
    const words = savedBefore(saved, release);
    parts.push(
      el(
        "div",
        { class: "row" },
        el("span", {}, saved.path ? `Saved before ${words} was installed: ${saved.path}` : `Saved before ${words} was installed.`),
        requests.includes(`restore ${saved.name}`)
          ? null
          : button(`Restore settings saved before ${words}`, { onPress: () => askRestore(saved.name, words, saved.path) }),
      ),
    );
  }
  return parts;
}

// ---------------------------------------------------------------- the changes

// What a change does to the other root, when it was set by hand or holds the
// previous system: told before every write into it.
function otherRootFacts() {
  const s = data.status;
  const other = s.other;
  const facts = [];
  if (s.other_holds === "previous") {
    facts.push(`Root ${other} holds the previous system. After this there is no previous system to start.`);
  }
  if (s.other_changed) {
    facts.push(
      `Root ${other} was changed by hand after recab or Recipe last wrote it. recab stops before it ` +
        "overwrites those changes, and this page then asks whether to discard them.",
    );
  }
  return facts;
}

async function askCopy({ discard = false } = {}) {
  const s = data.status;
  const other = s.other;
  const booted = s.booted;
  const happens = [];
  if (discard) {
    happens.push(`Root ${other} was changed after recab or Recipe last wrote it. Those changes are lost. 'recab compare' lists them.`);
    happens.push(`Root ${other} is overwritten with a fresh copy of root ${booted}.`);
    if (s.other_holds === "previous") {
      happens.push(`Root ${other} holds the previous system. After this there is no previous system to start.`);
    }
  } else {
    happens.push(
      `Root ${other} is overwritten with a fresh copy of root ${booted}. Changes made there by hand are lost.`,
      `Programs waiting only in root ${other} are written into it again at the next system change Recipe makes.`,
    );
    happens.push(...otherRootFacts());
  }
  happens.push(`Root ${other} cannot be started until the copy has finished.`);
  happens.push(`Root ${booted} is not changed.`);
  happens.push(await adminLine());
  replacePage(
    before({
      title: discard ? `Discard the changes made to root ${other} by hand?` : `Make root ${other} a copy of root ${booted}?`,
      happens,
      command: discard
        ? "recab copy --discard-changes --machine-events --stop-on-stdin-close"
        : "recab copy --machine-events --stop-on-stdin-close",
      go: discard ? `Discard the changes and overwrite root ${other}` : `Overwrite root ${other}`,
      onGo: () => copy(discard),
      onCancel: () => show(),
    }),
  );
}

async function copy(discard) {
  try {
    const answer = await change("recab.copy", discard ? { discard: true } : {});
    if (answer && answer.run) go(`/run/${answer.run}`);
  } catch (error) {
    replacePage(refusal("The copy did not start", error));
  }
}

async function askKeep() {
  const s = data.status;
  const booted = s.booted;
  const other = s.other;
  const happens = [`Root ${booted} becomes the boot default now: it starts at every boot from now on.`];
  if (s.startup === "held_back" && s.new_failures && s.new_failures.length) {
    happens.push(
      `These failed at this start and worked on root ${other}: ${s.new_failures.join(", ")}. Keeping root ` +
        `${booted} does not repair them.`,
    );
  } else if (s.startup === "starting") {
    happens.push(`Root ${booted} has not finished starting. It is kept whatever its start shows.`);
  }
  happens.push(`Root ${other} becomes the previous system. Making the other root a copy or installing an update overwrites it.`);
  happens.push("Making the other root a copy, installing an update and Recipe's system changes can run again.");
  happens.push(await adminLine());
  replacePage(
    before({
      title: `Keep root ${booted}?`,
      happens,
      command: "recab keep --json",
      go: `Keep root ${booted}`,
      onGo: () => keep(booted),
      onCancel: () => show(),
    }),
  );
}

async function keep(booted) {
  try {
    const answer = await change("recab.keep", {});
    succeeded(`Keeping root ${booted}`, [wordsOf(answer) || `Root ${booted} is now the boot default.`]);
  } catch (error) {
    replacePage(refusal(`Root ${booted} was not kept`, error));
  }
}

async function doNotStartOther() {
  try {
    await change("recab.boot-other", { cancel: true });
    flash("The other root is not picked for the next boot.");
    readAgain();
  } catch (error) {
    bootFailure(error, false);
  }
}

async function pickOther(unchecked) {
  const s = data.status;
  try {
    const answer = await change("recab.boot-other", unchecked ? { unchecked: true } : {});
    const notes = answer && Array.isArray(answer.notes) ? answer.notes.filter((note) => note) : [];
    if (!notes.length) {
      flash(`Root ${s.other} starts at the next boot, once.`);
      readAgain();
      return;
    }
    // What recab noted about the other root is said before going back.
    succeeded(`Starting root ${s.other} at the next boot`, [
      `Root ${s.other} starts at the next boot, once. ${rollbackPromise(s.booted)}`,
      ...notes,
    ]);
  } catch (error) {
    bootFailure(error, unchecked);
  }
}

function bootFailure(error, unchecked) {
  const s = data.status;
  const other = s ? s.other : "the other root";
  const text = refusalText(error) || "recab stopped without saying why.";
  const code = Number(error && error.code);
  if (code === 20) {
    // The firmware variables cannot be changed here: recab's words say how to pick it in the boot menu.
    replacePage(refusal(`Root ${other} cannot be picked from here`, error));
    return;
  }
  if (code === 21 && String(text).includes("--unchecked") && !unchecked) {
    const offers = [];
    if (s && s.other_bootable) offers.push(button("Pick anyway", { onPress: () => askPickAnyway() }));
    offers.push(button(`Make root ${other} a copy`, { onPress: () => askCopy() }));
    replacePage(refusal(`Root ${other} should not be started`, error, offers, `Root ${other} should not be started`));
    return;
  }
  replacePage(refusal("It stopped", error));
}

async function askPickAnyway() {
  const s = data.status;
  const problems = Array.isArray(s.other_problems) ? s.other_problems : [];
  const happens = [
    problems.length
      ? `The checks of root ${s.other} found: ${problems.join("; ")}`
      : `The checks of root ${s.other} at this boot found a problem.`,
    `Root ${s.other} is picked for the next start, once, without checking it again.`,
    rollbackPromise(s.booted),
    `Making root ${s.other} a copy of root ${s.booted} fixes the problems instead.`,
    await adminLine(),
  ];
  replacePage(
    before({
      title: `Start root ${s.other} at the next boot although its checks found a problem?`,
      happens,
      command: "recab boot-other --unchecked --json",
      go: `Pick root ${s.other} anyway`,
      onGo: () => pickOther(true),
      onCancel: () => show(),
    }),
  );
}

async function askRestartQuestion() {
  const s = data.status;
  replacePage(
    await askRestart(
      { starts: startsNext(s), nextOnce: Boolean(s.next_boot_once) },
      { onGo: () => restartNow(replacePage, () => show()), onCancel: () => show() },
    ),
  );
}

// `version` is installed into the other root; `discard` overwrites a root that
// was changed by hand.
async function askRelease(version, { reinstall = false, discard = false } = {}) {
  const s = data.status;
  const other = s.other;
  const booted = s.booted;
  const { state } = releaseState(data.known);
  const download = reinstall || state.version !== version ? 0 : state.downloadBytes;
  const partly = !reinstall && state.version === version && state.unfinished.length > 0;
  const shown = version || "the release";
  const happens = [];
  if (discard) {
    happens.push(`Root ${other} was changed after recab or Recipe last wrote it. Those changes are lost. 'recab compare' lists them.`);
  } else if (reinstall) {
    happens.push(`This computer already runs release ${shown}. It is downloaded, checked and installed again.`);
  } else if (partly) {
    happens.push(
      `The system itself is release ${shown} already. ${unfinishedWords(state.unfinished)} What is missing is downloaded and checked.`,
    );
  } else if (download > 0) {
    happens.push(`Release ${shown} is downloaded (${bytes(download)}) and checked.`);
  } else {
    happens.push(`Release ${shown} is downloaded and checked.`);
  }
  happens.push("Your settings in /etc are saved first, so they can be restored if the new release does not suit them.");
  happens.push(
    `Root ${other} is overwritten with a fresh copy of root ${booted}, and release ${shown} is installed into it.`,
  );
  happens.push(
    `Programs for everyone come along with the copy. Programs waiting only in root ${other} are written into it again. ` +
      "Changes made there by hand are lost.",
  );
  if (discard) {
    if (s.other_holds === "previous") {
      happens.push(`Root ${other} holds the previous system. After this there is no previous system to start.`);
    }
  } else {
    happens.push(...otherRootFacts());
  }
  happens.push(`Root ${booted} is not changed.`);
  happens.push(
    `At the end root ${other} is picked for the next start, once. Where the firmware settings cannot be ` +
      "changed, you choose it in the boot menu instead; the end of the update says how.",
  );
  happens.push(rollbackPromise(booted));
  if (waitsForKeep(s)) {
    happens.push(`Root ${booted} is not kept yet: recab refuses to write root ${other} until you keep root ${booted}.`);
  }
  happens.push(await adminLine());
  const flags = `${reinstall ? "--reinstall " : ""}${discard ? "--discard-changes " : ""}`;
  replacePage(
    before({
      title: discard
        ? `Discard the changes made to root ${other} by hand?`
        : reinstall
          ? `Reinstall release ${shown} into the other root?`
          : partly
            ? `Finish installing release ${shown}?`
            : `Install release ${shown} into the other root?`,
      happens,
      command: `recab update ${flags}--stop-on-stdin-close --json`,
      go: discard
        ? `Discard the changes and install ${shown}`
        : reinstall
          ? `Reinstall release ${shown}`
          : partly
            ? "Finish the update"
            : `Install release ${shown}`,
      onGo: () => startRelease({ ...(reinstall ? { reinstall: true } : {}), ...(discard ? { discard: true } : {}) }),
      onCancel: () => show(),
    }),
  );
}

async function startRelease(args) {
  try {
    const answer = await change("recab.update", args);
    if (answer && answer.run) go(`/run/${answer.run}`);
  } catch (error) {
    replacePage(refusal("The update did not start", error));
  }
}

async function askReset(path) {
  const shown = `/etc/${etcRelative(path)}`;
  replacePage(
    before({
      title: `Reset ${shown}?`,
      happens: [
        `At the next restart your change to ${shown} is taken away, and what the root ships is used again.`,
        "Your version is not deleted: it is set aside in /var/lib/recab/etc/set-aside/.",
        "Nothing changes before the next restart. It takes effect at the next restart, whichever root starts.",
        await adminLine(),
      ],
      command: `recab settings reset ${path}`,
      go: "Reset at the next restart",
      onGo: () => request("recab.settings-reset", { path }, `Resetting ${shown} at the next restart`),
      onCancel: () => show(),
    }),
  );
}

async function askRestore(name, version, path) {
  replacePage(
    before({
      title: `Restore the settings saved before ${version}?`,
      happens: [
        path
          ? `At the next restart the settings in /etc are put back as they were before ${version} was installed (saved in ${path}).`
          : `At the next restart the settings in /etc are put back as they were before ${version} was installed.`,
        "You give up every change to settings made since that update. A password changed after it is the old one again.",
        "The settings you have now are not deleted: at that restart they are set aside in /var/lib/recab/etc/set-aside/, where they can be read.",
        "Nothing changes before the next restart. It takes effect at the next restart, whichever root starts.",
        await adminLine(),
      ],
      command: `recab settings restore ${name} --yes`,
      go: "Restore at the next restart",
      onGo: () => request("recab.settings-restore", { name }, `Restoring the settings saved before ${version}`),
      onCancel: () => show(),
    }),
  );
}

async function request(op, args, title) {
  try {
    const answer = await change(op, args);
    succeeded(title, [wordsOf(answer), "It takes effect at the next restart."]);
  } catch (error) {
    replacePage(refusal("It stopped", error));
  }
}

// ---------------------------------------------------------------- the page

export const page = {
  path: "/roots",

  async read() {
    // A system with one root has no two roots to show.
    const who = await quiet(hello());
    if (who && Number(who.roots) === 1) {
      go("/updater");
      return { gone: true };
    }
    const into = { status: null, problem: null, permission: false, known: null, knownProblem: null, last: null, hidden: null };
    const about = await quiet(ask("system.about"));
    const bootedAt = about && about.uptime_secs > 0 ? Date.now() / 1000 - about.uptime_secs : 0;
    await Promise.all([
      ask("release.known").then(
        (answer) => {
          into.known = answer;
        },
        (error) => {
          into.knownProblem = error;
        },
      ),
      ask("recab.status").then(
        (answer) => {
          into.status = answer;
        },
        (error) => {
          into.problem = error;
          into.permission =
            error.kind === "needs-admin" || error.kind === "not-allowed" || /Permission denied/.test(error.text || "");
        },
      ),
      readPast(into, bootedAt),
    ]);
    const status = into.status;
    if (status && status.available === false) {
      into.problem = {
        kind: "failed",
        text: status.why || "recab, which reads the two roots, is not on this system.",
      };
      into.status = null;
    } else if (status) {
      const schema = status.schema_version;
      if (Number(schema) !== 12) {
        const text = `recab answered in a form recweb does not know (schema ${schema === undefined || schema === null ? "missing" : schema}; it reads schema 12).`;
        into.problem = { kind: "refused", text };
        into.status = null;
      } else if (!status.booted || !status.other) {
        into.problem = { kind: "failed", text: "recab did not say which root is booted and which is the other." };
        into.status = null;
      }
    }
    return into;
  },

  draw(next, params) {
    data = next || {};
    root = stack();
    if (data.gone) {
      root.append(dim("Taking you to the Updater…"));
      return root;
    }
    show();
    // The page before reinstalling the release a finished update said is up to date.
    if (data.status && params && params.reinstall) askRelease(String(params.reinstall), { reinstall: true });
    return root;
  },

  leave() {},
};
