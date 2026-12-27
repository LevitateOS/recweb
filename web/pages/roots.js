// A and B, the two roots: what differs between them, what can be done about
// it, the release of the other one and the settings of both. The Recab app is
// the reference for what is said, in what order, and when a button is there;
// every state of `gui/recab/fixtures/recab` has its page here.
//
// Two things are other than in the app, because this is a page and often of a
// computer far away: a release, a restart and the other changes but the copy
// have a page before them with what happens and the command, and the page
// before a restart says who is signed in and that this page waits for the
// server.

import { ask, askAsAdmin, change, hello, runs } from "../api.js";
import { el } from "../kit/dom.js";
import { button, copyForAgent, head, panel, problem, say, stack } from "../kit/panel.js";
import { before } from "../kit/before.js";
import {
  askRestart,
  releaseCard,
  releaseState,
  restartNow,
  rootsRunWords,
  unfinishedWords,
  whatRunSaid,
  whenText,
} from "../kit/release.js";
import { showUnit } from "./logs.js";
import {
  bands,
  changeKey,
  changeName,
  changeRow,
  changesOf,
  changesWords,
  copyUnfinished,
  eachWithoutCommands,
  fileLines,
  goesBackByItself,
  holdsRelease,
  namesCommand,
  notDefault,
  readStatus,
  refusedForHealth,
  serviceName,
  startsNext,
  waiting,
  withoutCommands,
} from "../kit/roots.js";
import { adminLine } from "../kit/shell.js";
import { adminIsOn, flash, go, readAgain, setStatus } from "../kit/frame.js";
import { bytes, cap, list as names, quiet, refusalText } from "../kit/words.js";

const dim = (text) => say(text, "dim");
const row = (...children) => el("div", { class: "row" }, ...children);

// What was read, and the element it is drawn in.
let data = null;
let root = null;

// What the page shows: "list" (A and B), "copy" (what both changed, before a
// copy or a release), "warn" (what would be missing), or
// "question" (a page that nothing redraws).
let view = { kind: "list" };

// The search for changes made by hand: "idle", "running", "declined" (no
// password was given) or "failed".
let look = { state: "idle", said: "", done: null };
// The files of a group, which only the full search names; by change.
let full = new Map();
// The groups whose files are shown.
let open = new Set();
// The comparison of A and B for the settings that hide a shipped file: what it
// found ({ entries }), and the request while it runs.
let compared = null;
let comparing = null;

const status = () => data.status;
const booted = () => data.status.booted;
const other = () => data.status.other;
const mine = () => changesOf(data.status, booted());
const its = () => changesOf(data.status, other());

const usable = () => `You can keep using ${booted()}. ${other()} cannot be started until this is finished.`;

// ---------------------------------------------------------------- drawing

function put(...children) {
  root.replaceChildren(...children.filter(Boolean));
}

function draw() {
  if (!data.status) drawProblem();
  else if (view.kind === "warn") drawWarning();
  else if (view.kind === "copy") drawChoice();
  else if (view.kind === "list") drawList();
}

// A page that nothing redraws until the person leaves it.
function question(...children) {
  view = { kind: "question" };
  put(...children);
  window.scrollTo(0, 0);
}

// Back to A and B. An address that asked for a question is left with it.
function back() {
  view = { kind: "list" };
  if (location.hash.includes("?")) go("/roots");
  else draw();
}

function drawProblem() {
  if (data.permission) {
    // No fault: recab reads the boot entries, which this person may not.
    put(
      head("A and B"),
      say(
        "This page shows the two root partitions of this computer, A and B: the one you are using and the other one. " +
          "It asks for the administrator password to read them.",
      ),
      row(button("Read both roots", { main: true, onPress: readAsAdmin })),
    );
    return;
  }
  put(head("A and B could not be read"), problem(data.problem, () => readAgain()));
}

async function readAsAdmin() {
  try {
    await askAsAdmin("recab.changes");
  } catch (error) {
    if (error && error.kind === "cancelled") return;
    // The status says what is wrong itself.
  }
  readAgain();
}

function drawList() {
  setStatus(`You are using ${booted()}. It is locked, and ${other()} is open.`);
  const state = stateNow();
  put(
    head(state.title, state.body),
    bands(status()),
    ...state.notices,
    ...changesPanel(state),
    state.actions.length ? el("div", { class: "row foot" }, ...state.actions) : null,
    el("h2", {}, "Updates"),
    updates(),
    el("h2", { id: "settings" }, "Settings of both"),
    ...settings(),
  );
}

// A notice above the list. `warn`: something to look at.
function notice(title, lines, { warn = true, actions = [] } = {}) {
  return panel(title, { tone: warn ? "open" : "plain" }, ...lines.map((line) => say(line)), actions.length ? row(...actions) : null);
}

function changesPanel(state) {
  const changes = state.quiet ? [] : [...mine(), ...its()];
  if (!changes.length && look.state !== "running") {
    if (!state.empty) return [];
    return [panel("Nothing is different", {}, say(state.empty), dim(filesPlace()))];
  }
  const rows = changes.map((one) => {
    const where = `Only in ${one.root}`;
    if (one.kind !== "files") return changeRow(one, { where });
    const key = changeKey(one);
    const known = full.get(key) || one;
    const lines = fileLines(known);
    const shown = open.has(key) && lines.length > 0;
    return changeRow(one, {
      where,
      lines: shown ? lines : null,
      toggle: {
        label: shown ? "Hide" : "Show files",
        go: () => {
          if (!open.delete(key)) open.add(key);
          // Their names are not known yet: recab is asked for them.
          if (!lines.length) startLook();
          draw();
        },
      },
    });
  });
  if (look.state === "running") rows.push(el("div", { class: "r" }, waiting("Looking for changes made by hand…")));
  const section = el("section", { class: "panel rows", "aria-label": "What differs" }, ...rows);
  return [section, its().length || mine().length ? dim(filesPlace()) : null];
}

// The app opens a file manager here.
function filesPlace() {
  const s = status();
  return s.other_mount ? ["The files of ", other(), " are in ", el("span", { class: "m" }, s.other_mount), "."] : `${other()} is not mounted.`;
}

// ---------------------------------------------------------------- the state

// The title, the notices and the buttons of the state recab describes.
function stateNow() {
  const s = status();
  const B = booted();
  const O = other();
  const here = mine();
  const there = its();
  const startOlder = (main) => button(`Start ${O}…`, { main, onPress: () => warn("start") });
  const copy = (main) => button(`Copy ${B} to ${O}`, { main, onPress: () => startCopy() });

  if (data.going) {
    return {
      title: rootsRunWords(data.going, { booted: B, other: O }).title,
      body: usable(),
      notices: [],
      quiet: true,
      actions: [button("Show how far it is", { main: true, onPress: () => go(`/run/${data.going.id}`) })],
    };
  }

  if (s.startup === "held_back") {
    const units = Array.isArray(s.new_failures) ? s.new_failures : [];
    const title = units.length ? `${names(units.map(serviceName))} did not start` : "A service did not start";
    const words = `It did start on ${O}. All other services are running.`;
    return {
      title: `${B} is running, but not everything started`,
      body: `The next start goes back to ${O}, unless you keep ${B}.`,
      notices: [
        notice(title, [words], {
          actions: [
            button("Open its log", {
              onPress: () => {
                showUnit(units[0] || "");
                go("/logs");
              },
            }),
            copyForAgent(() => `${title} on root ${B}.\n${words} It did not happen on root ${O}. Failed units: ${units.join(", ")}.`),
          ],
        }),
      ],
      actions: [
        copy(false),
        button(`Keep ${B}`, { onPress: () => askKeep() }),
        button(`Restart into ${O}`, { main: true, onPress: () => askRestartInto({ pick: false }) }),
      ],
    };
  }

  const notices = noticesNow();
  const untouched = `${O} cannot be started until this is finished. ${B}, which you are using, is untouched.`;

  if (copyUnfinished(s) || s.other_bootable === false) {
    const what = s.unfinished === "recipe" ? "A change" : "A copy or update";
    return {
      title: `${O} is not finished`,
      body: `Copy ${B} to ${O} to finish it.`,
      notices: [notice(`${what} into ${O} did not finish`, [untouched]), ...notices],
      actions: [copy(true)],
    };
  }
  if (s.relation === "unknown") {
    const why = unknownWhy();
    return {
      title: "recab cannot tell how A and B compare",
      body:
        why ||
        `There is no record yet of when they were last the same. Copy ${B} to ${O} once, and recab can tell from then on.`,
      notices,
      actions: [startOlder(false), copy(true)],
    };
  }
  if (!here.length && !there.length) {
    if (look.state === "running") {
      return {
        title: `Looking at ${O}`,
        body: `recab compares the files of ${O} with how they were when A and B were last the same.`,
        notices,
        actions: [copy(false)],
      };
    }
    return {
      title: s.by_hand_checked ? "A and B are the same" : "A and B have the same programs",
      body: `You are using ${B}. Changes go into ${O}, so there is always one that works.`,
      notices,
      empty: s.by_hand_checked
        ? `Ask your AI for a change, or change files in ${O} yourself. Whatever is different shows up here.`
        : "",
      actions: [copy(false), button(`Put the newest release in ${O}`, { main: true, onPress: () => askRelease("") })],
    };
  }
  if (here.length && there.length) {
    return {
      title: "A and B each have changes the other does not",
      body: holdsRelease(there)
        ? `${O} holds another release, waiting to be started. Copying ${B} to ${O} removes that release.`
        : `Copying ${B} to ${O} can keep what only ${O} has.`,
      notices,
      actions: [startOlder(false), copy(true)],
    };
  }
  if (there.length) {
    return {
      title: `${O} has ${changesWords(there.length)} to try`,
      body: `Restart to use ${O}. ${goesBackByItself(O, B)}`,
      notices,
      actions: [copy(false), button(`Restart into ${O}`, { main: true, onPress: () => askRestartInto({ pick: true }) })],
    };
  }
  return {
    title: `${O} is older than ${B}`,
    body: `It is your way back, until you copy ${B} to it.`,
    notices,
    actions: [startOlder(false), copy(true)],
  };
}

// Why recab cannot tell how A and B compare: no record of the last copy, or a
// root that cannot be read. "" when recab gave no reason.
// recab's note for an unfinished change names a command to run again, which this page does not show.
const unknownWhy = () =>
  status().unfinished === "recipe" ? `A change into ${other()} did not finish.` : withoutCommands(status().relation_note);

function noticesNow() {
  const s = status();
  const B = booted();
  const O = other();
  const all = [];
  const aside = s.settings_set_aside;
  if (aside && aside.fstab) {
    all.push(
      notice("Your change to /etc/fstab was set aside", [
        `It was set aside ${aside.this_boot ? "at this start" : "at an earlier start"}: ${aside.fstab}.`,
        `Mounts belong to A and B each. Put the line into ${s.other_mount || "/run/recab/other"}/etc/fstab and restart into ${O}.`,
      ]),
    );
  }
  if ((s.unfinished === "recipe" && s.other_bootable) || (!s.unfinished && s.other_writing)) {
    all.push(
      notice(`A change into ${O} is not finished`, [
        `Recipe is still writing into ${O}, or was interrupted. Wait for it, or ask for the change again.`,
      ]),
    );
  }
  if (s.other_healthy === false) {
    const problems = eachWithoutCommands(s.other_problems);
    all.push(
      notice(`${O} should not be started`, [
        ...(problems.length ? problems : ["The checks at this start found a problem."]),
        `Copying ${B} to ${O} may fix this.`,
      ]),
    );
  }
  const notes = eachWithoutCommands(s.other_notes);
  if (notes.length) all.push(notice(`About ${O}`, notes, { warn: false }));
  if (notDefault(s)) {
    const starting = s.startup === "starting";
    all.push(
      notice(
        starting ? `${B} is still starting` : `The next start does not use ${B}`,
        [starting ? "When it has started well it stays. You can also keep it now." : `It goes back to ${s.boot_default || O}, unless you keep ${B}.`],
        { actions: [button(`Keep ${B}`, { onPress: () => askKeep() })] },
      ),
    );
  }
  if (s.next_boot_once === O) {
    all.push(
      notice(`${O} is used at the next start, once`, [], {
        warn: false,
        actions: [button(`Do not start ${O}`, { onPress: () => doNotStart() })],
      }),
    );
  }
  if (data.menu && holdsRelease(its())) {
    all.push(notice(`Release ${data.menu.version} is in ${O}`, [data.menu.words]));
  }
  const hidden = hiddenSettings();
  if (hidden.length) {
    const ships = compared ? "the system" : `release ${data.hidden.version}`;
    all.push(
      notice(
        hidden.length === 1
          ? `1 of your settings hides a file ${ships} ships`
          : `${hidden.length} of your settings hide files ${ships} ships`,
        ["You can use the original under Settings of both."],
        { actions: [button("Settings of both", { onPress: () => document.getElementById("settings").scrollIntoView() })] },
      ),
    );
  }
  if (!s.by_hand_checked && !s.unfinished && s.other_bootable && look.state !== "running") all.push(notLookedFor());
  return all;
}

function notLookedFor() {
  const again = button(look.state === "failed" ? "Try again" : "Look", { onPress: () => startLook() });
  if (look.state === "idle") {
    return notice("Changes made by hand were not looked for yet", adminIsOn() ? [] : ["It asks for the administrator password."], {
      warn: false,
      actions: [again],
    });
  }
  return notice("Changes made by hand were not looked for", [lookProblem()], {
    actions: [again, look.state === "failed" ? copyForAgent(() => look.said) : null].filter(Boolean),
  });
}

// ---------------------------------------------------------------- looking for changes made by hand

const lookProblem = () =>
  look.state === "declined" ? "The administrator password was not given." : "recab could not compare the files.";

// Compare the files. `auto`: the page does it by itself, which it does only
// while that asks for no password.
function startLook(auto = false) {
  if (look.state === "running") return;
  const shown = root;
  const task = { state: "running", said: "", done: null };
  look = task;
  task.done = (async () => {
    try {
      await comparing?.catch(() => {});
      const answer = await (auto ? ask("recab.changes", {}, { auto: true }) : askAsAdmin("recab.changes"));
      const { status: read, problem: wrong } = readStatus(answer && answer.status);
      if (!read) throw wrong;
      if (look !== task || root !== shown) return;
      take(read, answer);
      // It answered, but the files were not compared, and no unfinished change explains that.
      if (!read.by_hand_checked && !read.unfinished) look = { state: "failed", said: JSON.stringify(answer, null, 2), done: null };
      else look = { state: "idle", said: "", done: null };
    } catch (error) {
      if (look !== task) return;
      const declined = error && (error.kind === "cancelled" || error.kind === "needs-admin");
      look = { state: declined ? "declined" : "failed", said: refusalText(error), done: null };
    }
    if (root === shown && root.isConnected) draw();
  })();
}

// The status of the full answer, whose own list also names the files.
function take(read, answer) {
  data.status = read;
  full = new Map();
  if (!read.by_hand_checked) return;
  for (const one of Array.isArray(answer.changes) ? answer.changes : []) full.set(changeKey(one), one);
}

// recab does one thing at a time. What the person asks for starts when the
// search has ended.
async function afterLooking() {
  if (look.state !== "running" && !comparing) return;
  flash("recab is still reading A and B. This starts when it is done.");
  await look.done;
  await comparing?.catch(() => {});
}

// Which settings hide a file the system ships. recab reads both roots for it,
// which can take minutes, so only the person asks for it.
async function lookForHidden() {
  await afterLooking();
  // The page may have been left and drawn again meanwhile.
  const here = () => root.isConnected && view.kind === "list";
  comparing = askAsAdmin("recab.compare");
  draw();
  try {
    compared = { entries: (await comparing).hidden_settings };
    comparing = null;
    if (here()) draw();
  } catch (error) {
    comparing = null;
    if (here()) failure("A and B were not compared", error);
  }
}

// ---------------------------------------------------------------- the warning

// What would be missing is looked for again, and nothing but Cancel works
// before that list is complete.
function warn(what) {
  view = { kind: "warn", what };
  if (status().other_bootable) {
    if (look.state !== "running") startLook();
  } else {
    look = { state: "idle", said: "", done: null };
  }
  draw();
  window.scrollTo(0, 0);
}

function drawWarning() {
  const s = status();
  const B = booted();
  const O = other();
  const listed = mine();
  const looking = look.state === "running";
  const failed = look.state === "declined" || look.state === "failed";
  const off = looking || failed;
  const title = s.relation === "unknown" ? `${O} may be older than ${B}` : `${O} is older than ${B}`;
  const body = listed.length
    ? `These are in ${B}, but not in ${O}. If you start ${O} now, you will not have them until you go back to ${B}.`
    : s.relation === "unknown"
      ? `recab cannot list what ${O} lacks. ${unknownWhy()}`
      : `If you start ${O} now, you use it until you go back to ${B}.`;
  const actions = [
    button(`Start the older ${O}`, { off, onPress: () => askRestartInto({ pick: true, older: true }) }),
    button(`Copy ${B} to ${O} first`, { main: true, off, onPress: () => startCopy() }),
  ];

  const rows = listed.map((one) => el("div", { class: "r ch" }, ...changeRow(one, {}).childNodes));
  if (looking) rows.push(el("div", { class: "r" }, waiting("Looking for changes made by hand…")));
  if (failed) {
    rows.push(
      el(
        "div",
        { class: "r" },
        say(lookProblem()),
        row(
          button("Look again", {
            onPress: () => {
              startLook();
              draw();
            },
          }),
          look.state === "failed" ? copyForAgent(() => `${lookProblem()}\n\n${look.said}`) : null,
        ),
      ),
    );
  }

  // The question's heading takes the focus once, not at every redraw.
  const heading = el("h1", { tabindex: "-1" }, title);
  const first = !view.shown;
  view.shown = true;
  put(
    el("div", { class: "hd" }, el("div", {}, heading, el("p", {}, body))),
    rows.length ? el("section", { class: "panel rows open", "aria-label": "What you would not have" }, ...rows) : null,
    off ? dim("You can choose when the list is complete.") : null,
    el("div", { class: "row foot" }, button("Cancel", { onPress: () => back() }), ...actions),
  );
  if (first) heading.focus({ preventScroll: true });
}

// ---------------------------------------------------------------- the copy

// The one Copy button: recab is asked what the copy would do, and the page
// asks only about what both changed.
async function startCopy() {
  // What was chosen for a copy that was cut off is kept by recab.
  if (copyUnfinished(status())) await runCopy({}, null);
  else await planCopy(null);
}

// `release` is null for a copy, or { version, reinstall } for a release, which
// begins with the same copy.
async function planCopy(release) {
  const asked = { kind: "copy", release, plan: null, clashes: [], picks: new Map(), open: new Set() };
  view = asked;
  draw();
  window.scrollTo(0, 0);
  await afterLooking();
  const title = release ? "The update is not possible" : "The copy is not possible";
  let answer;
  try {
    answer = await askAsAdmin("recab.copy-plan");
  } catch (error) {
    // Cancelled while recab was still reading: the answer is not wanted.
    if (view !== asked) return;
    view = { kind: "list" };
    failure(title, error);
    return;
  }
  if (view !== asked || !root.isConnected) return;
  if (!answer || !answer.into || !answer.from || !Array.isArray(answer.items)) {
    view = { kind: "list" };
    failure(title, { text: "recab did not say what copying would do. Update the system, then open this page again." });
    return;
  }
  asked.clashes = (answer.clashes || []).map((clash) => String(clash.id));
  const clashes = new Map((answer.clashes || []).map((clash) => [clash.id, clash]));
  const seen = new Set();
  asked.plan = answer.items
    // A clash is in the list once, though each root has its own change.
    .filter((item) => item.fate !== "clash" || (!seen.has(item.id) && seen.add(item.id)))
    .map((item) => ({ ...item, clash: clashes.get(item.id) || {} }));
  if (asked.clashes.length) {
    draw();
    return;
  }
  // Nothing to ask.
  view = { kind: "list" };
  draw();
  if (release) await confirmRelease(release);
  else await runCopy({}, asked);
}

// `args` is {} (as recab plans it), or take_a and take_b.
async function goOn(release, args, asked) {
  if (release) {
    await start("recab.update", { ...(release.reinstall ? { reinstall: true } : {}), ...args }, "The update did not start");
  } else await runCopy(args, asked);
}

async function runCopy(args, asked) {
  // For the page of the run: a release that the copy removes, and the programs
  // it may fail to put back, which that page offers to leave out.
  const programs = ((asked && asked.plan) || [])
    .filter((item) => item.kind === "package" && item.fate !== "copied" && item.fate !== "same")
    .map((item) => ({ id: item.id, name: item.name }));
  try {
    sessionStorage.setItem("recweb.copy", JSON.stringify({ release: holdsRelease(its()), programs }));
  } catch {
    // Without it "Finish copying" is still there.
  }
  await start("recab.copy", args, "The copy did not start");
}

const pickOf = (item) => view.picks.get(item.id) || booted();

// The ids whose side was chosen, by root, as the rows take them.
function takes(asked) {
  const chosen = { A: [], B: [] };
  for (const id of asked.clashes) chosen[asked.picks.get(id) || booted()].push(id);
  return {
    ...(chosen.A.length ? { take_a: chosen.A } : {}),
    ...(chosen.B.length ? { take_b: chosen.B } : {}),
  };
}

function command(release, args) {
  const words = ["A", "B"].flatMap((letter) =>
    (args[`take_${letter.toLowerCase()}`] || []).map(
      (id) => `--take ${letter} ${/^[\w@%+=:,./-]+$/.test(id) ? id : `'${id.replaceAll("'", "'\\''")}'`}`,
    ),
  );
  const line = release
    ? ["recab update", ...words, release.reinstall ? "--reinstall" : "", "--stop-on-stdin-close --json"]
    : ["recab copy", ...words, "--machine-events --stop-on-stdin-close"];
  return el("span", { class: "m" }, `sudo ${line.filter(Boolean).join(" ")}`);
}

function drawChoice() {
  const B = booted();
  const O = other();
  const asked = view;
  const { release } = asked;
  const cancel = button("Cancel", { onPress: () => back() });
  if (!asked.plan) {
    put(
      head("Looking at A and B", "recab looks at what each one has before anything is written."),
      bands(status()),
      el("section", { class: "panel" }, waiting("Looking at what goes where…")),
      el("div", { class: "row foot" }, cancel),
    );
    return;
  }
  const facts = release ? releaseFacts(release) : [usable()];
  const words = release ? `Put the release in ${O}` : `Copy ${B} to ${O}`;
  // recab cannot tell what the other one has of its own: one question.
  if (asked.clashes.includes("root")) {
    const args = { [`take_${B.toLowerCase()}`]: ["root"] };
    put(
      head(`Overwrite ${O}?`, `recab cannot tell what ${O} has of its own. Copying ${B} to ${O} overwrites what is in ${O}.`),
      bands(status()),
      panel("What happens", {}, ...facts.map((line) => say(line)), say(["The command: ", command(release, args)])),
      el("div", { class: "row foot" }, cancel, button(`Overwrite ${O}`, { main: true, onPress: () => goOn(release, args, asked) })),
    );
    return;
  }
  const count = { full: 0, ring: 0 };
  for (const item of asked.plan) {
    const own = item.fate === "put_back" || (item.fate === "clash" && pickOf(item) !== B);
    count[own ? "ring" : "full"] += 1;
  }
  const where = { put_back: `Only in ${O}`, copied: `Copied from ${B}`, same: "The same in both" };
  const clashes = asked.plan.filter((item) => item.fate === "clash");
  const rest = ["put_back", "copied", "same"].flatMap((fate) =>
    asked.plan.filter((item) => item.fate === fate).map((item) => changeRow(item, { where: where[fate] })),
  );
  put(
    head(`${B} and ${O} changed the same thing`, `Keep one of each. The rest of what ${O} has of its own stays.`),
    bands(status(), count),
    clashes.length ? el("section", { class: "panel rows", "aria-label": "Changed in both" }, ...clashes.map((item) => clashRow(item))) : null,
    rest.length ? el("section", { class: "panel rows", "aria-label": "What goes into the other one" }, ...rest) : null,
    panel("What happens", {}, ...facts.map((line) => say(line)), say(["The command: ", command(release, takes(asked))])),
    el("div", { class: "row foot" }, cancel, button(words, { main: true, onPress: () => goOn(release, takes(asked), asked) })),
  );
}

// A side of a clash: a plain version or description, or an object with one of
// those and the lines that differ.
function sideOf(side) {
  if (typeof side === "string") return { words: side, lines: [] };
  const given = side || {};
  return {
    words: String(given.version || given.description || ""),
    lines: (Array.isArray(given.lines) ? given.lines : []).map(String),
  };
}

function clashRow(item) {
  const letters = [booted(), other()];
  const sides = letters.map((letter) => ({ letter, ...sideOf(item.clash[letter]) }));
  const name = changeName(item);
  const lines = sides.flatMap((side) => side.lines.map((line) => [side.letter, line]));
  const shown = view.open.has(item.id);
  const choices = el(
    "fieldset",
    { class: "keep" },
    el("legend", {}, "Keep one:", el("span", { class: "vh" }, ` ${name}`)),
    ...sides.map((side) => {
      const input = el("input", {
        type: "radio",
        name: `keep ${item.id}`,
        "data-pick": `${item.id} ${side.letter}`,
        onchange: () => {
          view.picks.set(item.id, side.letter);
          draw();
          for (const node of root.querySelectorAll("[data-pick]")) {
            if (node.dataset.pick === `${item.id} ${side.letter}`) node.focus({ preventScroll: true });
          }
        },
      });
      input.checked = pickOf(item) === side.letter;
      const words = item.by_hand || !side.words ? `from ${side.letter}` : `${side.words} from ${side.letter}`;
      return el("label", { class: "pick" }, input, el("span", {}, words));
    }),
  );
  return changeRow(item, {
    what: item.by_hand ? "changed by hand in both" : "changed in both",
    below: choices,
    lines: shown ? lines : null,
    toggle: lines.length
      ? {
          label: shown ? "Hide" : "Compare",
          go: () => {
            if (!view.open.delete(item.id)) view.open.add(item.id);
            draw();
          },
        }
      : null,
  });
}

// ---------------------------------------------------------------- the other changes

// Start a change that has a page of its own, and go there.
async function start(op, args, title) {
  await afterLooking();
  try {
    const answer = await change(op, args);
    if (answer && answer.run) {
      // A copy or a release changes what a comparison found.
      compared = null;
      go(`/run/${answer.run}`);
    }
  } catch (error) {
    failure(title, error);
  }
}

// What recab refused or could not do: the reason in this page's own words, its
// own words under Output, and what helps.
function failure(title, error, offers = []) {
  if (error && error.kind === "cancelled") {
    flash("The administrator password was not given. Nothing was changed.");
    draw();
    return;
  }
  const said = refusalText(error) || "recab stopped without saying why.";
  const command = error && error.command ? String(error.command) : "";
  const hidden = namesCommand(said);
  const words = cap(withoutCommands(said)) || "recab did not go on.";
  question(
    head(title),
    panel(
      "What recab said",
      { tone: "wrong" },
      say(hidden ? `${words} All of it is under Output.` : words),
      row(copyForAgent(() => [title, said, command].filter(Boolean).join("\n\n")), ...offers, button("Back", { onPress: () => readBack() })),
    ),
    hidden ? el("h2", {}, "Output") : null,
    hidden
      ? el(
          "pre",
          { class: "code", tabindex: "0", "aria-label": "Output" },
          ...[command && `$ ${command}`, ...said.split("\n")].filter(Boolean).map((line) => el("span", { class: "ln" }, line)),
        )
      : null,
  );
}

function readBack() {
  view = { kind: "list" };
  if (location.hash.includes("?")) go("/roots");
  else readAgain();
}

async function askKeep() {
  const s = status();
  const B = booted();
  const O = other();
  const units = Array.isArray(s.new_failures) ? s.new_failures : [];
  const happens = [`Every start uses ${B} from now on.`];
  if (s.startup === "held_back" && units.length) happens.push(`Keeping ${B} does not repair what did not start: ${names(units.map(serviceName))}.`);
  if (s.startup === "starting") happens.push(`${B} has not finished starting. It is kept whatever its start still shows.`);
  happens.push(await adminLine());
  question(
    before({
      title: `Keep ${B}?`,
      happens,
      command: "recab keep --json",
      go: `Keep ${B}`,
      onGo: () => keep(),
      onCancel: back,
    }),
  );
}

async function keep() {
  await afterLooking();
  try {
    await change("recab.keep");
  } catch (error) {
    failure(`${booted()} was not kept`, error);
    return;
  }
  flash(`${booted()} is kept.`);
  readBack();
}

async function doNotStart() {
  await afterLooking();
  try {
    await change("recab.boot-other", { cancel: true });
  } catch (error) {
    failure("It stopped", error);
    return;
  }
  flash(`${other()} is not used at the next start.`);
  readAgain();
}

// The page before a restart into the other root. `pick`: it is picked for one
// start first; without, it is what starts next anyway. Nothing is picked
// before the person presses Restart there.
async function askRestartInto({ pick, older = false, unchecked = false }) {
  const s = status();
  const O = other();
  const flags = `${unchecked ? "--unchecked " : ""}${older ? "--older " : ""}`;
  const problems = eachWithoutCommands(s.other_problems);
  question(
    await askRestart(
      {
        status: { ...s, next_boot_once: pick ? O : s.next_boot_once },
        title: `Restart into ${O}?`,
        note: [
          unchecked ? `${O} is started although its checks found a problem${problems.length ? `: ${problems.join(" ")}` : "."}` : "",
          pick || startsNext(s) === O ? goesBackByItself(O, booted()) : "",
        ],
        command: pick ? `recab boot-other ${flags}--json && sudo reboot` : "reboot",
        go: older ? `Start the older ${O}` : `Restart into ${O}`,
      },
      { onGo: () => restartInto({ pick, older, unchecked }), onCancel: back },
    ),
  );
}

async function restartInto({ pick, older, unchecked }) {
  const O = other();
  if (pick) {
    await afterLooking();
    try {
      await change("recab.boot-other", { ...(older ? { older: true } : {}), ...(unchecked ? { unchecked: true } : {}) });
    } catch (error) {
      const offers = [];
      if (refusedForHealth(error && error.code, refusalText(error))) {
        offers.push(
          button("Start it anyway…", { onPress: () => askRestartInto({ pick, older, unchecked: true }) }),
          button(`Copy ${booted()} to ${O}`, { onPress: () => startCopy() }),
        );
      }
      failure(Number(error && error.code) === 20 ? `${O} cannot be picked from here` : `${O} was not started`, error, offers);
      return;
    }
  }
  await restartNow(question, () => readBack());
}

// ---------------------------------------------------------------- the release

function updates() {
  const O = other();
  const card = releaseCard(data.known, {
    go: `Put release %1 into ${O}`,
    reinstall: true,
    off: Boolean(data.going),
    installedHere: installedInOther,
    onGo: (version, { reinstall }) => askRelease(version, { reinstall }),
  });
  if (data.known || !data.knownProblem) return card;
  return stack(card, dim(`What the automatic check found could not be read: ${data.knownProblem.text}`));
}

// The newer release is in the other root already: what to say instead of
// offering to install it again.
function installedInOther(version) {
  const there = its().some((one) => one.kind === "release" && one.to === version);
  return there ? `Release ${version} is already in ${other()}.` : "";
}

// What installing a release does, for the pages before it.
function releaseFacts({ version = "", reinstall = false }) {
  const { state } = releaseState(data.known);
  const known = !reinstall && version && state.version === version;
  const shown = version ? `Release ${version}` : reinstall ? "The release this computer runs" : "The newest release";
  const facts = [];
  if (reinstall) facts.push(`${shown} is downloaded, checked and installed again.`);
  else if (known && state.unfinished.length > 0) {
    facts.push(`The system itself is release ${version} already. ${unfinishedWords(state.unfinished)} What is missing is downloaded and checked.`);
  } else facts.push(`${shown} is downloaded${known && state.downloadBytes > 0 ? ` (${bytes(state.downloadBytes)})` : ""} and checked.`);
  facts.push(
    "Your settings are saved first, so they can be brought back.",
    `${other()} is copied from ${booted()}, and the release goes into it. ${booted()} is not changed.`,
    usable(),
    `${other()} is used at the next start, once. ${goesBackByItself(other(), booted())}`,
  );
  return facts;
}

async function askRelease(version, { reinstall = false } = {}) {
  const s = status();
  // A release is copied into the other root: what only it has is asked about
  // first.
  const nothingOfItsOwn = s.by_hand_checked && s.relation !== "unknown" && !its().length;
  if (copyUnfinished(s) || nothingOfItsOwn) await confirmRelease({ version, reinstall });
  else await planCopy({ version, reinstall });
}

async function confirmRelease({ version, reinstall }) {
  const O = other();
  const happens = releaseFacts({ version, reinstall });
  if (mine().length) happens.push(`The system from before, which ${O} is now, is gone.`);
  happens.push(await adminLine());
  const shown = version ? `release ${version}` : reinstall ? "the release" : "the newest release";
  question(
    before({
      title: reinstall ? `Reinstall ${shown} in ${O}?` : `Put ${shown} in ${O}?`,
      happens,
      command: `recab update ${reinstall ? "--reinstall " : ""}--stop-on-stdin-close --json`,
      go: reinstall ? "Reinstall it" : `Put the release in ${O}`,
      onGo: () => start("recab.update", reinstall ? { reinstall: true } : {}, "The update did not start"),
      onCancel: back,
    }),
  );
}

// ---------------------------------------------------------------- the settings

function etcRelative(path) {
  let relative = String(path || "");
  if (relative.startsWith("/etc/")) relative = relative.slice(5);
  return relative.replace(/^\/+/, "");
}

// What a setting is about, for the few a person knows by another name.
const KNOWN_SETTINGS = [
  ["ssh/", "Remote login"],
  ["NetworkManager/conf.d/wifi", "Wi-Fi"],
  ["NetworkManager/", "Network"],
  ["locale.conf", "Language"],
  ["vconsole.conf", "Keyboard"],
  ["localtime", "Time zone"],
  ["hostname", "Computer name"],
];

function settingName(relative) {
  const known = KNOWN_SETTINGS.find(([start]) => relative.startsWith(start));
  return known ? known[1] : relative.split("/").pop();
}

function hiddenSettings() {
  const found = compared || data.hidden;
  const entries = found && Array.isArray(found.entries) ? found.entries : [];
  return entries.filter((entry) => entry && entry.path);
}

function settingsPanel(label, rows, empty) {
  return el(
    "section",
    { class: "panel rows", "aria-label": label },
    ...(rows.length
      ? rows.map(({ name, words, button: press }) =>
          el("div", { class: "r need" }, el("div", {}, el("strong", {}, name), el("small", {}, words)), el("span", { class: "end" }, press)),
        )
      : [el("div", { class: "r" }, el("span", {}, empty))]),
  );
}

function settings() {
  const s = status();
  const { state, installed } = releaseState(data.known);
  const runs = {
    version: state.installedVersion || (installed ? installed.version : ""),
    serial: state.installedSerial || (installed ? installed.serial : 0),
  };
  const later = "Happens at the next start";
  const requests = (Array.isArray(s.settings_requests) ? s.settings_requests : []).map(String);
  const shown = new Set();
  // The button of a row, or null once its request waits for the next start.
  const press = (request, words, name, onPress) => {
    if (requests.includes(request)) {
      shown.add(request);
      return null;
    }
    const node = button(words, { off: Boolean(data.going), onPress });
    node.setAttribute("aria-label", `${words}: ${name}`);
    return node;
  };

  const saved = [];
  for (const point of Array.isArray(s.settings_save_points) ? s.settings_save_points : []) {
    const date = whenText(point.saved_at);
    const one = press(`restore ${point.name}`, "Bring back", `Saved by you, ${date}`, () => askRestore(point.name, date));
    saved.push({ name: "Saved by you", words: one ? date : later, button: one });
  }
  (Array.isArray(s.settings_saved) ? s.settings_saved : []).forEach((one, index) => {
    const serial = Number(one.serial || 0);
    const release = serial > 0 && serial === Number(runs.serial) && runs.version ? `release ${runs.version}` : `release serial ${serial}`;
    const name = index === 0 ? "Before the last release" : `Before ${release}`;
    const node = press(`restore ${one.name}`, "Bring back", name, () => askRestore(one.name, `${release} was installed`));
    saved.push({ name, words: node ? `Saved before ${release} was installed` : later, button: node });
  });

  const changed = hiddenSettings().map((entry) => {
    const relative = etcRelative(entry.path);
    const name = settingName(relative);
    const node = press(`reset ${relative}`, "Use the original", name, () => askReset(entry.path, relative));
    const how =
      entry.kind === "whiteout" ? " (you removed it)" : entry.kind === "opaque" ? " (your folder hides the files in it)" : "";
    return { name, words: node ? `${relative}${how}` : later, button: node };
  });

  const notes = [];
  const reason = withoutCommands(s.settings_reason);
  if (s.settings === "temporary") {
    notes.push(`This start uses the settings the system ships. Changes made now are lost at the next start.${reason ? ` ${reason}` : ""}`);
  } else if (s.settings === "locked") {
    notes.push(
      `The settings are locked at this start${reason ? `: ${reason}` : ""}. The accounts you made are not here. Restart; if they stay locked, ask your agent.`,
    );
  } else if (!s.settings) notes.push("This start did not say how the settings are kept.");
  const aside = s.settings_set_aside;
  const others = aside && Array.isArray(aside.paths) ? aside.paths.filter((path) => path !== "fstab").map((path) => `/etc/${etcRelative(path)}`) : [];
  if (others.length) {
    notes.push(
      `Set aside ${aside.this_boot ? "at this start" : "at an earlier start"}, because A and B each have their own: ${others.join(", ")}. They are in ${aside.folder}.`,
    );
  }
  for (const request of requests.filter((one) => !shown.has(one))) {
    notes.push(
      request.startsWith("reset ") ? `At the next start your change to /etc/${request.slice(6)} is taken away.` : `At the next start: ${request}`,
    );
  }

  return [
    say("A and B use the same settings. Starting the other one does not undo a setting, and does not bring back a deleted document."),
    ...notes.map((note) => panel("", { tone: "open" }, say(note))),
    el("h3", {}, "Saved settings"),
    settingsPanel("Saved settings", saved, "No settings are saved yet."),
    el("h3", {}, "Changed on this computer"),
    settingsPanel(
      "Changed on this computer",
      changed,
      compared
        ? "Nothing you changed hides a file the system ships."
        : data.updated
          ? "Nothing you changed hid a file the last release shipped."
          : `Not looked for yet. Putting a release into ${other()} looks for your settings that hide a file the system ships, and lists them here.`,
    ),
    comparing
      ? waiting("Comparing A and B. This can take minutes…")
      : row(button("Look", { off: Boolean(data.going), onPress: () => lookForHidden() })),
  ];
}

async function askReset(path, relative) {
  question(
    before({
      title: `Use the original of ${relative}?`,
      happens: [
        `Your version of ${relative} is set aside.`,
        "At the next start the file the system ships is used again. Your version is kept in /var/lib/recab/etc/set-aside, not deleted.",
        await adminLine(),
      ],
      command: `recab settings reset ${path}`,
      go: "Use the original",
      onGo: () => request("recab.settings-reset", { path }, "The setting was not changed"),
      onCancel: back,
    }),
  );
}

async function askRestore(name, since) {
  question(
    before({
      title: "Bring back the settings?",
      happens: [
        `Changes to settings since ${since} are given up, a changed password too.`,
        "This takes effect at the next start. The settings you have now are set aside, not deleted.",
        await adminLine(),
      ],
      command: `recab settings restore ${name} --yes`,
      go: "Bring back",
      onGo: () => request("recab.settings-restore", { name }, "The settings were not brought back"),
      onCancel: back,
    }),
  );
}

async function request(op, args, title) {
  await afterLooking();
  try {
    await change(op, args);
  } catch (error) {
    failure(title, error);
    return;
  }
  flash("It takes effect at the next start.");
  readBack();
}

// ---------------------------------------------------------------- reading

// What only the runs tell: a change of the two roots that is still going, and
// what the last update since this start said (the settings that hide a file of
// the release, and how to pick the other root where recab could not).
async function readRuns(into) {
  const seen = await quiet(runs());
  const listed = (Array.isArray(seen) ? seen : []).filter((one) => /^recab\.(copy|update)$/.test(one.op));
  into.going = listed.find((one) => one.running && !one.end) || null;
  const update = listed.find((one) => one.op === "recab.update" && one.end && Number(one.end.code) === 0);
  if (!update || (into.bootedAt && update.end.ended < into.bootedAt)) return;
  const events = await whatRunSaid(update.id);
  const last = (kind) => events.filter((event) => event.event === kind).pop() || null;
  const done = last("done");
  into.hidden = last("hidden_settings");
  into.updated = Boolean(done && !done.up_to_date);
  if (done && done.next_boot === "choose-in-menu") {
    into.menu = {
      version: done.version || "",
      words: withoutCommands(done.menu) || "It was not picked for the next start. Restart, and choose it in the boot menu.",
    };
  }
}

export const page = {
  path: "/roots",

  async read() {
    // A system with one root has no A and B to show.
    const who = await quiet(hello());
    if (who && Number(who.roots) === 1) {
      go("/updater");
      return { gone: true };
    }
    const into = {
      status: null,
      problem: null,
      permission: false,
      known: null,
      knownProblem: null,
      bootedAt: 0,
      going: null,
      hidden: null,
      updated: false,
      menu: null,
    };
    const about = await quiet(ask("system.about"));
    into.bootedAt = about && about.uptime_secs > 0 ? Date.now() / 1000 - about.uptime_secs : 0;
    await Promise.all([
      ask("release.known").then(
        (answer) => (into.known = answer),
        (error) => (into.knownProblem = error),
      ),
      ask("recab.status").then(
        (answer) => Object.assign(into, readStatus(answer)),
        (error) => {
          into.problem = error;
          into.permission =
            !adminIsOn() && (error.kind === "needs-admin" || error.kind === "not-allowed" || /Permission denied/.test(error.text || ""));
        },
      ),
      readRuns(into),
    ]);
    return into;
  },

  draw(next, params) {
    data = next || {};
    root = stack();
    if (data.gone) {
      root.append(dim("Taking you to the Updater…"));
      return root;
    }
    view = { kind: "list" };
    look = { state: "idle", said: "", done: null };
    // The same for one that was started elsewhere.
    if (data.going) compared = null;
    if (!data.status) {
      draw();
      return root;
    }
    if (!data.status.by_hand_checked) full = new Map();
    const wanted = (params && params.ask) || "";
    if (wanted === "release") {
      draw();
      askRelease(String(params.version || ""), { reinstall: Boolean(params.reinstall) });
    } else {
      // Looked for without being asked only while that needs no password.
      if (adminIsOn() && !data.going && !data.status.by_hand_checked && !data.status.unfinished) startLook(true);
      draw();
    }
    return root;
  },

  // A question or a choice is not thrown away by a reading of its own.
  holds: () => view.kind !== "list" || look.state === "running" || Boolean(comparing),

  leave() {
    view = { kind: "list" };
  },

  forget() {
    full = new Map();
    open = new Set();
    compared = null;
  },
};
