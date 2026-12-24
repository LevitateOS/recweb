// A and B, the two roots: what differs between them, what can be done about
// it, the release of the other one and the settings of both. The Recab app is
// the reference for what is said, in what order, and when a button is there;
// every state of `gui/recab/fixtures/recab` has its page here.
//
// Two things are other than in the app, because this is a page and often of a
// computer far away: whatever overwrites or restarts has a page before it with
// what happens and the command, and the page before a restart says who is
// signed in and that this page waits for the server.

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
import {
  bands,
  changeKey,
  changeName,
  changeRow,
  changesOf,
  changesWords,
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
  waitsForKeep,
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

// What the page shows: "list" (A and B), "moment" (when to copy), "combine"
// (its plan), "warn" (what would be missing or lost), or "question" (a page
// that nothing redraws).
let view = { kind: "list" };

// The search for changes made by hand: "idle", "running", "declined" (no
// password was given) or "failed".
let look = { state: "idle", said: "", done: null };
// The files of a group, which only the full search names; by change.
let full = new Map();
// The groups whose files are shown.
let open = new Set();
// The choice of when to copy, before "OK".
let moment = "";
// The person asked to choose the moment, or kept the booted root just now.
let momentAsked = false;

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
  else if (view.kind === "combine") drawCombine();
  else if (view.kind === "moment") drawMoment();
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
  const off = waitsForKeep(s);
  const startOlder = (main) => button(`Start ${O}…`, { main, onPress: () => warn("start") });
  const copyOver = (main) => button(`Copy ${B} over ${O}…`, { main, off, onPress: () => warn("drop") });
  const copyNow = (words) => button(words, { main: true, off, onPress: () => askCopy() });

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
            button("Open its log", { onPress: () => go("/logs") }),
            copyForAgent(() => `${title} on root ${B}.\n${words} It did not happen on root ${O}. Failed units: ${units.join(", ")}.`),
          ],
        }),
      ],
      actions: [
        button(`Keep ${B}`, { onPress: () => askKeep() }),
        button(`Restart into ${O}`, { main: true, onPress: () => askRestartInto({ pick: false }) }),
      ],
    };
  }

  const notices = noticesNow();
  const untouched = `${O} cannot be started until this is finished. ${B}, which you are using, is untouched.`;

  if (s.unfinished === "combine") {
    return {
      title: `Combining into ${O} did not finish`,
      body: `Finish it, or give it up by copying ${B} over ${O}.`,
      notices: [notice(`The changes of ${O} are saved`, [untouched]), ...notices],
      actions: [copyOver(false), button("Finish combining", { main: true, off, onPress: () => askFinishCombine() })],
    };
  }
  if (s.other_bootable === false) {
    const what = s.unfinished === "recipe" ? "A change" : "A copy or update";
    return {
      title: `${O} is not finished`,
      body: `Copy ${B} to ${O} to finish it.`,
      notices: [notice(`${what} into ${O} did not finish`, [untouched]), ...notices],
      actions: [copyNow(`Copy ${B} to ${O} now`)],
    };
  }
  if (s.relation === "unknown") {
    return {
      title: "recab cannot tell how A and B compare",
      body: `${unknownWhy()} ${
        there.length
          ? `What it knows to be only in ${O} is listed below. Look at that first: copying ${B} over ${O} drops it.`
          : `Copying ${B} over ${O} drops what only ${O} has, and recab cannot list that. Look at the files of ${O} first.`
      }`,
      notices,
      actions: [startOlder(false), copyOver(true)],
    };
  }
  if (!here.length && !there.length) {
    if (look.state === "running") {
      return {
        title: `Looking at ${O}`,
        body: `recab compares the files of ${O} with how they were when A and B were last the same.`,
        notices,
        actions: [],
      };
    }
    return {
      title: s.by_hand_checked ? "A and B are the same" : "A and B have the same programs",
      body: `You are using ${B}. Changes go into ${O}, so there is always one that works.`,
      notices,
      empty: s.by_hand_checked
        ? `Ask your AI for a change, or change files in ${O} yourself. Whatever is different shows up here.`
        : "",
      actions: [button(`Put the newest release in ${O}`, { main: true, off, onPress: () => askRelease("") })],
    };
  }
  if (here.length && there.length) {
    const release = holdsRelease(there);
    return {
      title: "A and B each have changes the other does not",
      body: release
        ? `${O} holds another release. To combine them, start ${O} and combine there.`
        : `${O} was changed before it was made the same as ${B}. Combine them to lose nothing.`,
      notices,
      actions: [
        copyOver(false),
        startOlder(release),
        release ? null : button("Combine them…", { main: true, off, onPress: () => startCombine() }),
      ].filter(Boolean),
    };
  }
  if (there.length) {
    return {
      title: `${O} has ${changesWords(there.length)} to try`,
      body: `Restart to use ${O}. ${goesBackByItself(O, B)}`,
      notices,
      actions: [
        button("Undo the changes…", { off, onPress: () => warn("drop") }),
        button(`Restart into ${O}`, { main: true, onPress: () => askRestartInto({ pick: true }) }),
      ],
    };
  }
  return {
    title: `${O} is older than ${B}`,
    body: `It is your way back. ${copyMoment()}`,
    notices,
    actions: [
      startOlder(false),
      button("Choose another moment…", {
        onPress: () => {
          view = { kind: "moment", asked: true };
          moment = "";
          draw();
        },
      }),
      copyNow(`Copy ${B} to ${O} now`),
    ],
  };
}

// Why recab cannot tell how A and B compare: no record of the last copy, or a
// root that cannot be read. Its commands are what the buttons here do.
// recab's note for an unfinished change names a command to run again, which this page does not show.
const unknownWhy = () =>
  status().unfinished === "recipe"
    ? `A change into ${other()} did not finish.`
    : withoutCommands(status().relation_note) || "recab did not say why.";

// When the booted root is copied over the older one.
function copyMoment() {
  const when = status().copy_when || {};
  if (when.mode !== "days") return `${booted()} is copied to it right before the next change.`;
  const due = Date.parse(when.due || "");
  const days = Number.isFinite(due) ? Math.max(1, Math.ceil((due - Date.now()) / 86400000)) : Number(when.days) || 1;
  return `In ${days === 1 ? "1 day" : `${days} days`}, ${booted()} is copied to it.`;
}

function noticesNow() {
  const s = status();
  const B = booted();
  const O = other();
  const keepFirst = waitsForKeep(s);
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
        `Recipe is still writing into ${O}, or was interrupted. What it wrote stays; copying ${B} to ${O} overwrites it.`,
      ]),
    );
  }
  if (s.other_healthy === false) {
    const problems = eachWithoutCommands(s.other_problems);
    all.push(
      notice(
        `${O} should not be started`,
        [...(problems.length ? problems : ["The checks at this start found a problem."]), `Copying ${B} to ${O} fixes this.`],
        { actions: [button(`Copy ${B} to ${O}…`, { off: keepFirst, onPress: () => warn("drop") })] },
      ),
    );
  }
  const notes = eachWithoutCommands(s.other_notes);
  if (notes.length) all.push(notice(`About ${O}`, notes, { warn: false }));
  if (notDefault(s)) {
    const starting = s.startup === "starting";
    all.push(
      notice(
        starting ? `${B} is still starting` : `The next start does not use ${B}`,
        [
          starting
            ? "When it has started well it stays. You can also keep it now."
            : `It goes back to ${s.boot_default || O}, unless you keep ${B}.`,
          `Nothing is written into ${O} before ${B} is kept.`,
        ],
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
    const version = data.hidden.version;
    all.push(
      notice(
        hidden.length === 1
          ? `1 of your settings hides a file release ${version} ships`
          : `${hidden.length} of your settings hide files release ${version} ships`,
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
  if (look.state !== "running") return;
  flash("recab is still looking for changes made by hand. This starts when it is done.");
  await look.done;
}

// ---------------------------------------------------------------- the warning

// What would be missing ("start") or lost ("drop": a copy over the other root;
// "release": a release, which begins with that copy) is looked for again, and
// nothing but Cancel works before that list is complete.
function warn(what, more = {}) {
  view = { kind: "warn", what, ...more };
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
  const starting = view.what === "start";
  const release = view.what === "release";
  const listed = starting ? mine() : its();
  const looking = look.state === "running";
  const failed = look.state === "declined" || look.state === "failed";
  const off = looking || failed;
  let title;
  let body;
  let command = "";
  const actions = [];

  if (starting) {
    const fork = mine().length > 0 && its().length > 0;
    title = s.relation === "unknown" ? `${O} may be older than ${B}` : `${O} is older than ${B}`;
    body = listed.length
      ? `These are in ${B}, but not in ${O}. If you start ${O} now, you will not have them until you go back to ${B}.`
      : s.relation === "unknown"
        ? `recab cannot list what ${O} lacks. ${unknownWhy()}`
        : `If you start ${O} now, you use it until you go back to ${B}.`;
    const first = fork
      ? holdsRelease(its())
        ? null // combining is done after the start
        : button("Combine them first…", { main: true, off: off || waitsForKeep(s), onPress: () => startCombine() })
      : s.relation === "unknown"
        ? button(`Copy ${B} over ${O} first…`, { main: true, off: off || waitsForKeep(s), onPress: () => warn("drop") })
        : button(`Copy ${B} to ${O} first`, { main: true, off: off || waitsForKeep(s), onPress: () => askCopy() });
    actions.push(button(`Start the older ${O}`, { off, onPress: () => askRestartInto({ pick: true, older: true }) }), first);
  } else {
    title = `${O} loses its own changes`;
    body = release
      ? `${O} is copied from ${B} before the release goes in. These are gone from ${O} afterwards.`
      : s.unfinished === "combine"
        ? `The combine is given up. The changes of ${O} that were saved for it are gone, and ${O} becomes the same as ${B}.`
        : `${O} becomes the same as ${B}. These are gone from ${O} afterwards.`;
    if (listed.length && s.relation === "unknown") {
      body += ` There may be more that only ${O} has. ${unknownWhy()}`;
    } else if (!listed.length && !looking && s.unfinished !== "combine") {
      if (s.relation === "unknown") {
        body = `${O} becomes the same as ${B}. What only ${O} has is gone afterwards, and recab cannot list it. ${unknownWhy()} Look at the files of ${O} first.`;
      } else if (!off) {
        title = `${O} has no changes of its own`;
        body = release ? `${O} is copied from ${B} before the release goes in.` : `${O} becomes the same as ${B}.`;
      }
    }
    command = release
      ? `recab update ${view.reinstall ? "--reinstall " : ""}--discard-changes --stop-on-stdin-close --json`
      : "recab copy --discard-changes --machine-events --stop-on-stdin-close";
    actions.push(
      button(release ? `Put the release in ${O}` : `Copy ${B} over ${O}`, {
        main: true,
        off,
        onPress: () =>
          release
            ? start("recab.update", { discard: true, ...(view.reinstall ? { reinstall: true } : {}) }, "The update did not start")
            : start("recab.copy", { discard: true }, "The copy did not start"),
      }),
    );
  }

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
    rows.length ? el("section", { class: "panel rows open", "aria-label": starting ? "What you would not have" : "What is lost" }, ...rows) : null,
    off ? dim("You can choose when the list is complete.") : null,
    command
      ? panel("What happens", {}, ...(release ? releaseFacts(view) : [usable()]).map((line) => say(line)), say(["The command: ", el("span", { class: "m" }, `sudo ${command}`)]))
      : null,
    el("div", { class: "row foot" }, button("Cancel", { onPress: () => back() }), ...actions),
  );
  if (first) heading.focus({ preventScroll: true });
}

// ---------------------------------------------------------------- when to copy

// The start this browser has answered for: asked by itself once per start.
const ANSWERED = "recweb.copy-when-answered";
const SAME_START = 60;

function answered() {
  try {
    const at = Number(localStorage.getItem(ANSWERED));
    return !data.bootedAt || Math.abs(at - data.bootedAt) < SAME_START;
  } catch {
    return true;
  }
}

function setAnswered() {
  try {
    localStorage.setItem(ANSWERED, String(Math.round(data.bootedAt)));
  } catch {
    // This browser keeps nothing: it asks again at the next reading.
  }
}

// After the start that made the booted root the default.
function momentOpens() {
  const s = status();
  if (data.going || !mine().length || its().length || s.relation !== "behind" || !s.other_bootable) return false;
  return momentAsked || (s.startup === "made_default" && !answered());
}

function drawMoment() {
  const B = booted();
  const O = other();
  if (!moment) moment = (status().copy_when || {}).mode === "days" ? "week" : "last";
  const choice = (id, title, words) => {
    const input = el("input", { type: "radio", name: "moment", value: id, onchange: () => (moment = id) });
    input.checked = moment === id;
    return el("label", { class: "pick" }, input, el("span", {}, el("strong", {}, title), el("small", {}, words)));
  };
  setStatus(`You are using ${B}. It is locked, and ${O} is open.`);
  put(
    head(
      view.asked ? `When should ${O} become the same as ${B}?` : `${B} started`,
      view.asked ? `${O} is still the system from before.` : `Use it for a while and see if it works. ${O} is still the system from before.`,
    ),
    bands(status()),
    el(
      "fieldset",
      { class: "panel picks" },
      el("legend", {}, `When should ${O} become the same as ${B}?`),
      choice("now", "Now", "Both are the same right away. The system from before is gone."),
      choice("week", "After a week", `If you find a problem in the next 7 days, ${O} is still there to go back to.`),
      choice(
        "last",
        "Right before the next change (suggested)",
        `${O} stays your way back as long as possible, and a new change always starts from the system that works.`,
      ),
    ),
    el(
      "div",
      { class: "row foot" },
      button("Cancel", {
        onPress: () => {
          setAnswered();
          momentAsked = false;
          back();
        },
      }),
      button("OK", { main: true, onPress: () => answerMoment() }),
    ),
  );
}

async function answerMoment() {
  if (moment === "now") {
    setAnswered();
    momentAsked = false;
    await askCopy();
    return;
  }
  await afterLooking();
  try {
    await change("recab.copy-when", moment === "week" ? { days: 7 } : {});
  } catch (error) {
    failure("Your choice was not kept", error);
    return;
  }
  setAnswered();
  momentAsked = false;
  view = { kind: "list" };
  flash(
    moment === "week" ? `${booted()} is copied to ${other()} after a week.` : `${booted()} is copied to ${other()} right before the next change.`,
  );
  readAgain();
}

// ---------------------------------------------------------------- combine

async function startCombine() {
  const mineNow = { kind: "combine", plan: null, picks: new Map(), open: new Set() };
  view = mineNow;
  draw();
  window.scrollTo(0, 0);
  await afterLooking();
  let answer;
  try {
    answer = await askAsAdmin("recab.combine-plan");
  } catch (error) {
    // Cancelled while recab was still reading: the answer is not wanted.
    if (view !== mineNow) return;
    // Without the password there is no plan to show.
    if (error && error.kind === "cancelled") view = { kind: "list" };
    failure("Combining is not possible", error);
    return;
  }
  if (view !== mineNow || !root.isConnected) return;
  if (!answer || !answer.into || !answer.from || !Array.isArray(answer.items)) {
    failure("Combining is not possible", { text: "recab did not say what combining would do. Update the system, then open this page again." });
    return;
  }
  const clashes = new Map((answer.clashes || []).map((clash) => [clash.id, clash]));
  const seen = new Set();
  mineNow.plan = answer.items
    // A clash is in the list once, though each root has its own change.
    .filter((item) => item.fate !== "clash" || (!seen.has(item.id) && seen.add(item.id)))
    .map((item) => ({ ...item, clash: clashes.get(item.id) || {} }));
  draw();
}

// Whether A and B offers it now: an address that asks for it may be old.
function canCombine() {
  const s = status();
  return !data.going && s.relation === "both" && !s.unfinished && s.other_bootable !== false && !waitsForKeep(s) && !holdsRelease(its());
}

const pickOf = (item) => view.picks.get(item.id) || booted();

// The ids whose side was chosen, by root, as recab.combine takes them.
function takes() {
  const chosen = { A: [], B: [] };
  for (const item of view.plan) if (item.fate === "clash") chosen[pickOf(item)].push(item.id);
  return chosen;
}

function combineCommand() {
  const chosen = takes();
  const words = ["A", "B"].flatMap((letter) =>
    chosen[letter].map((id) => `--take ${letter} ${/^[\w@%+=:,./-]+$/.test(id) ? id : `'${id.replaceAll("'", "'\\''")}'`}`),
  );
  return ["recab combine", ...words, "--machine-events --stop-on-stdin-close"].join(" ");
}

function drawCombine() {
  const B = booted();
  const O = other();
  const top = head(`Combine into ${O}`, `${O} becomes a copy of ${B}, and its own changes go back on top. ${B} is not touched.`);
  const cancel = button("Cancel", { onPress: () => back() });
  if (!view.plan) {
    put(
      top,
      bands(status()),
      el("section", { class: "panel" }, waiting("Looking at what goes where…")),
      el("div", { class: "row foot" }, cancel, button(`Combine into ${O}`, { main: true, off: true })),
    );
    return;
  }
  const clashes = view.plan.filter((item) => item.fate === "clash");
  const count = { full: 0, ring: 0 };
  for (const item of view.plan) {
    const own = item.fate === "put_back" || (item.fate === "clash" && pickOf(item) !== B);
    count[own ? "ring" : "full"] += 1;
  }
  const where = { copied: `Copied from ${B}`, put_back: `Put back in ${O}`, same: "The same in both" };
  const rest = ["copied", "put_back", "same"].flatMap((fate) =>
    view.plan.filter((item) => item.fate === fate).map((item) => changeRow(item, { where: where[fate] })),
  );
  const command = el("span", { class: "m" }, `sudo ${combineCommand()}`);
  put(
    top,
    bands(status(), count),
    clashes.length ? el("section", { class: "panel rows", "aria-label": "Changed in both" }, ...clashes.map((item) => clashRow(item))) : null,
    rest.length ? el("section", { class: "panel rows", "aria-label": "What goes into the other one" }, ...rest) : null,
    panel("What happens", {}, say(usable()), say(["The command: ", command])),
    el("div", { class: "row foot" }, cancel, button(`Combine into ${O}`, { main: true, onPress: () => combine() })),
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

async function combine() {
  const chosen = takes();
  // The programs a combine may fail to put back: its page offers to leave them out.
  const programs = view.plan
    .filter((item) => item.kind === "package" && item.fate !== "copied" && item.fate !== "same")
    .map((item) => ({ id: item.id, name: item.name }));
  try {
    sessionStorage.setItem("recweb.combined", JSON.stringify(programs));
  } catch {
    // Without it "Finish combining" is still there.
  }
  const args = {};
  if (chosen.A.length) args.take_a = chosen.A;
  if (chosen.B.length) args.take_b = chosen.B;
  await start("recab.combine", args, "Combining did not start");
}

async function askFinishCombine() {
  const B = booted();
  const O = other();
  question(
    before({
      title: `Finish combining into ${O}?`,
      happens: [`The saved changes of ${O} go back on top of the copy of ${B}.`, usable(), `${B} is not touched.`, await adminLine()],
      command: "recab combine --machine-events --stop-on-stdin-close",
      go: "Finish combining",
      onGo: () => start("recab.combine", {}, "Combining did not start"),
      onCancel: back,
    }),
  );
}

// ---------------------------------------------------------------- the other changes

// Start a change that has a page of its own, and go there.
async function start(op, args, title) {
  await afterLooking();
  try {
    const answer = await change(op, args);
    if (answer && answer.run) go(`/run/${answer.run}`);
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

async function askCopy() {
  const s = status();
  const B = booted();
  const O = other();
  const happens = [`${O} becomes the same as ${B}.`];
  if (mine().length && s.other_bootable) happens.push(`The system from before, which ${O} is now, is gone.`);
  if (!s.by_hand_checked && s.other_bootable) {
    happens.push(`If ${O} has changes that ${B} does not have, nothing is written, and the next page asks what to do with them.`);
  }
  happens.push(usable(), await adminLine());
  question(
    before({
      title: `Copy ${B} to ${O}?`,
      happens,
      command: "recab copy --machine-events --stop-on-stdin-close",
      go: `Copy ${B} to ${O}`,
      onGo: () => start("recab.copy", {}, "The copy did not start"),
      onCancel: back,
    }),
  );
}

async function askKeep() {
  const s = status();
  const B = booted();
  const O = other();
  const units = Array.isArray(s.new_failures) ? s.new_failures : [];
  const happens = [`Every start uses ${B} from now on.`];
  if (s.startup === "held_back" && units.length) happens.push(`Keeping ${B} does not repair what did not start: ${names(units.map(serviceName))}.`);
  if (s.startup === "starting") happens.push(`${B} has not finished starting. It is kept whatever its start still shows.`);
  happens.push(`${O} can be written again: a copy, a release and changes for everyone wait for this.`, await adminLine());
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
  // Kept: now the moment to copy is chosen.
  momentAsked = true;
  moment = "";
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
          button(`Copy ${booted()} to ${O}…`, { onPress: () => warn("drop") }),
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
  const s = status();
  const O = other();
  const card = releaseCard(data.known, {
    go: `Put release %1 into ${O}`,
    reinstall: true,
    off: waitsForKeep(s) || Boolean(data.going),
    installedHere: installedInOther(),
    onGo: (version, { reinstall }) => askRelease(version, { reinstall }),
  });
  if (data.known || !data.knownProblem) return card;
  return stack(card, dim(`What the automatic check found could not be read: ${data.knownProblem.text}`));
}

// The newer release is in the other root already: what to say instead of
// offering to install it again.
function installedInOther() {
  const { state } = releaseState(data.known);
  if (state.kind !== "available") return null;
  const there = its().some((one) => one.kind === "release" && one.to === state.version);
  return there ? { version: state.version, note: `Release ${state.version} is already in ${other()}.` } : null;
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
  // A release is written over the other root: what only it has is said first.
  if (its().length || s.relation === "unknown") {
    warn("release", { version, reinstall });
    return;
  }
  const O = other();
  const happens = releaseFacts({ version, reinstall });
  if (mine().length) happens.push(`The system from before, which ${O} is now, is gone.`);
  if (!s.by_hand_checked) {
    happens.push(`If ${O} has changes that ${booted()} does not have, nothing is written, and the next page asks what to do with them.`);
  }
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
  const entries = data.hidden && Array.isArray(data.hidden.entries) ? data.hidden.entries : [];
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
      data.updated
        ? "Nothing you changed hid a file the last release shipped."
        : `Not looked for yet. Putting a release into ${other()} looks for your settings that hide a file the system ships, and lists them here.`,
    ),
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
  const listed = (Array.isArray(seen) ? seen : []).filter((one) => /^recab\.(copy|combine|update)$/.test(one.op));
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
    if (!data.status) {
      draw();
      return root;
    }
    if (!data.status.by_hand_checked) full = new Map();
    const wanted = (params && params.ask) || "";
    if (wanted === "drop") warn("drop");
    else if (wanted === "keep") {
      draw();
      askKeep();
    } else if (wanted === "release") {
      draw();
      askRelease(String(params.version || ""), { reinstall: Boolean(params.reinstall) });
    } else if (wanted === "combine" && canCombine()) startCombine();
    else {
      if (momentOpens()) view = { kind: "moment", asked: false };
      momentAsked = false;
      // Looked for without being asked only while that needs no password.
      if (adminIsOn() && !data.going && !data.status.by_hand_checked && !data.status.unfinished) startLook(true);
      draw();
    }
    return root;
  },

  // A question or a choice is not thrown away by a reading of its own.
  holds: () => view.kind !== "list" || look.state === "running",

  leave() {
    view = { kind: "list" };
  },

  forget() {
    full = new Map();
    open = new Set();
  },
};
