// Releases on a system with one root: what it runs, whether a newer release
// exists, installing it in place, finishing an update that stopped, and the
// restart. The Updater app's page. Brief 5.

import { ask, change } from "../api.js";
import { el } from "../kit/dom.js";
import { button, panel, problem } from "../kit/panel.js";
import { before } from "../kit/before.js";
import { askRestart, releaseCard } from "../kit/release.js";
import { go, readAgain } from "../kit/frame.js";
import { bytes } from "../kit/words.js";

// What every page of brief 5 says about the password: the person turns
// administrator access on once, and `change()` asks when it is off.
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

const say = (text) => el("p", {}, text);
const heading = (text) => el("div", { class: "hd" }, el("div", {}, el("h1", {}, text)));

const OS_NAMES = { emberos: "EmberOS", levitateos: "LevitateOS", acornos: "AcornOS" };

// "LevitateOS 1.0"; "release 1.0" when the system is not named; empty when the
// release this system runs could not be read.
function installedText(known) {
  const installed = (known && known.installed) || {};
  const byCheck = (known && known.check && known.check.installed) || {};
  const version = installed.version || byCheck.version || "";
  if (!version) return "";
  const os = installed.os || (known && known.check && known.check.os) || "";
  const name = OS_NAMES[os] || os;
  return name ? `${name} ${version}` : `release ${version}`;
}

// The Updater app keeps, per person, the release installed through it and
// whether an install finished through it at all (QSettings). The browser keeps
// the same two facts; the page of a finished `recupdate apply` writes them
// (web/kit/release.js).
const RESTART_FOR = "recweb.updater.restartFor";
const INSTALLED = "recweb.updater.installed";

function stored(key) {
  try {
    return window.localStorage.getItem(key) || "";
  } catch {
    return "";
  }
}

function forget(key) {
  try {
    window.localStorage.removeItem(key);
  } catch {
    // Nothing to forget.
  }
}

let data = null;
let root = null;

// ---------------------------------------------------------------- drawing

function replacePage(element) {
  root.replaceChildren(element);
}

function show() {
  if (!data.known) {
    replacePage(
      body(
        heading("Updater"),
        problem(data.problem || { kind: "failed", text: "The release of this system could not be read." }, () => readAgain()),
      ),
    );
    return;
  }
  root.replaceChildren(...pack(sections()));
}

function sections() {
  const parts = [heading("Updater")];

  // An earlier install that did not finish comes first: the first thing
  // offered is to finish it.
  if (data.interrupted) {
    parts.push(
      panel(
        "An earlier update did not finish",
        { tone: "wrong" },
        say(
          `Release ${data.interrupted.version} was being installed when it stopped. Until it is finished, ` +
            "some files of this system are new and some are old.",
        ),
        el(
          "div",
          { class: "row" },
          button("Finish the update", { main: true, onPress: () => askApply(data.interrupted.version, true) }),
        ),
      ),
    );
  }

  if (data.restartFor) {
    parts.push(
      panel(
        `Restart to use release ${data.restartFor}`,
        { tone: "open" },
        say(
          `Release ${data.restartFor} is installed. Programs that are running keep their old files until ` +
            "they are restarted.",
        ),
        el("div", { class: "row" }, button("Restart now", { main: true, onPress: () => askRestartQuestion() })),
      ),
    );
  }

  parts.push(el("h2", {}, "Installed release"));
  parts.push(say(installedText(data.known) || "The release this system runs could not be read."));

  parts.push(el("h2", {}, "Updates"));
  parts.push(
    releaseCard(data.known, {
      go: "Install %1",
      onGo: (version) => askApply(version, false),
    }),
  );

  if (!data.installedBefore) {
    parts.push(
      panel(
        "This system has one root",
        { tone: "plain" },
        say("There is no second root to fall back to. The previous kernel stays as a second boot entry."),
      ),
    );
  }
  return parts;
}

// ---------------------------------------------------------------- the changes

function askApply(version, finishing) {
  const available = (data.known && data.known.check && data.known.check.available) || {};
  const download = Number(available.download_bytes || 0);
  const first = finishing
    ? `The install of release ${version} stopped part of the way. It carries on from where it stopped.`
    : download > 0
      ? `Release ${version} is downloaded (${bytes(download)}) and checked before any file changes.`
      : `Release ${version} is downloaded and checked before any file changes.`;
  replacePage(
    before({
      title: finishing ? `Finish installing release ${version}?` : `Install release ${version}?`,
      happens: [
        first,
        "The release is installed into this system's one root. Programs that are running keep their old files " +
          "until they are restarted, so you are asked to restart at the end.",
        "This system has one root, so there is no second root to fall back to. The previous kernel stays as a second boot entry.",
        ADMIN,
      ],
      command: "recupdate apply --json",
      go: finishing ? "Finish the update" : `Install ${version}`,
      onGo: () => apply(),
      onCancel: () => show(),
    }),
  );
}

async function apply() {
  try {
    const answer = await change("release.apply");
    if (answer && answer.run) go(`/run/${answer.run}`);
  } catch (error) {
    replacePage(problem(error, () => show()));
  }
}

async function askRestartQuestion() {
  const question = await askRestart({ singleRoot: true }, { onGo: () => restart(), onCancel: () => show() });
  replacePage(question);
}

async function restart() {
  forget(RESTART_FOR);
  try {
    await change("system.restart");
  } catch (error) {
    replacePage(problem(error, () => show()));
    return;
  }
  replacePage(
    panel(
      "Restarting",
      { tone: "plain" },
      say("The computer restarts now."),
      say("This page waits for the server and asks you to sign in again when it answers."),
    ),
  );
}

// ---------------------------------------------------------------- the page

export const page = {
  path: "/updater",

  async read() {
    const into = {
      known: null,
      problem: null,
      interrupted: null,
      restartFor: stored(RESTART_FOR),
      installedBefore: stored(INSTALLED) === "1",
    };
    try {
      into.known = await ask("release.known");
    } catch (error) {
      const text = (error && (error.text || error.message)) || "recweb could not read the release of this system.";
      into.problem = {
        kind: (error && error.kind) || "failed",
        text,
        message: text,
        command: error && error.command,
        code: error && error.code,
      };
    }
    const check = into.known && into.known.check;
    if (check && check.interrupted && typeof check.interrupted === "object") {
      into.interrupted = { version: check.interrupted.version || "", serial: Number(check.interrupted.serial || 0) };
    }
    const installed = (into.known && into.known.installed) || {};
    // The notice is not about the release this system runs now.
    if (into.restartFor && installed.version === into.restartFor) {
      into.restartFor = "";
      forget(RESTART_FOR);
    }
    return into;
  },

  draw(next) {
    data = next || {};
    root = body();
    show();
    return root;
  },

  leave() {},
};
