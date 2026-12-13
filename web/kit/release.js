// The release of the whole system: whether a newer one exists, the page of a
// release run, and the question before a restart. Brief 5.
//
// The pieces the Roots, Updater and Overview pages share live here too: the
// sentence about administrator access, what a finished run said, and the
// restart.
//
// releaseState(known)
//   What `ReleaseCheck::useFiles` makes of the two files `release.known`
//   answers: { state, installed }. `installed` is what /usr/lib/levitate/release.json
//   says (or null); `state` is the daily check's answer as the card shows it,
//   where a newer release the system runs already is "up-to-date". The installed
//   release that is only partly installed is "available" too, and `unfinished`
//   names its programs that still have to be updated (else it is empty).
//
// releaseCard(known, { go, onGo, onCheck, reinstall, installedHere })
//   `go`       the words of the button while a newer release is there; %1 becomes
//              its version. A partly installed release has "Finish the update"
//   `onGo(version, { reinstall })`  pressed: install it, or put the release that
//              already runs into the other root once more
//   `onCheck(state)`  told whenever the card's state changes: a check began or ended
//   `reinstall` false: no "Reinstall %1" button when the running release is the
//              newest (the Updater offers none)
//   `installedHere` { version, note }: that release is in the other root already;
//              the note is said and the install button is not offered
//
// releaseRun(id, record)
//   The page of a release run (`recab update --json`, `recupdate apply --json`):
//   the steps and their progress as they come, Stop, the output, and the result.
//   `record` is the run's run.json, as /api/runs says it.
//
// askRestart(options, { onGo, onCancel })   restartNow(show, again)
//   The question before a restart, and the restart. The Roots page, the Updater
//   page, the Overview and a release run share them.
//
// whatRunSaid(id)
//   The events and the lines of a finished run that a page needs later, read
//   once.

import { ask, change, follow, hello, runs, stop } from "../api.js";
import { el } from "./dom.js";
import { button, copyForAgent, panel, problem, say, stack } from "./panel.js";
import { before } from "./before.js";
import { backOf, track } from "./run.js";
import { bar, sequence } from "./steps.js";
import { bytes, cap, eventLine, plain, quiet, refusalText, when } from "./words.js";
import { go, flash, setStatus } from "./frame.js";

// Where recupdate says what a stale or refused channel means (`CHANNEL_HELP_URL`).
const CHANNEL_HELP = "https://levitateos.org/security/channel";

// What the person is told about the password, as it is now. Asked when the
// question is built, because administrator access can be turned on or off
// between two pages.
export async function adminLine() {
  const said = await quiet(hello());
  return said && said.admin
    ? "Administrator access is on, so no password is asked."
    : "Administrator access is off: your password is asked first.";
}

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

export function releaseCard(known, { go: goWords = "", onGo, onCheck, reinstall = false, installedHere = null } = {}) {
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
      const answer = await ask("release.check");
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
    const hereAlready = s.kind === "available" && installedHere && installedHere.version === s.version;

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
        if (hereAlready) children.push(el("strong", {}, installedHere.note));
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
      row.push(button(words, { main: true, onPress: () => onGo(s.version, { reinstall: false }) }));
    }
    if (s.kind === "up-to-date" && reinstall && onGo && s.installedVersion) {
      row.push(
        button(`Reinstall ${s.installedVersion}`, {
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

// The events a page needs of a finished run (`step`, `done`, `failed`,
// `hidden_settings`) and the lines recab wrote on its own (`recab: …`), read
// once: a finished run does not change. A run that is no longer there says
// nothing.
export async function whatRunSaid(id) {
  if (said.has(id)) return said.get(id);
  const events = [];
  const text = [];
  try {
    await follow(id, 0, (line) => {
      if (!line) return;
      if (line.event) {
        const kind = line.event.event;
        if (kind === "failed" || kind === "done" || kind === "hidden_settings") events.push(line.event);
      } else if (line.text && String(line.text).includes("recab:") && text.length < 100) {
        text.push(plain(String(line.text)));
      }
    });
  } catch {
    // Not there any more.
  }
  const answer = { events, text };
  said.set(id, answer);
  return answer;
}

// ------------------------------------------------------------- a run

export function releaseRun(id, record) {
  const host = stack();
  const abort = new AbortController();
  track(abort);
  const state = {
    op: record.op || "",
    title: record.title || "",
    command: record.command || "",
    subtitle:
      record.op === "release.apply"
        ? "This system's one root is being updated."
        : "The other root is overwritten and updated. The booted root is not changed.",
    version: "",
    reinstall: Boolean(record.args && record.args.reinstall),
    steps: [],
    notes: [],
    lines: [],
    hidden: null,
    done: null,
    failed: null,
    ended: null,
    total: 0,
    doneBytes: 0,
    // Whether the run can be stopped at all (its record), and whether it is
    // right now (recab's `stoppable` events).
    recordStoppable: record.stoppable !== false,
    eventStoppable: true,
    stopPart: "",
    stopSeconds: 0,
    stopping: false,
    finished: false,
    outcome: "",
  };
  let stopButton = null;
  let stopNote = null;
  let stepsList = null;
  let progress = null;
  let notesBox = null;
  let outputBox = null;
  let verdict = null;
  let titleNode = null;
  let subtitleNode = null;

  // With the roots' names and the release known, the heading says them, as the question did.
  function headingWords() {
    const names = state.rootNames;
    if (state.op !== "recab.update" || !names) return [state.title || "Installing the release", state.subtitle];
    const version = state.version || (record.args && record.args.version) || "";
    return [
      version ? `Installing release ${version} into ${names.other}` : `Installing the newest release into ${names.other}`,
      `${cap(names.other)} is overwritten and updated. ${cap(names.booted)} is not changed.`,
    ];
  }

  function draw() {
    const [title, subtitle] = headingWords();
    titleNode = el("h1", {}, title);
    subtitleNode = el("p", {}, subtitle || "");
    const heading = el("div", { class: "hd" }, el("div", {}, titleNode, subtitleNode));
    const stopRow = state.finished ? null : stopButtonRow();
    stepsList = el("ol", { class: "seq" });
    progress = el("div", {});
    notesBox = el("div", {});
    outputBox = el("pre", { class: "code", tabindex: "0", "aria-label": "Output" });
    verdict = el("div", { class: "stack" });
    host.replaceChildren(
      ...[
        heading,
        stopRow,
        verdict,
        el("section", { class: "panel" }, stepsList, progress, notesBox),
        el("div", { class: "row" }, el("h2", {}, "Output"), el("span", { class: "sp" }), copyForAgent(() => forAgent())),
        outputBox,
      ].filter(Boolean),
    );
    drawOutput();
    drawSteps();
    drawProgress();
    drawNotes();
    updateStop();
    // A question that was cancelled goes back to the result it came from.
    if (state.finished) drawVerdict();
  }

  function stopButtonRow() {
    stopButton = button("Stop", { onPress: askStop });
    stopNote = el("span", { class: "dim" });
    return el("div", { class: "row" }, stopButton, stopNote);
  }

  function lastStep() {
    return state.steps[state.steps.length - 1] || null;
  }

  // Steps 4 and 5 of `recab update` hold no place to stop at.
  function stepLocked() {
    const step = lastStep();
    return state.op === "recab.update" && step !== null && step.n >= 4;
  }

  function drawOutput() {
    if (!outputBox) return;
    const lines = [];
    if (state.command) lines.push(el("span", { class: "ln" }, `$ ${state.command}`));
    for (const line of state.lines) lines.push(el("span", { class: "ln" }, line));
    outputBox.replaceChildren(...lines);
  }

  function stepText(step) {
    return step.of > 0 ? `Step ${step.n} of ${step.of}: ${step.text}` : step.text;
  }

  function drawSteps() {
    if (!stepsList) return;
    const rows = state.steps.map((step, index) => {
      const last = index === state.steps.length - 1;
      let tone = last ? "run" : "done";
      if (state.finished && !isGood() && last) tone = "fail";
      if (state.finished && isGood()) tone = "done";
      return { text: stepText(step), state: tone, number: step.n };
    });
    const next = sequence(rows);
    stepsList.replaceWith(next);
    stepsList = next;
  }

  function drawProgress() {
    if (!progress) return;
    if (state.finished || state.total <= 0) {
      progress.replaceChildren();
      return;
    }
    const part = Math.min(1, state.doneBytes / state.total);
    progress.replaceChildren(bar(part), el("p", { class: "dim" }, `${bytes(state.doneBytes)} of ${bytes(state.total)}`));
  }

  function drawNotes() {
    if (!notesBox) return;
    const lines = [...state.notes];
    if (state.hidden) {
      const release = state.hidden.version || state.version || "";
      const entries = Array.isArray(state.hidden.entries) ? state.hidden.entries : [];
      if (entries.length > 0) {
        lines.push(`${entries.length} of your settings hide files release ${release} ships:`);
        for (const entry of entries) {
          const kind =
            entry.kind === "whiteout"
              ? "you removed it"
              : entry.kind === "opaque"
                ? "your folder hides the files in it"
                : "your version hides the shipped one";
          lines.push(
            `${entry.path || ""} (${kind}). Way back: "Reset setting" on The two roots, or ` +
              `'recab settings reset ${entry.path || ""}'.`,
          );
        }
      }
    }
    notesBox.replaceChildren(...lines.map((line) => el("p", { class: "dim" }, line)));
  }

  function canStop() {
    return state.recordStoppable && state.eventStoppable && !stepLocked();
  }

  function updateStop() {
    if (!stopButton || !stopNote) return;
    if (state.stopping) {
      stopButton.replaceChildren("Stopping…");
      stopButton.disabled = true;
      stopNote.textContent = "It stops after the current step.";
      return;
    }
    stopButton.replaceChildren("Stop");
    stopButton.disabled = !canStop();
    if (!state.recordStoppable) {
      stopNote.textContent = "This update cannot be stopped.";
    } else if (!state.eventStoppable) {
      stopNote.textContent = state.stopPart
        ? `${state.stopPart} cannot be stopped once begun. It takes up to ${state.stopSeconds} s.`
        : "This part cannot be stopped once begun.";
    } else if (stepLocked()) {
      stopNote.textContent = `Step ${lastStep().n} cannot be stopped once begun.`;
    } else {
      stopNote.textContent = "It stops after the current step. What is already done stays.";
    }
  }

  async function askStop() {
    if (state.stopping || state.finished || !canStop()) return;
    state.stopping = true;
    updateStop();
    try {
      await stop(id);
    } catch (error) {
      state.stopping = false;
      updateStop();
      flash(refusalText(error) || "The run could not be asked to stop.");
    }
  }

  function isGood() {
    return state.outcome === "done" || state.outcome === "up-to-date";
  }

  function stopped() {
    const failed = state.failed || {};
    const end = state.ended || {};
    return failed.class === "stopped" || Number(failed.code) === 23 || Number(end.code) === 23;
  }

  function cutOff() {
    const end = state.ended;
    return !end || ((end.code === null || end.code === undefined) && (end.signal === null || end.signal === undefined));
  }

  function forAgent() {
    const parts = [];
    if (state.failed) parts.push(state.failed.error || "");
    parts.push(...state.steps.map(stepText));
    parts.push(...state.notes);
    parts.push(...state.lines);
    return parts.filter(Boolean).join("\n");
  }

  function onLine(line) {
    if (!line) return;
    if (line.text !== undefined) {
      // Recipe's events and recab's own error come on as JSON lines: they are
      // not output (recab's error is said once, by the verdict).
      const text = plain(String(line.text));
      if (!eventLine(text)) {
        state.lines.push(text);
        drawOutput();
      }
      return;
    }
    const event = line.event || {};
    switch (event.event) {
      case "step":
        state.steps.push({ n: Number(event.n || 0), of: Number(event.of || 0), text: event.text || "" });
        state.total = 0;
        state.doneBytes = 0;
        if (event.of) setStatus(`Installing the release: step ${event.n} of ${event.of}`);
        drawSteps();
        drawProgress();
        updateStop();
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

  function finish() {
    state.finished = true;
    state.outcome = cutOff()
      ? "cut"
      : stopped()
        ? "stopped"
        : Number(state.ended.code) === 0 && state.done
          ? state.done.up_to_date
            ? "up-to-date"
            : "done"
          : "failed";
    draw();
  }

  // The letters of the roots this run named itself; none when it named none.
  function otherWords() {
    return state.done && state.done.root ? `root ${state.done.root}` : "the other root";
  }

  function bootedWords() {
    return state.done && state.done.previous ? `root ${state.done.previous}` : "the booted root";
  }

  function drawVerdict() {
    if (!verdict) return;
    const end = state.ended || {};
    const version = state.done ? state.done.version || "" : "";
    const apply = state.op === "release.apply";
    const back = backOf(state.op);
    const buttons = [];

    if (state.outcome === "done") {
      setStatus(
        apply
          ? `Release ${version} is installed.`
          : state.done.next_boot === "choose-in-menu"
            ? `Release ${version} is in ${otherWords()}.`
            : `Release ${version} is in ${otherWords()}. It starts at the next boot, once.`,
      );
      const where = apply
        ? `Release ${version} is installed. Restart the computer to use it. The previous kernel stays as a second boot entry.`
        : `${cap(otherWords())} holds release ${version} now. ${cap(bootedWords())} keeps running until you restart.`;
      const picked = apply
        ? null
        : state.done.next_boot === "choose-in-menu"
          ? say(
              state.done.menu
                ? `${cap(otherWords())} was not picked for the next boot: ${state.done.menu}`
                : `${cap(otherWords())} was not picked for the next boot: choose it in the boot menu.`,
            )
          : say(`${cap(otherWords())} starts at the next boot, once.`);
      verdict.replaceChildren(
        panel(
          apply ? `Release ${version} is installed` : `Release ${version} is installed in ${otherWords()}`,
          { tone: "ready" },
          say(where),
          picked,
        ),
      );
      if (state.done.restart_needed !== false) buttons.push(button("Restart now", { main: true, onPress: askRestartNow }));
      buttons.push(button("Later", { onPress: () => go(back) }));
    } else if (state.outcome === "up-to-date") {
      setStatus(`Release ${version} is up to date.`);
      verdict.replaceChildren(
        panel(
          `Release ${version} is up to date`,
          { tone: "plain" },
          say(
            apply
              ? `This system already runs release ${version}. Nothing was changed.`
              : `This computer already runs release ${version}. Nothing was changed, and ${otherWords()} was not touched.`,
          ),
        ),
      );
      if (!apply && version) {
        buttons.push(button(`Reinstall ${version}`, { onPress: () => go(`/roots?reinstall=${encodeURIComponent(version)}`) }));
      }
      buttons.push(button("Back", { onPress: () => go(back) }));
    } else if (state.outcome === "stopped") {
      setStatus("The release was not installed. The run was stopped.");
      verdict.replaceChildren(
        panel(
          "The update was stopped",
          { tone: "plain" },
          say(
            apply
              ? "The update stopped at the end of a step. Running it again carries on from where it stopped."
              : `${cap(otherWords())} is not updated. The running system was not changed, and the next start still uses it. The next try overwrites ${otherWords()}.`,
          ),
        ),
      );
      buttons.push(button("Back", { onPress: () => go(back) }));
    } else if (state.outcome === "cut") {
      setStatus("The release run was cut off.");
      verdict.replaceChildren(
        panel(
          "This run was cut off",
          { tone: "wrong" },
          say("recweb stopped while this run was going, or the computer stopped. Nothing here says how the command ended."),
          say(
            apply
              ? "Run the update again to see where it got to: it carries on from where it stopped."
              : "Run the update again to see where it got to: it overwrites the other root.",
          ),
        ),
      );
      buttons.push(button("Back", { onPress: () => go(back) }));
    } else {
      setStatus("The release was not installed.");
      const failed = state.failed || {};
      const reason = failed.error || "The command stopped without saying why.";
      const code = Number(end.code);
      const lines = [];
      if (failed.class === "partial_update") {
        lines.push("The other root is half-written and cannot be started. Run the copy or the update again: either one overwrites it.");
      } else if (failed.class === "permission") {
        lines.push("recab did not have the administrator's rights, so nothing was changed. Try again and give the administrator password.");
      } else if (failed.class === "backend_unavailable") {
        lines.push("recab could not use this computer's boot settings (the reason is above). The booted root keeps starting.");
      } else if (code === 21 && String(reason).includes("recab keep")) {
        lines.push("The booted root is not kept yet, so nothing was written into the other root. Keep the booted root, then install the update.");
      }
      // A refusal (exit 21) and a missing right come before anything is written.
      const untouched = code === 21 || failed.class === "permission";
      const note = untouched
        ? "Nothing was written. The running system was not changed, and the next start still uses it."
        : apply
          ? "The running system was not changed, and the next start still uses it. Some files of this system may be new and some old. Run the update again to finish it: it carries on from where it stopped. The first screen offers it."
          : "The running system was not changed, and the next start still uses it. The other root may be half changed; the next try overwrites it.";
      verdict.replaceChildren(
        panel(
          "The update stopped",
          { tone: "wrong" },
          say(reason),
          say(note),
          ...lines.map((line) => say(line)),
          el("div", { class: "row" }, copyForAgent(() => forAgent())),
        ),
      );
      if (code === 21 && String(reason).includes("changed after recab or Recipe last wrote it")) {
        buttons.push(button("Discard the changes", { onPress: () => askDiscard() }));
      }
      if (code === 21 && String(reason).includes("recab keep")) {
        buttons.push(button("Keep this root", { onPress: () => askKeep() }));
      }
      buttons.push(button("Back", { onPress: () => go(back) }));
    }
    verdict.appendChild(el("div", { class: "row" }, ...buttons));
  }

  async function askRestartNow() {
    const done = state.done || {};
    const menu = done.next_boot === "choose-in-menu";
    const apply = state.op === "release.apply";
    const question = await askRestart(
      {
        starts: menu || apply ? "" : done.root || "",
        nextOnce: !menu,
        singleRoot: apply,
        note: menu && done.menu ? `${cap(otherWords())} is chosen in the boot menu: ${done.menu}` : "",
      },
      { onGo: () => restartNow(show, () => draw()), onCancel: () => draw() },
    );
    show(question);
  }

  // What the system is now: these questions are about the next change, not
  // about the run that was.
  async function rootsNow() {
    const status = await quiet(ask("recab.status"));
    return {
      booted: status && status.booted ? `root ${status.booted}` : "the booted root",
      other: status && status.other ? `root ${status.other}` : "the other root",
    };
  }

  async function askDiscard() {
    const roots = await rootsNow();
    const version = state.version || (state.done ? state.done.version : "") || "";
    const happens = [
      `${cap(roots.other)} was changed after recab or Recipe last wrote it. Those changes are lost. 'recab compare' lists them.`,
      `${cap(roots.other)} is overwritten with a fresh copy of ${roots.booted}${version ? `, and release ${version} is installed into it` : ""}.`,
      await adminLine(),
    ];
    show(
      before({
        title: `Discard the changes made to ${roots.other} by hand?`,
        happens,
        command: `recab update ${state.reinstall ? "--reinstall " : ""}--discard-changes --stop-on-stdin-close --json`,
        go: version ? `Discard the changes and install ${version}` : "Discard the changes",
        onGo: () => start({ discard: true, reinstall: state.reinstall }),
        onCancel: () => draw(),
      }),
    );
  }

  async function askKeep() {
    const roots = await rootsNow();
    show(
      before({
        title: `Keep ${roots.booted}?`,
        happens: [
          `${cap(roots.booted)} becomes the boot default now: it starts at every boot from now on.`,
          "Making the other root a copy, installing an update and Recipe's system changes can run again.",
          await adminLine(),
        ],
        command: "recab keep --json",
        go: `Keep ${roots.booted}`,
        onGo: async () => {
          try {
            await change("recab.keep");
          } catch (error) {
            flash(refusalText(error) || "The root was not kept.");
            draw();
            return;
          }
          show(
            panel(
              `${cap(roots.booted)} is kept`,
              { tone: "plain" },
              say(`${cap(roots.booted)} is the boot default now. Run the update again to write ${roots.other}.`),
              el("div", { class: "row" }, button("Back", { onPress: () => go(backOf(state.op)) })),
            ),
          );
        },
        onCancel: () => draw(),
      }),
    );
  }

  async function start(args) {
    try {
      const answer = await change("recab.update", args);
      if (answer && answer.run) go(`/run/${answer.run}`);
    } catch (error) {
      flash(refusalText(error) || "The update did not start.");
      draw();
    }
  }

  function show(element) {
    host.replaceChildren(element);
  }

  // ---------------------------------------------------------- the run itself

  draw();
  rootsNow().then((names) => {
    state.rootNames = names;
    const [title, subtitle] = headingWords();
    if (titleNode && titleNode.isConnected) titleNode.textContent = title;
    if (subtitleNode && subtitleNode.isConnected) subtitleNode.textContent = subtitle || "";
  });

  (async () => {
    try {
      state.ended = await follow(id, 0, onLine, abort.signal);
    } catch (error) {
      if (abort.signal.aborted) return;
      verdict.replaceChildren(
        panel(
          "This run is no longer there",
          { tone: "plain" },
          say(refusalText(error) || "recweb does not have this run."),
          el("div", { class: "row" }, button("Back", { onPress: () => go(backOf(state.op)) })),
        ),
      );
      return;
    }
    finish();
  })();

  return host;
}

// ------------------------------------------------------------- a restart

// The page before a restart: which root or release starts, who else is signed
// in, and whether a change is going that the restart would cut off. Answers
// are asked now, not when the page was read.
export async function askRestart(
  { starts = "", nextOnce = false, singleRoot = false, note = "" } = {},
  { onGo, onCancel } = {},
) {
  const [who, listed, admin] = await Promise.all([quiet(ask("system.who")), quiet(runs()), adminLine()]);
  const others = who && Array.isArray(who.others) ? who.others : null;
  const going = (Array.isArray(listed) ? listed : []).filter((one) => !one.end && one.running);
  const where = singleRoot
    ? "It starts with the new kernel; the previous kernel is the second boot entry."
    : starts
      ? `Root ${starts}, ${nextOnce ? "picked for this one boot," : "the boot default,"} starts.`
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
    title: "Restart now?",
    happens: [
      "The server restarts at once. Anything unsaved is lost.",
      where,
      note,
      ...going.map((one) => `${one.title || one.op} is still running. The restart cuts it off.`),
      signedIn,
      "This page waits for the server and asks you to sign in again when it answers. If it stays away for 5 minutes, the page says what to look at.",
      admin,
    ].filter(Boolean),
    command: "reboot",
    go: "Restart now",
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
    show(problem(error, again));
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
