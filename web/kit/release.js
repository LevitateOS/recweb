// The release of the whole system: whether a newer one exists, the page of a
// run that writes the other root, and the question before a restart.
//
// The pieces the pages of A and B, the Updater and the Overview share live here
// too: what a finished run said, and the restart.
//
// releaseState(known)
//   What `ReleaseCheck::useFiles` makes of the two files `release.known`
//   answers: { state, installed }. `installed` is what /usr/lib/levitate/release.json
//   says (or null); `state` is the daily check's answer as the card shows it,
//   where a newer release the system runs already is "up-to-date". The installed
//   release that is only partly installed is "available" too, and `unfinished`
//   names its programs that still have to be updated (else it is empty).
//
// releaseCard(known, { go, onGo, onCheck, off, reinstall, installedHere })
//   `go`       the words of the button while a newer release is there; %1 becomes
//              its version. A partly installed release has "Finish the update"
//   `onGo(version, { reinstall })`  pressed: install it, or put the release that
//              already runs into the other root once more
//   `onCheck(state)`  told whenever the card's state changes: a check began or ended
//   `off`      nothing can be installed now
//   `reinstall` false: no "Reinstall %1" button when the running release is the
//              newest (the Updater offers none)
//   `installedHere(version)`  what to say when that release is in the other root
//              already, else ""; it is said and the install button is not offered
//
// writeRun(id, record)
//   The page of a run that writes a root: a copy or a release
//   (`recab copy`, `recab update`, `recupdate apply`): the steps
//   as they come, Stop, the output, and the result with its way on. `record` is
//   the run's run.json, as /api/runs says it.
//
// rootsRunWords(run, { booted, other })
//   What such a run is called: { title, after }.
//
// askRestart(options, { onGo, onCancel })   restartNow(show, again)
//   The question before a restart, and the restart. The page of A and B, the
//   Updater page, the Overview and a release run share them.
//
// whatRunSaid(id)
//   The events of a finished run that a page needs later, read once.

import { ask, change, follow, runs, stop } from "../api.js";
import { el } from "./dom.js";
import { button, copyForAgent, head, panel, problem, say, stack } from "./panel.js";
import { before } from "./before.js";
import { backOf, drawOwn, startRun, track } from "./run.js";
import {
  changesOf,
  goesBackByItself,
  missingWords,
  namesCommand,
  startsNext,
  withoutCommands,
} from "./roots.js";
import { adminLine } from "./shell.js";
import { bar, sequence } from "./steps.js";
import { bytes, cap, eventLine, list as namesOf, plain, quiet, refusalText, when } from "./words.js";
import { go, flash, setStatus } from "./frame.js";

// After a break a run's page asks again after 1, 2, 5 and then every 10 seconds.
const RETRY_MS = [1000, 2000, 5000, 10000];

// Where recupdate says what a stale or refused channel means (`CHANNEL_HELP_URL`).
const CHANNEL_HELP = "https://levitateos.org/security/channel";

// What writes a root has its own page; every other run is drawn by the kit's run.js.
drawOwn((op) => /^recab\.(copy|update)$/.test(op) || op === "release.apply", writeRun);

// ------------------------------------------------------------- the words

const OS_NAMES = { emberos: "EmberOS", levitateos: "LevitateOS", acornos: "AcornOS" };

const osName = (os) => OS_NAMES[os] || os || "";

export function whenText(iso) {
  if (!iso) return "";
  const at = Date.parse(iso);
  if (!Number.isFinite(at)) return String(iso);
  return when(at / 1000);
}

function dayText(iso) {
  if (!iso) return "";
  const at = new Date(String(iso).slice(0, 10) + "T00:00:00");
  if (Number.isNaN(at.getTime())) return String(iso);
  return new Intl.DateTimeFormat(undefined, { day: "numeric", month: "long", year: "numeric" }).format(at);
}

// "LevitateOS 1.0"; "release 1.0" when the system is not named.
export function installedWords(os, version) {
  if (!version) return "an unknown release";
  const name = osName(os);
  return name ? `${name} ${version}` : `release ${version}`;
}

// "These programs still have to be updated: desktop-libs, plasma and 3 more."
export function unfinishedWords(names) {
  const shown = names.length > 6 ? 5 : names.length;
  const more = names.length - shown;
  return `These programs still have to be updated: ${names.slice(0, shown).join(", ")}${more > 0 ? ` and ${more} more` : ""}.`;
}

// Only web links are opened from the page.
function safeLink(url) {
  try {
    const parsed = new URL(String(url));
    return parsed.protocol === "https:" || parsed.protocol === "http:";
  } catch {
    return false;
  }
}

// ------------------------------------------------------------- the check

function emptyState() {
  return {
    kind: "not-checked",
    os: "",
    installedVersion: "",
    installedSerial: 0,
    version: "",
    serial: 0,
    date: "",
    notes: "",
    downloadBytes: 0,
    unfinished: [],
    checkedAt: "",
    fromFile: false,
    automatic: true,
    interrupted: null,
    error: "",
    stale: "",
    // The answer could not be read at all: it says nothing about the system.
    unusable: false,
  };
}

// What `recupdate check --json` said, as ReleaseCheck::parse does. `kind` is
// "not-checked", "up-to-date", "available" or "failed" (or "checking", which
// only the card sets).
function parseCheck(answer) {
  const state = emptyState();
  if (!answer || typeof answer !== "object" || Array.isArray(answer)) {
    state.kind = "failed";
    state.unusable = true;
    state.error = "recupdate did not answer in a form recweb understands.";
    return state;
  }
  const schema = Number(answer.schema ?? 1);
  if (schema > 1) {
    state.kind = "failed";
    state.unusable = true;
    state.error = `recupdate answers in a newer form than recweb understands (schema ${schema}).`;
    return state;
  }
  state.os = answer.os || "";
  const installed = answer.installed || {};
  state.installedVersion = installed.version || "";
  state.installedSerial = Number(installed.serial || 0);
  state.checkedAt = answer.checked_at || "";
  state.automatic = answer.automatic !== false;
  if (answer.interrupted && typeof answer.interrupted === "object") {
    state.interrupted = {
      version: answer.interrupted.version || "",
      serial: Number(answer.interrupted.serial || 0),
    };
  }
  const channel = answer.channel || {};
  if (typeof channel.error === "string") {
    // The channel downloaded and was refused: no release can be trusted from it.
    state.kind = "failed";
    state.error =
      `The update channel could not be verified: ${channel.error}. Updates are not shown until this ` +
      `is solved; see ${CHANNEL_HELP}`;
    return state;
  }
  state.stale = channel.stale && channel.stale.message ? String(channel.stale.message) : "";
  if (answer.available && typeof answer.available === "object") {
    const available = answer.available;
    state.kind = "available";
    state.version = available.version || "";
    state.serial = Number(available.serial || 0);
    state.date = available.date || "";
    state.notes = available.notes || "";
    state.downloadBytes = Number(available.download_bytes || 0);
    state.unfinished = Array.isArray(available.unfinished) ? available.unfinished.map(String) : [];
  } else {
    state.kind = "up-to-date";
  }
  return state;
}

// ReleaseCheck::useFiles: the installed release (the manifest the system was
// built from) and the daily check's answer. A release the system runs already
// is not news: the file may be older than the last update. One that is only
// partly installed is.
export function releaseState(known) {
  const manifest = known && known.installed && typeof known.installed === "object" ? known.installed : {};
  const installed = manifest.version
    ? {
        os: manifest.os || "",
        version: manifest.version,
        serial: Number(manifest.serial || 0),
        date: manifest.date || "",
      }
    : null;
  let state = emptyState();
  if (known && known.check && typeof known.check === "object") {
    const file = parseCheck(known.check);
    // A damaged or unfinished file says nothing; the person can check.
    if (!file.unusable) {
      file.fromFile = true;
      const partly = file.unfinished.length > 0 && installed && file.serial === installed.serial;
      if (file.kind === "available" && installed && installed.serial > 0 && file.serial <= installed.serial && !partly) {
        file.kind = "up-to-date";
        file.version = "";
        file.date = "";
        file.notes = "";
        file.serial = 0;
        file.downloadBytes = 0;
        file.unfinished = [];
        file.installedVersion = installed.version;
        file.installedSerial = installed.serial;
      }
      state = file;
    }
  }
  return { state, installed };
}

// ------------------------------------------------------------- the card

export function releaseCard(known, { go: goWords = "", onGo, onCheck, off = false, reinstall = false, installedHere = null } = {}) {
  const host = el("div", {});
  const first = releaseState(known);
  let state = first.state;
  const installed = first.installed;
  // What the automatic check found earlier still holds without the network.
  let cached = first.state.kind === "not-checked" ? null : first.state;
  let automatic = state.automatic;

  const running = () => ({
    os: state.os || (installed ? installed.os : ""),
    version: state.installedVersion || (installed ? installed.version : ""),
  });

  async function check() {
    state = {
      ...emptyState(),
      kind: "checking",
      automatic,
      os: installed ? installed.os : "",
      installedVersion: installed ? installed.version : "",
      installedSerial: installed ? installed.serial : 0,
    };
    render();
    try {
      const answer = await ask("release.check", {}, { auto: false });
      state = parseCheck(answer);
    } catch (error) {
      state = emptyState();
      state.kind = "failed";
      state.error = `\`recupdate check --json\` failed: ${refusalText(error) || "it stopped without saying why."}`;
      state.automatic = automatic;
    }
    automatic = state.automatic;
    render();
  }

  function linkedParts(plain) {
    // recupdate's own sentence names the help address; it is a web link here.
    const words = String(plain);
    if (!words.includes(CHANNEL_HELP)) return [words];
    const [beforePart, ...rest] = words.split(CHANNEL_HELP);
    return [
      beforePart,
      el("a", { class: "l", href: CHANNEL_HELP, target: "_blank", rel: "noopener noreferrer" }, CHANNEL_HELP),
      rest.join(CHANNEL_HELP),
    ];
  }

  function render() {
    const s = state;
    const now = running();
    const children = [];
    let title = "Not checked yet";
    const hereAlready = s.kind === "available" && installedHere ? installedHere(s.version) : "";

    switch (s.kind) {
      case "not-checked": {
        children.push(
          el(
            "p",
            {},
            now.version
              ? `This system runs ${installedWords(now.os, now.version)}. Nothing has asked whether a newer release exists.`
              : "Nothing has asked whether a newer release exists.",
          ),
        );
        break;
      }
      case "checking": {
        title = "Checking for updates…";
        children.push(el("p", { class: "dim" }, "recupdate is asking the update channel."));
        break;
      }
      case "up-to-date": {
        title = "Up to date";
        children.push(el("p", {}, `This system runs ${installedWords(s.os, s.installedVersion)}, the newest release.`));
        break;
      }
      case "available": {
        const partly = s.unfinished.length > 0;
        title = partly ? `Release ${s.version} is partly installed` : `Release ${s.version} is available`;
        let said = partly
          ? `The system itself is updated. ${unfinishedWords(s.unfinished)}`
          : `This system runs ${installedWords(s.os, s.installedVersion)}.`;
        if (s.date) said += ` Released ${dayText(s.date)}.`;
        if (s.downloadBytes > 0) said += ` Download size: ${bytes(s.downloadBytes)}.`;
        children.push(el("p", {}, said));
        if (safeLink(s.notes)) {
          children.push(
            el(
              "a",
              { class: "l", href: s.notes, target: "_blank", rel: "noopener noreferrer" },
              `Read what is new in release ${s.version}`,
            ),
          );
        }
        if (hereAlready) children.push(el("strong", {}, hereAlready));
        break;
      }
      case "failed": {
        title = "The check did not work";
        children.push(el("p", {}, ...linkedParts(s.error)));
        if (cached && cached.kind === "available" && cached.unfinished.length > 0) {
          children.push(el("p", {}, `Release ${cached.version} is partly installed. ${unfinishedWords(cached.unfinished)}`));
        } else if (cached && cached.kind === "available") {
          const at = cached.checkedAt ? ` on ${whenText(cached.checkedAt)}` : "";
          children.push(
            el(
              "p",
              { class: "dim" },
              cached.automatic
                ? `The automatic check${at} found release ${cached.version}.`
                : `The automatic check${at} found release ${cached.version}, before automatic checks were turned off.`,
            ),
          );
        }
        break;
      }
    }

    if (s.stale && (s.kind === "up-to-date" || s.kind === "available")) {
      children.push(
        el("p", {}, el("strong", {}, "The update channel may be out of date."), " ", ...linkedParts(s.stale)),
      );
    }
    // The person turned the daily check off (`check = off` in /etc/recupdate.conf).
    if (!s.automatic) {
      children.push(el("strong", {}, "Automatic checks are off"));
      children.push(
        el(
          "p",
          { class: "dim" },
          'This system no longer asks whether a newer release exists by itself. Remove the "check = off" ' +
            "line from /etc/recupdate.conf to turn the daily check back on.",
        ),
      );
    }
    if (s.checkedAt && (s.kind === "up-to-date" || s.kind === "available")) {
      const at = whenText(s.checkedAt);
      if (s.fromFile) {
        children.push(
          el(
            "p",
            { class: "dim" },
            s.automatic
              ? `Found by the automatic check on ${at}.`
              : `Found by the automatic check on ${at}, before automatic checks were turned off.`,
          ),
        );
      } else {
        children.push(el("p", { class: "dim" }, `Checked ${at}.`));
      }
    }

    const row = [];
    row.push(
      button(s.kind === "failed" ? "Check again" : "Check for updates", { off: s.kind === "checking", onPress: check }),
    );
    if (s.kind === "available" && goWords && onGo && !hereAlready) {
      const words = s.unfinished.length > 0 ? "Finish the update" : goWords.replace("%1", s.version);
      row.push(button(words, { main: true, off, onPress: () => onGo(s.version, { reinstall: false }) }));
    }
    if (s.kind === "up-to-date" && reinstall && onGo && s.installedVersion) {
      row.push(
        button(`Reinstall ${s.installedVersion}`, {
          off,
          onPress: () => onGo(s.installedVersion, { reinstall: true }),
        }),
      );
    }
    if (s.kind === "failed") {
      row.push(copyForAgent(() => `recupdate check --json\n\n${s.error}`));
    }
    children.push(el("div", { class: "row" }, ...row));

    host.replaceChildren(panel(title, { tone: "plain" }, ...children));
    if (onCheck) onCheck(s);
  }

  render();
  return host;
}

// ------------------------------------------------------------- what a run said

const said = new Map();

// The events a page needs of a finished run (`done`, `failed`,
// `hidden_settings`), read once: a finished run does not change. A run that is
// no longer there says nothing.
export async function whatRunSaid(id) {
  if (said.has(id)) return said.get(id);
  const events = [];
  try {
    await follow(id, 0, (line) => {
      if (line && line.event && ["done", "failed", "hidden_settings"].includes(line.event.event)) events.push(line.event);
    });
    said.set(id, events);
  } catch {
    // Not there any more, or the connection broke: asked again next time.
  }
  return events;
}

// ------------------------------------------------------------- a run

// The roots of a run whose letters are not known: it is of an earlier start, and
// which of the two was used then is not in it.
const UNNAMED = { booted: "the root that ran", other: "the other root" };

export function rootsRunWords(run, { booted, other }) {
  const again = Boolean(run.args && run.args.reinstall);
  switch (run.op) {
    case "recab.copy":
      return { title: `Copying ${booted} to ${other}`, after: "" };
    default:
      return {
        title: again ? `Reinstalling the release in ${other}` : `Putting the newest release in ${other}`,
        after: `Then the release goes into ${other}.`,
      };
  }
}

export function writeRun(id, record) {
  const host = stack();
  const abort = new AbortController();
  track(abort);
  const op = record.op || "";
  const apply = op === "release.apply";
  const state = {
    names: UNNAMED,
    status: null,
    version: "",
    // { id, n, of, text, state } each: `recab update` and `recupdate` number their steps as they
    // come; `recab copy` names them all first.
    steps: [],
    notes: [],
    lines: [],
    // The number of the last line seen: a follow that starts again goes on after it.
    lastN: -1,
    hidden: null,
    done: null,
    failed: null,
    ended: null,
    total: 0,
    doneBytes: 0,
    // Whether the run can be stopped at all (its record), and whether it is
    // right now (`stoppable` events).
    recordStoppable: record.stoppable !== false,
    eventStoppable: true,
    stopPart: "",
    stopSeconds: 0,
    stopping: false,
    outcome: "",
  };
  const parts = {};
  // Said while the connection to the server is broken and the page asks again.
  const connection = el("p", { class: "dim", role: "status" });
  connection.hidden = true;

  function headingWords() {
    if (apply) return [record.title || "Installing the release", "This system's one root is being updated."];
    const { booted, other } = state.names;
    const { title, after } = rootsRunWords(record, state.names);
    return state.outcome
      ? [title, ""]
      : [title, `You can keep using ${booted}. ${cap(other)} cannot be started until this is finished. ${after}`.trim()];
  }

  function draw() {
    const [title, subtitle] = headingWords();
    parts.stop = button("Stop", { onPress: askStop });
    parts.stopNote = el("span", { class: "dim" });
    parts.steps = el("ol", { class: "seq" });
    parts.progress = el("div", {});
    parts.notes = el("div", {});
    parts.work = el("section", { class: "panel" }, parts.steps, parts.progress, parts.notes);
    parts.output = el("pre", { class: "code", tabindex: "0", "aria-label": "Output" });
    parts.verdict = el("div", { class: "stack" });
    host.replaceChildren(
      ...[
        head(title, subtitle),
        state.outcome ? null : el("div", { class: "row" }, parts.stop, parts.stopNote),
        connection,
        parts.verdict,
        parts.work,
        el("div", { class: "row" }, el("h2", {}, "Output"), el("span", { class: "sp" }), copyForAgent(forAgent)),
        parts.output,
      ].filter(Boolean),
    );
    drawOutput();
    drawSteps();
    drawProgress();
    drawNotes();
    updateStop();
    // Refused before the first step: there is nothing to show of it.
    if (state.outcome && !state.steps.length && !state.notes.length && !state.hidden) parts.work.remove();
    // A question that was cancelled goes back to the result it came from.
    if (state.outcome) drawVerdict();
  }

  const current = () => state.steps.find((step) => step.state === "run") || null;

  // Steps 4 and 5 of `recab update` hold no place to stop at.
  function stepLocked() {
    const step = current();
    return op === "recab.update" && step !== null && step.n >= 4;
  }

  function drawOutput() {
    const lines = record.command ? [`$ ${record.command}`, ...state.lines] : state.lines;
    parts.output.replaceChildren(...lines.map((line) => el("span", { class: "ln" }, line)));
  }

  const stepText = (step) => (step.of > 0 ? `Step ${step.n} of ${step.of}: ${step.text}` : step.text);

  function drawSteps() {
    const rows = state.steps.map((step) => {
      const ended = state.outcome && step.state === "run" ? (isGood() ? "done" : "fail") : step.state;
      return { text: stepText(step), state: ended, number: step.n };
    });
    const next = sequence(rows);
    parts.steps.replaceWith(next);
    parts.steps = next;
  }

  function drawProgress() {
    if (state.outcome || state.total <= 0) {
      parts.progress.replaceChildren();
      return;
    }
    const part = Math.min(1, state.doneBytes / state.total);
    parts.progress.replaceChildren(bar(part), el("p", { class: "dim" }, `${bytes(state.doneBytes)} of ${bytes(state.total)}`));
  }

  function drawNotes() {
    const lines = [...state.notes];
    const entries = state.hidden && Array.isArray(state.hidden.entries) ? state.hidden.entries : [];
    if (entries.length > 0) {
      const release = state.hidden.version || state.version;
      lines.push(
        entries.length === 1
          ? `1 of your settings hides a file release ${release} ships:`
          : `${entries.length} of your settings hide files release ${release} ships:`,
      );
      for (const entry of entries) {
        const kind =
          entry.kind === "whiteout"
            ? "you removed it"
            : entry.kind === "opaque"
              ? "your folder hides the files in it"
              : "your version hides the shipped one";
        lines.push(`${entry.path || ""} (${kind})`);
      }
      lines.push("You can use the original under Settings of both, on the page A and B.");
    }
    parts.notes.replaceChildren(...lines.map((line) => el("p", { class: "dim" }, line)));
  }

  const canStop = () => state.recordStoppable && state.eventStoppable && !stepLocked();

  function updateStop() {
    parts.stop.disabled = state.stopping || !canStop();
    parts.stop.textContent = state.stopping ? "Stopping…" : "Stop";
    if (state.stopping) parts.stopNote.textContent = "It stops after the current step.";
    else if (!state.recordStoppable) parts.stopNote.textContent = "This update cannot be stopped.";
    else if (!state.eventStoppable) {
      parts.stopNote.textContent = state.stopPart
        ? `${state.stopPart} cannot be stopped once begun. It takes up to ${state.stopSeconds} s.`
        : "This part cannot be stopped once begun.";
    } else if (stepLocked()) parts.stopNote.textContent = `Step ${current().n} cannot be stopped once begun.`;
    else parts.stopNote.textContent = "It stops after the current step.";
  }

  async function askStop() {
    if (state.stopping || state.outcome || !canStop()) return;
    state.stopping = true;
    updateStop();
    // Asked is enough for what waits on this run, also when it ended first.
    window.dispatchEvent(new CustomEvent("run-stop", { detail: { id } }));
    try {
      await stop(id);
    } catch (error) {
      state.stopping = false;
      updateStop();
      flash(refusalText(error) || "The run could not be asked to stop.");
    }
  }

  const isGood = () => state.outcome === "done" || state.outcome === "up-to-date";

  const code = () => Number((state.ended || {}).code);

  const reason = () =>
    String((state.failed && (state.failed.error || state.failed.message)) || "").trim() ||
    state.lines
      .filter((line) => line.startsWith("recab: "))
      .map((line) => line.slice(7))
      .pop() ||
    (apply ? "The command" : "recab") + " stopped without saying why.";

  function forAgent() {
    const failed = state.failed ? [reason()] : [];
    return [...failed, ...state.steps.map(stepText), ...state.notes, ...state.lines].filter(Boolean).join("\n");
  }

  function addLine(text) {
    state.lines.push(text);
    drawOutput();
  }

  function onStep(event) {
    if (event.n === undefined) {
      const step = state.steps.find((one) => one.id === event.step);
      if (!step) return;
      step.state = event.status === "done" ? "done" : event.status === "failed" ? "fail" : "run";
      // They come in order: what is before it is done.
      for (const one of state.steps) if (one.n < step.n) one.state = "done";
    } else {
      for (const step of state.steps) step.state = "done";
      state.steps.push({ id: "", n: Number(event.n || 0), of: Number(event.of || 0), text: event.text || "", state: "run" });
      state.total = 0;
      state.doneBytes = 0;
    }
    const step = current();
    if (step) setStatus(`${headingWords()[0]}: step ${step.n} of ${step.of || state.steps.length}`);
    drawSteps();
    drawProgress();
    updateStop();
  }

  function onLine(line) {
    if (!line) return;
    if (typeof line.n === "number") {
      if (line.n <= state.lastN) return;
      state.lastN = line.n;
    }
    if (line.text !== undefined) {
      // Recipe's events and recab's own error come on as JSON lines: they are
      // not output (recab's error is said once, by the verdict).
      const text = plain(String(line.text));
      if (!eventLine(text)) addLine(text);
      return;
    }
    const event = line.event || {};
    switch (event.event) {
      case "plan":
        state.steps = (Array.isArray(event.steps) ? event.steps : []).map(([name, text], index) => ({
          id: name,
          n: index + 1,
          of: 0,
          text: String(text),
          state: "wait",
        }));
        drawSteps();
        break;
      case "step":
        onStep(event);
        break;
      case "progress":
        state.doneBytes = Number(event.done || 0);
        state.total = Number(event.total || 0);
        drawProgress();
        break;
      case "note":
        if (event.text) {
          state.notes.push(String(event.text));
          drawNotes();
        }
        break;
      case "output":
        addLine(plain(String(event.line || "")));
        break;
      case "hidden_settings":
        state.hidden = event;
        drawNotes();
        break;
      case "done":
        state.done = event;
        state.version = event.version || "";
        break;
      case "failed":
        state.failed = event;
        break;
      case "stoppable":
        state.eventStoppable = event.value !== false;
        state.stopPart = event.value === false ? event.part || "" : "";
        state.stopSeconds = event.value === false ? Number(event.seconds || 0) : 0;
        updateStop();
        break;
      default:
        break;
    }
  }

  function outcomeOf() {
    const end = state.ended || {};
    const none = (value) => value === null || value === undefined;
    if (none(end.code) && none(end.signal)) return "cut";
    const failed = state.failed || {};
    if (failed.class === "stopped" || Number(failed.code) === 23 || Number(end.code) === 23) return "stopped";
    if (none(end.code) || Number(end.code) !== 0) return "failed";
    if (op === "recab.copy") return "done";
    if (!state.done) return "failed";
    return state.done.up_to_date ? "up-to-date" : "done";
  }

  // The letters: as the run said them, else as they are now when it ran since
  // this start. What the roots are like now decides what can be done next.
  async function readNames() {
    if (apply) return;
    const [status, about] = await Promise.all([quiet(ask("recab.status")), quiet(ask("system.about"))]);
    const bootedAt = about && about.uptime_secs > 0 ? Date.now() / 1000 - about.uptime_secs : 0;
    state.status = null;
    if (status && status.booted && status.other && Number(record.started || 0) >= bootedAt) {
      state.status = status;
      state.names = { booted: status.booted, other: status.other };
    } else if (state.done && state.done.root && state.done.previous) {
      state.names = { booted: state.done.previous, other: state.done.root };
    }
  }

  // ---------------------------------------------------------- the result

  function drawVerdict() {
    const back = button("Back", { onPress: () => go(backOf(op)) });
    const result = apply ? applyResult() : rootsResult();
    setStatus(result.title);
    parts.verdict.replaceChildren(
      panel(
        result.title,
        { tone: result.tone },
        ...result.lines.filter(Boolean).map((line) => say(line)),
        el("div", { class: "row" }, ...result.actions, back),
      ),
    );
  }

  const CUT = "recweb stopped while this run was going, or the computer stopped. Nothing here says how the command ended.";

  function restartButton() {
    return button("Restart now…", { main: true, onPress: askRestartNow });
  }

  // `recupdate apply`: the one root of this system.
  function applyResult() {
    const version = state.version;
    const running = "The running system was not changed, and the next start still uses it.";
    switch (state.outcome) {
      case "done":
        return {
          title: `Release ${version} is installed`,
          tone: "ready",
          lines: ["Restart the computer to use it. The previous kernel stays as a second boot entry."],
          actions: state.done.restart_needed === false ? [] : [restartButton()],
        };
      case "up-to-date":
        return {
          title: `Release ${version} is up to date`,
          tone: "plain",
          lines: [`This system already runs release ${version}. Nothing was changed.`],
          actions: [],
        };
      case "stopped":
        return {
          title: "The update was stopped",
          tone: "plain",
          lines: ["The update stopped at the end of a step. Running it again carries on from where it stopped."],
          actions: [],
        };
      case "cut":
        return {
          title: "This run was cut off",
          tone: "wrong",
          lines: [CUT, "Run the update again to see where it got to: it carries on from where it stopped."],
          actions: [],
        };
      default: {
        // A refusal (exit 21) and a missing right come before anything is written.
        const untouched = code() === 21 || (state.failed || {}).class === "permission";
        return {
          title: "The update stopped",
          tone: "wrong",
          lines: [
            reason(),
            untouched
              ? `Nothing was written. ${running}`
              : `${running} Some files of this system may be new and some old. Run the update again to finish it: it carries on from where it stopped. The first screen offers it.`,
          ],
          actions: [],
        };
      }
    }
  }

  // What the page A and B noted before it started the copy.
  function noted() {
    try {
      return JSON.parse(sessionStorage.getItem("recweb.copy") || "null") || {};
    } catch {
      return {};
    }
  }

  // The programs a copy could not put back, of the ones that page named.
  function leftBehind() {
    const known = noted().programs;
    const lines = reason().split("\n");
    return (Array.isArray(known) ? known : []).filter(
      (one) => one && one.id && one.name && lines.some((line) => line.startsWith(`${one.name} was not carried over: `)),
    );
  }

  const finishCopying = (main) => button("Finish copying", { main, onPress: () => startRun("recab.copy", {}) });

  function rootsResult() {
    const { booted, other } = state.names;
    const O = cap(other);
    const B = cap(booted);
    const untouched = `${B}${state.names === UNNAMED ? "" : ", which you are using,"} was not changed.`;
    const named = op === "recab.copy" ? "The copy" : "The update";
    const half = state.status && state.status.unfinished && state.status.unfinished !== "recipe";

    if (state.outcome === "done" && op === "recab.copy") {
      const kept = state.status ? changesOf(state.status, state.status.other).length : 0;
      return {
        title: `${B} is copied to ${other}`,
        tone: "ready",
        lines: [
          kept ? `${O} kept its own changes.` : "",
          noted().release ? `The release that was waiting in ${other} was removed. “Check for updates” puts it in again.` : "",
          `The next change goes into ${other}.`,
        ],
        actions: [],
      };
    }
    if (state.outcome === "done") {
      const menu = state.done.next_boot === "choose-in-menu";
      return {
        title: `Release ${state.version} is in ${other}`,
        tone: "ready",
        lines: menu
          ? [withoutCommands(state.done.menu) || "It was not picked for the next start. Restart, and choose it in the boot menu."]
          : [`${O} is used at the next start, once. ${goesBackByItself(other, booted)}`],
        actions: state.done.restart_needed === false ? [] : [restartButton()],
      };
    }
    if (state.outcome === "up-to-date") {
      return {
        title: `Release ${state.version} is up to date`,
        tone: "plain",
        lines: [`This computer already runs it. Nothing was changed, and ${other} was not touched.`],
        actions: [
          button(`Reinstall ${state.version}…`, {
            onPress: () => go(`/roots?ask=release&reinstall=1&version=${encodeURIComponent(state.version)}`),
          }),
        ],
      };
    }
    if (state.outcome === "stopped" || state.outcome === "cut") {
      const first = state.outcome === "cut" ? CUT : "";
      return {
        title: state.outcome === "cut" ? "This run was cut off" : "It was stopped",
        tone: state.outcome === "cut" ? "wrong" : "plain",
        lines: half
          ? [first, `${O} was not finished. ${untouched}`]
          : [first, `${untouched} Go back to see how ${other} is.`],
        actions: half ? [finishCopying(true)] : [],
      };
    }
    // A program could not be put back (exit 22): the booted root's answer leaves it out.
    if (op === "recab.copy" && code() === 22) {
      const left = state.status ? leftBehind() : [];
      const root = `take_${String(booted).toLowerCase()}`;
      return {
        title: "The copy stopped",
        tone: "wrong",
        lines: [
          `${left.length ? namesOf(left.map((one) => one.name)) : "A program"} could not be put back into ${other}, so ${other} cannot be started yet. Its changes are saved.`,
          untouched,
          `${left.length ? "Leaving it out finishes without it. " : ""}“Finish copying” tries again. What recab said is under Output.`,
        ],
        actions: [
          ...left.map((one) => button(`Leave out ${one.name}`, { onPress: () => startRun("recab.copy", { [root]: [one.id] }) })),
          finishCopying(true),
        ],
      };
    }
    const why = reason();
    // A clash that was not asked about when this was started.
    const words =
      code() === 21 && why.includes("--take")
        ? "A and B changed the same thing differently, so nothing was written. Try again to choose which to keep."
        : `${cap(withoutCommands(why)) || "recab did not go on."}${namesCommand(why) ? " What recab said is under Output." : ""}`;
    return {
      title: `${named} stopped`,
      tone: "wrong",
      lines: [words, `${untouched} Go back and try again, or copy this for your agent.`],
      actions: [],
    };
  }

  async function askRestartNow() {
    const menu = !apply && state.done.next_boot === "choose-in-menu";
    const show = (element) => host.replaceChildren(element);
    show(
      await askRestart(
        {
          status: apply ? null : await quiet(ask("recab.status")),
          singleRoot: apply,
          note: menu ? [withoutCommands(state.done.menu)] : [],
        },
        { onGo: () => restartNow(show, draw), onCancel: draw },
      ),
    );
  }

  // ---------------------------------------------------------- the run itself

  draw();
  const named = readNames().then(() => {
    if (!state.outcome) draw();
  });

  // Follow the run. When the connection breaks, say so and follow again from
  // the next line number, until the server answers.
  async function followRun() {
    let attempt = 0;
    for (;;) {
      try {
        return await follow(id, state.lastN + 1, onLine, abort.signal, () => {
          connection.hidden = true;
        });
      } catch (error) {
        if (abort.signal.aborted) return null;
        // The frame shows the sign-in page by itself.
        if (error && error.kind === "signed-out") return null;
        const lost = error && (error.status === undefined || error.status >= 500);
        if (!lost) throw error;
        connection.textContent = "The connection to the server broke. This page follows the run again by itself.";
        connection.hidden = false;
        await new Promise((resolve) => setTimeout(resolve, RETRY_MS[Math.min(attempt, RETRY_MS.length - 1)]));
        if (abort.signal.aborted) return null;
        attempt += 1;
      }
    }
  }

  (async () => {
    try {
      state.ended = await followRun();
    } catch (error) {
      if (abort.signal.aborted) return;
      const back = el("div", { class: "row" }, button("Back", { onPress: () => go(backOf(op)) }));
      parts.verdict.replaceChildren(
        ...(error && (error.status === 404 || error.status === 410)
          ? [
              panel(
                "This run is no longer there",
                { tone: "plain" },
                say(refusalText(error) || "recweb does not have this run."),
                back,
              ),
            ]
          : [problem(error), back]),
      );
      return;
    }
    if (!state.ended) return;
    await named;
    // What is so now that it has ended.
    await readNames();
    if (abort.signal.aborted) return;
    const outcome = outcomeOf();
    // recab's own words are under Output, where the page says them in its own.
    if (outcome === "failed") state.lines.push(...reason().split("\n").filter((line) => !state.lines.some((one) => one.includes(line))));
    state.outcome = outcome;
    draw();
    window.dispatchEvent(new CustomEvent("run-end", { detail: { id, end: state.ended } }));
  })();

  return host;
}

// ------------------------------------------------------------- a restart

// The page before a restart: what starts, what it lacks, who else is signed in,
// and whether a change is going that the restart would cut off. Answers are
// asked now, not when the page was read. `status` is recab's on a computer with
// two roots; `note` are more lines, `title`, `command` and `go` other words.
export async function askRestart(
  { status = null, singleRoot = false, note = [], title = "Restart now?", command = "reboot", go: words = "Restart now" } = {},
  { onGo, onCancel } = {},
) {
  const [who, listed, admin] = await Promise.all([quiet(ask("system.who")), quiet(runs()), adminLine()]);
  const others = who && Array.isArray(who.others) ? who.others : null;
  const going = (Array.isArray(listed) ? listed : []).filter((one) => !one.end && one.running);
  const starts = status ? startsNext(status) : "";
  const where = singleRoot
    ? "It starts with the new kernel; the previous kernel is the second boot entry."
    : starts
      ? `${starts} is used at the next start${status.next_boot_once ? ", once" : ""}.`
      : "The boot loader's own choice starts.";
  // The list is every terminal session of the machine, the person's own too.
  let signedIn;
  if (others === null) signedIn = "Who is signed in on this server could not be told.";
  else if (others.length === 0) signedIn = "No one is signed in on this server's terminals.";
  else {
    const names = others.map((one) => (one.from ? `${one.user} (${one.from})` : one.user)).join(", ");
    signedIn = `Signed in on this server: ${names}. Everything it serves stops until it is back.`;
  }
  return before({
    title,
    happens: [
      "The server restarts at once. Anything unsaved is lost.",
      where,
      starts ? missingWords(status, starts) : "",
      ...note,
      ...going.map((one) => `${one.title || one.op} is still running. The restart cuts it off.`),
      signedIn,
      "This page waits for the server and asks you to sign in again when it answers. If it stays away for 5 minutes, the page says what to look at.",
      admin,
    ].filter(Boolean),
    command,
    go: words,
    onGo,
    onCancel,
  });
}

// The restart itself. `show(element)` puts a page in place of the question;
// `again` is what "Try again" does when it was refused.
export async function restartNow(show, again) {
  try {
    await change("system.restart");
  } catch (error) {
    show(stack(head("The computer did not restart"), problem(error, again)));
    return;
  }
  show(
    panel(
      "Restarting",
      { tone: "plain" },
      say("The server restarts now."),
      say("This page waits for the server and asks you to sign in again when it answers."),
    ),
  );
}
