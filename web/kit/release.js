// The release of the whole system: whether a newer one exists, the page of a
// release run, and the question before a restart. Brief 5.
//
// releaseCard(known, { go, onGo, onCheck, reinstall })
//   `known` is the answer of `release.known`: { installed, check }
//     installed  what /usr/lib/levitate/release.json says: { os, version, serial, date }
//     check      what the daily check wrote, as `recupdate check --json` writes it
//                (absent: nothing has checked yet)
//   `go`       the words of the button while a newer release is there; %1 becomes
//              its version
//   `onGo(version, { reinstall })`  pressed: install it, or put the release that
//              already runs into the other root once more
//   `onCheck`  told when "Check for updates" is pressed; the card asks by itself
//   `reinstall` false: no "Reinstall %1" button when the running release is the
//              newest (the Updater offers none)
//
// releaseRun(id, { onEnd })
//   The page of a release run (`recab update --json`, `recupdate apply --json`):
//   the steps and their progress as they come, Stop, the output, and the result.
//   `onEnd(end)` is told the end the run's folder holds.
//
// askRestart(options, { onGo, onCancel })
//   The question before a restart, with who else is signed in (`system.who`).
//   The Roots page, the Updater page and a release run share it.
//
// whenText(iso)
//   An RFC 3339 time in the person's words: recab writes its times that way.

import { ask, change, follow, runs, stop } from "../api.js";
import { el } from "./dom.js";
import { button, copyForAgent, panel } from "./panel.js";
import { before } from "./before.js";
import { bar, sequence } from "./steps.js";
import { bytes, when } from "./words.js";
import { go, flash } from "./frame.js";

// Where recupdate says what a stale or refused channel means (`CHANNEL_HELP_URL`).
const CHANNEL_HELP = "https://levitateos.org/security/channel";

// What every page of brief 5 says about the password. The apps say "You are
// asked for the administrator password." or "It runs as you"; in recweb the
// person turns administrator access on once, and the page cannot read whether
// it is on, so the sentence is true either way.
const ADMIN = "If administrator access is off, your password is asked before it starts.";

// The frame makes .page a column with a gap for each of its children; a page
// returns one element, so its sections are stacked here.
const STACK = "display: flex; flex-direction: column; gap: 14px; max-width: 1160px; width: 100%";

function body(...children) {
  return el("div", { style: STACK }, ...pack(children));
}

function pack(list) {
  return list.filter((one) => one !== null && one !== undefined && one !== false);
}

// release.js keeps the Updater's notice for the person, as the app keeps it in
// QSettings: written by the page of a finished `recupdate apply`, read by the
// Updater page. The keys are shared with web/pages/updater.js.
const RESTART_FOR = "recweb.updater.restartFor";
const INSTALLED = "recweb.updater.installed";

function remember(key, value) {
  try {
    window.localStorage.setItem(key, value);
  } catch {
    // A browser that keeps no storage just does not keep the notice.
  }
}

function forget(key) {
  try {
    window.localStorage.removeItem(key);
  } catch {
    // Nothing to forget.
  }
}

// ------------------------------------------------------------- the words

const OS_NAMES = { emberos: "EmberOS", levitateos: "LevitateOS", acornos: "AcornOS" };

function osName(os) {
  return OS_NAMES[os] || os || "";
}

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
function installedWords(os, version) {
  if (!version) return "an unknown release";
  const name = osName(os);
  return name ? `${name} ${version}` : `release ${version}`;
}

// What `recupdate check --json` said, as ReleaseState in gui/kit/release.h holds
// it. `kind` is "not-checked", "checking", "up-to-date", "available" or "failed".
function parseCheck(answer) {
  const state = {
    kind: "not-checked",
    os: "",
    installedVersion: "",
    installedSerial: 0,
    version: "",
    serial: 0,
    date: "",
    notes: "",
    downloadBytes: 0,
    checkedAt: "",
    fromFile: false,
    automatic: true,
    interrupted: null,
    error: "",
    stale: "",
  };
  if (!answer || typeof answer !== "object") return state;
  const schema = Number(answer.schema ?? 1);
  if (schema > 1) {
    state.kind = "failed";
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
  } else {
    state.kind = "up-to-date";
  }
  return state;
}

// ------------------------------------------------------------- the card

export function releaseCard(known, { go: goWords = "", onGo, onCheck, reinstall = false } = {}) {
  const host = el("div", {});
  const release = known && known.installed && typeof known.installed === "object" ? known.installed : {};
  const daily = known && known.check && typeof known.check === "object" ? parseCheck(known.check) : null;
  let state = daily ? { ...daily, fromFile: true } : { ...parseCheck(null) };
  // The release this system runs, from the release file when the check's answer
  // does not name it (nothing has checked yet).
  const fileVersion = release.version || "";
  const fileSerial = Number(release.serial || 0);
  const fileOs = release.os || "";
  // What the failed check keeps saying about the daily check.
  let automatic = state.automatic;

  const running = () => ({
    os: state.os || fileOs,
    version: state.installedVersion || fileVersion,
    serial: state.installedSerial || fileSerial,
  });

  async function check() {
    if (onCheck) onCheck();
    state = { ...parseCheck(null), kind: "checking", automatic, os: fileOs, installedVersion: fileVersion, installedSerial: fileSerial };
    render();
    try {
      const answer = await ask("release.check");
      state = parseCheck(answer);
      state.fromFile = false;
    } catch (error) {
      state = { ...parseCheck(null), kind: "failed", error: `\`recupdate check --json\` failed: ${reasonOf(error)}` };
      state.automatic = automatic;
    }
    automatic = state.automatic;
    render();
  }

  function reasonOf(error) {
    const said = (error && (error.text || error.message)) || "";
    return said.trim() || "it stopped without saying why.";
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

    switch (s.kind) {
      case "not-checked": {
        title = "Not checked yet";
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
        title = `Release ${s.version} is available`;
        let said = `This system runs ${installedWords(s.os, s.installedVersion)}.`;
        if (s.date) said += ` Released ${dayText(s.date)}.`;
        if (s.downloadBytes > 0) said += ` Download size: ${bytes(s.downloadBytes)}.`;
        children.push(el("p", {}, said));
        if (s.notes) {
          children.push(
            el(
              "a",
              { class: "l", href: s.notes, target: "_blank", rel: "noopener noreferrer" },
              `Read what is new in release ${s.version}`,
            ),
          );
        }
        break;
      }
      case "failed": {
        title = "The check did not work";
        children.push(el("p", {}, ...linkedParts(s.error)));
        // What the automatic check found earlier still holds without the network.
        if (daily && daily.kind === "available") {
          const at = daily.checkedAt ? ` on ${whenText(daily.checkedAt)}` : "";
          children.push(
            el(
              "p",
              { class: "dim" },
              daily.automatic
                ? `The automatic check${at} found release ${daily.version}.`
                : `The automatic check${at} found release ${daily.version}, before automatic checks were turned off.`,
            ),
          );
        }
        break;
      }
    }

    if (s.stale && (s.kind === "up-to-date" || s.kind === "available")) {
      children.push(
        el(
          "p",
          {},
          el("strong", {}, "The update channel may be out of date."),
          " ",
          ...linkedParts(s.stale),
        ),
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
      children.push(
        el(
          "p",
          { class: "dim" },
          s.automatic
            ? `Found by the automatic check on ${whenText(s.checkedAt)}.`
            : `Found by the automatic check on ${whenText(s.checkedAt)}, before automatic checks were turned off.`,
        ),
      );
    } else if (s.checkedAt && !s.fromFile) {
      children.push(el("p", { class: "dim" }, `Checked ${whenText(s.checkedAt)}.`));
    }

    const row = [];
    const checkButton = button(s.kind === "failed" ? "Check again" : "Check for updates", {
      off: s.kind === "checking",
      onPress: check,
    });
    row.push(checkButton);
    if (s.kind === "available" && goWords && onGo) {
      const words = goWords.includes("%1") ? goWords.replace("%1", s.version) : goWords;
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
  }

  render();
  return host;
}

// ------------------------------------------------------------- a run

export function releaseRun(id, { onEnd } = {}) {
  const host = body();
  const state = {
    op: "",
    title: "",
    command: "",
    subtitle: "",
    version: "",
    reinstall: false,
    root: "",
    booted: "",
    steps: [],
    notes: [],
    lines: [],
    hidden: null,
    done: null,
    failed: null,
    ended: null,
    total: 0,
    doneBytes: 0,
    stoppable: true,
    stopPart: "",
    stopSeconds: 0,
    stopping: false,
    finished: false,
    outcome: "",
  };
  let head = null;
  let stopRow = null;
  let stopButton = null;
  let stopNote = null;
  let stepsList = null;
  let progress = null;
  let notesBox = null;
  let outputBox = null;
  let verdict = null;

  function draw() {
    head = el(
      "div",
      { class: "hd" },
      el(
        "div",
        {},
        el("h1", {}, state.title || "Installing the release"),
        state.subtitle ? el("p", {}, state.subtitle) : null,
      ),
    );
    stopRow = state.finished ? null : stopButtonRow();
    stepsList = el("ol", { class: "seq" });
    progress = el("div", {});
    notesBox = el("div", {});
    outputBox = el("pre", { class: "code", tabindex: "0", "aria-label": "Output" });
    verdict = el("div", {});
    host.replaceChildren(
      ...pack([
        head,
        stopRow,
        verdict,
        el("section", { class: "panel" }, stepsList, progress, notesBox),
        el(
          "div",
          { class: "row" },
          el("h2", {}, "Output"),
          el("span", { class: "sp" }),
          copyForAgent(() => forAgent()),
        ),
        outputBox,
      ]),
    );
    drawOutput();
    drawSteps();
    drawProgress();
    drawNotes();
  }

  function stopButtonRow() {
    stopButton = button("Stop", { onPress: askStop });
    stopNote = el("span", { class: "dim" }, "It stops after the current step. What is already done stays.");
    return el("div", { class: "row" }, stopButton, stopNote);
  }

  function drawOutput() {
    if (!outputBox) return;
    const lines = [];
    if (state.command) lines.push(el("span", { class: "ln" }, `$ ${state.command}`));
    for (const line of state.lines) lines.push(el("span", { class: "ln" }, line));
    outputBox.replaceChildren(...lines);
  }

  function drawSteps() {
    if (!stepsList) return;
    const rows = state.steps.map((step, index) => {
      const last = index === state.steps.length - 1;
      let tone = last ? "run" : "done";
      if (state.finished && !isGood() && last) tone = "fail";
      if (state.finished && isGood()) tone = "done";
      return {
        text: step.of > 0 ? `Step ${step.n} of ${step.of}: ${step.text}` : step.text,
        state: tone,
        number: step.n,
      };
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
    progress.replaceChildren(
      bar(part),
      el("p", { class: "dim" }, `${bytes(state.doneBytes)} of ${bytes(state.total)}`),
    );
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
          const kind = entry.kind === "whiteout"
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

  function updateStop() {
    if (!stopButton || !stopNote) return;
    if (state.stopping) {
      stopButton.replaceChildren("Stopping…");
      stopButton.disabled = true;
      stopNote.textContent = "It stops after the current step.";
      return;
    }
    stopButton.replaceChildren("Stop");
    stopButton.disabled = !state.stoppable;
    stopNote.textContent = state.stoppable
      ? "It stops after the current step. What is already done stays."
      : state.stopPart
        ? `${state.stopPart} cannot be stopped once begun. It takes up to ${state.stopSeconds} s.`
        : "This part cannot be stopped once begun.";
  }

  async function askStop() {
    if (state.stopping || state.finished) return;
    state.stopping = true;
    updateStop();
    try {
      await stop(id);
    } catch (error) {
      state.stopping = false;
      updateStop();
      flash((error && (error.text || error.message)) || "The run could not be asked to stop.");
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
    return !end || (end.code === null || end.code === undefined) && (end.signal === null || end.signal === undefined);
  }

  function forAgent() {
    const parts = [];
    if (state.failed) parts.push(state.failed.error || "");
    parts.push(...state.steps.map((step) => (step.of > 0 ? `Step ${step.n} of ${step.of}: ${step.text}` : step.text)));
    parts.push(...state.notes);
    parts.push(...state.lines);
    return pack(parts).join("\n");
  }

  function onLine(line) {
    if (!line) return;
    if (line.text !== undefined) {
      state.lines.push(String(line.text));
      drawOutput();
      return;
    }
    const event = line.event || {};
    switch (event.event) {
      case "step":
        state.steps.push({ n: Number(event.n || 0), of: Number(event.of || 0), text: event.text || "" });
        state.total = 0;
        state.doneBytes = 0;
        drawSteps();
        drawProgress();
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
        if (event.value === false) {
          state.stoppable = false;
          state.stopPart = event.part || "";
          state.stopSeconds = Number(event.seconds || 0);
        } else {
          state.stoppable = true;
          state.stopPart = "";
          state.stopSeconds = 0;
        }
        if (!state.stopping) updateStop();
        break;
      default:
        break;
    }
  }

  function finish() {
    state.finished = true;
    state.stoppable = false;
    state.outcome = cutOff()
      ? "cut"
      : stopped()
        ? "stopped"
        : Number(state.ended.code) === 0 && state.done
          ? (state.done.up_to_date ? "up-to-date" : "done")
          : "failed";
    draw();
    drawVerdict();
    if (onEnd) onEnd(state.ended);
  }

  function drawVerdict() {
    if (!verdict) return;
    const end = state.ended || {};
    const version = state.done ? state.done.version || "" : "";
    const apply = state.op === "release.apply";
    const back = apply ? "/updater" : "/roots";
    const buttons = [];

    if (state.outcome === "done") {
      const root = state.done.root || state.root || "the other root";
      const where = apply
        ? `Release ${version} is installed. Restart the computer to use it. The previous kernel stays as a second boot entry.`
        : `Root ${root} holds release ${version} now. Root ${state.booted || "the booted root"} keeps running until you restart.`;
      const picked = apply
        ? el("p", {}, "The previous kernel is the second boot entry until the restart.")
        : state.done.next_boot === "choose-in-menu"
          ? el(
              "p",
              {},
              state.done.menu
                ? `Root ${root} was not picked for the next boot: ${state.done.menu}`
                : `Root ${root} was not picked for the next boot: choose it in the boot menu.`,
            )
          : el("p", {}, `Root ${root} starts at the next boot, once.`);
      verdict.replaceChildren(
        panel(`Release ${version} is installed${apply ? "" : ` in root ${root}`}`, { tone: "ready" }, el("p", {}, where), picked),
      );
      if (apply) {
        // The Updater's first screen keeps this notice until the restart.
        remember(RESTART_FOR, version);
        remember(INSTALLED, "1");
      }
      if (state.done.restart_needed !== false) buttons.push(button("Restart now", { main: true, onPress: askRestartNow }));
      buttons.push(button("Later", { onPress: () => go(back) }));
    } else if (state.outcome === "up-to-date") {
      const root = state.done.root || state.root || "the other root";
      verdict.replaceChildren(
        panel(
          `Release ${version} is up to date`,
          { tone: "plain" },
          el("p", {}, apply
            ? `This system already runs release ${version}. Nothing was changed.`
            : `This computer already runs release ${version}. Nothing was changed, and root ${root} was not touched.`),
          el("p", { class: "dim" }, "Reinstall it from the first page to put it in place once more."),
        ),
      );
      buttons.push(button("Back", { onPress: () => go(back) }));
    } else if (state.outcome === "stopped") {
      verdict.replaceChildren(
        panel(
          "The update was stopped",
          { tone: "plain" },
          el("p", {}, apply
            ? "The update stopped at the end of a step. Running it again carries on from where it stopped."
            : `Root ${state.root || "the other root"} is not updated. The running system was not changed, and the next start still uses it. The next try overwrites root ${state.root || "the other root"}.`),
        ),
      );
      buttons.push(button("Back", { onPress: () => go(back) }));
    } else if (state.outcome === "cut") {
      verdict.replaceChildren(
        panel(
          "This run was cut off",
          { tone: "wrong" },
          el("p", {}, "recweb stopped while this run was going, or the computer stopped. Nothing here says how the command ended."),
          el(
            "p",
            {},
            apply
              ? "Run the update again to see where it got to: it carries on from where it stopped."
              : `Run the update again to see where it got to: it overwrites root ${state.root || "the other root"}.`,
          ),
        ),
      );
      buttons.push(button("Back", { onPress: () => go(back) }));
    } else {
      const failed = state.failed || {};
      const reason = failed.error || "The command stopped without saying why.";
      const root = state.root || "the other root";
      const booted = state.booted || "the booted root";
      const code = Number(end.code);
      const lines = [];
      if (failed.class === "partial_update") {
        lines.push(`Root ${root} is half-written and cannot be started. Run the copy or the update again: either one overwrites it.`);
      } else if (failed.class === "permission") {
        lines.push("recab did not have the administrator's rights, so nothing was changed. Try again and give the administrator password.");
      } else if (failed.class === "backend_unavailable") {
        lines.push(`recab could not use this computer's boot settings (the reason is above). Root ${booted} keeps starting.`);
      } else if (code === 21 && String(reason).includes("recab keep")) {
        lines.push(`Root ${booted} is not kept yet, so nothing was written into root ${root}. Keep root ${booted}, then install the update.`);
      }
      verdict.replaceChildren(
        panel(
          "The update stopped",
          { tone: "wrong" },
          el("p", {}, reason),
          el(
            "p",
            {},
            apply
              ? "The running system was not changed, and the next start still uses it. Some files of this system may be new and some old. Run the update again to finish it: it carries on from where it stopped. The first screen offers it."
              : `The running system was not changed, and the next start still uses it. Root ${root} may be half changed; the next try overwrites it.`,
          ),
          ...lines.map((line) => el("p", {}, line)),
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
    const question = await askRestart(
      {
        starts: menu ? "" : state.root || done.root || "",
        nextOnce: !menu,
        note: menu ? (done.menu ? `Root ${state.root} is chosen in the boot menu: ${done.menu}` : "") : "",
      },
      { onGo: restartNow, onCancel: () => draw() },
    );
    show(question);
  }

  async function restartNow() {
    forget(RESTART_FOR);
    try {
      await change("system.restart");
    } catch (error) {
      flash((error && (error.text || error.message)) || "The restart did not start.");
      return;
    }
    host.replaceChildren(
      panel(
        "Restarting",
        { tone: "plain" },
        el("p", {}, "The computer restarts now."),
        el("p", {}, "This page waits for the server and asks you to sign in again when it answers."),
      ),
    );
  }

  async function askDiscard() {
    const root = state.root || "the other root";
    const version = state.version || (state.done ? state.done.version : "") || "";
    const question = before({
      title: `Discard the changes made to root ${root} by hand?`,
      happens: [
        `Root ${root} was changed after recab or Recipe last wrote it. Those changes are lost. 'recab compare' lists them.`,
        `Root ${root} is overwritten with a fresh copy of root ${state.booted || "the booted root"}${version ? `, and release ${version} is installed into it` : ""}.`,
        ADMIN,
      ],
      command: `recab update ${state.reinstall ? "--reinstall " : ""}--discard-changes --stop-on-stdin-close --json`,
      go: version ? `Discard the changes and install ${version}` : "Discard the changes",
      onGo: () => start({ discard: true, reinstall: state.reinstall }),
      onCancel: () => draw(),
    });
    show(question);
  }

  async function askKeep() {
    const booted = state.booted || "the booted root";
    const question = before({
      title: `Keep root ${booted}?`,
      happens: [
        `Root ${booted} becomes the boot default now: it starts at every boot from now on.`,
        "Making the other root a copy, installing an update and Recipe's system changes can run again.",
        ADMIN,
      ],
      command: "recab keep --json",
      go: `Keep root ${booted}`,
      onGo: async () => {
        try {
          await change("recab.keep");
        } catch (error) {
          flash((error && (error.text || error.message)) || "The root was not kept.");
          draw();
          return;
        }
        host.replaceChildren(
          panel(
            `Root ${booted} is kept`,
            { tone: "plain" },
            el("p", {}, `Root ${booted} is the boot default now. Run the update again to write root ${state.root || "the other root"}.`),
            el("div", { class: "row" }, button("Back", { onPress: () => go("/roots") })),
          ),
        );
      },
      onCancel: () => draw(),
    });
    show(question);
  }

  async function start(args) {
    try {
      const answer = await change("recab.update", args);
      if (answer && answer.run) go(`/run/${answer.run}`);
    } catch (error) {
      flash((error && (error.text || error.message)) || "The update did not start.");
      draw();
    }
  }

  function show(element) {
    host.replaceChildren(element);
  }

  // ---------------------------------------------------------- the run itself

  draw();

  (async () => {
    let record = null;
    try {
      const listed = await runs();
      if (Array.isArray(listed)) record = listed.find((one) => one.id === id) || null;
    } catch {
      record = null;
    }
    if (record) {
      state.op = record.op || "";
      state.title = record.title || "";
      state.command = record.command || "";
      state.reinstall = Boolean(record.args && record.args.reinstall);
      state.stoppable = record.stoppable !== false;
    } else {
      state.stoppable = true;
    }
    if (state.op === "recab.update") {
      try {
        const status = await ask("recab.status");
        if (status && typeof status === "object") {
          state.root = status.other || "";
          state.booted = status.booted || "";
        }
      } catch {
        state.root = "";
      }
    }
    state.subtitle = state.op === "release.apply"
      ? "This system's one root is being updated."
      : state.op === "recab.update"
        ? state.root
          ? `Root ${state.root} is overwritten and updated. Root ${state.booted} is not changed.`
          : "The other root is overwritten and updated. The booted root is not changed."
        : "";
    draw();
    try {
      state.ended = await follow(id, 0, onLine);
    } catch (error) {
      verdict.replaceChildren(
        panel(
          "This run is no longer there",
          { tone: "plain" },
          el("p", {}, (error && (error.text || error.message)) || "recweb does not have this run."),
          el("div", { class: "row" }, button("Back", { onPress: () => go(state.op === "release.apply" ? "/updater" : "/roots") })),
        ),
      );
      return;
    }
    finish();
  })();

  return host;
}

// ------------------------------------------------------------- a restart

export async function askRestart(
  { starts = "", nextOnce = false, singleRoot = false, note = "" } = {},
  { onGo, onCancel } = {},
) {
  let others = null;
  try {
    const answer = await ask("system.who");
    if (answer && Array.isArray(answer.others)) others = answer.others;
  } catch {
    others = null;
  }
  const where = singleRoot
    ? "It starts with the new kernel; the previous kernel is the second boot entry."
    : starts
      ? `Root ${starts}, ${nextOnce ? "picked for this one boot," : "the boot default,"} starts.`
      : "The boot loader's own choice starts.";
  let signedIn;
  if (others === null) signedIn = "Who else is signed in could not be read.";
  else if (others.length === 0) signedIn = "No one else is signed in to this server.";
  else {
    const people = others.length === 1 ? "1 other person is" : `${others.length} other people are`;
    signedIn = `${people} signed in to this server, and everything it serves stops until it is back.`;
  }
  return before({
    title: "Restart now?",
    happens: pack([
      "The computer restarts at once. Anything unsaved is lost.",
      where,
      note,
      signedIn,
      "This page waits for the server and asks you to sign in again when it answers.",
      ADMIN,
    ]),
    command: "/sbin/reboot",
    go: "Restart now",
    onGo,
    onCancel,
  });
}
