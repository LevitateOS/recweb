// Releases on a system with one root: what it runs, whether a newer release
// exists, installing it in place, finishing an update that stopped, and the
// restart. The Updater app's page.

import { ask, change, hello, runs } from "../api.js";
import { el } from "../kit/dom.js";
import { button, head, panel, problem, say, stack } from "../kit/panel.js";
import { before } from "../kit/before.js";
import {
  askRestart,
  installedWords,
  releaseCard,
  releaseState,
  restartNow,
  unfinishedWords,
  whatRunSaid,
} from "../kit/release.js";
import { adminLine } from "../kit/shell.js";
import { go, readAgain } from "../kit/frame.js";
import { bytes, quiet } from "../kit/words.js";

let data = null;
let root = null;
// What the card says now: a check made on this page can end an interrupted update's notice.
let current = null;
let interruptedSlot = null;
// The question before a change, while it is on the screen.
let asked = null;

// ---------------------------------------------------------------- drawing

function replacePage(element) {
  root.replaceChildren(element);
}

function showQuestion(question) {
  asked = question.firstElementChild;
  replacePage(question);
}

function show() {
  if (!data.known) {
    replacePage(
      stack(
        head("Updater"),
        problem(data.problem, () => readAgain()),
      ),
    );
    return;
  }
  const { state, installed } = releaseState(data.known);
  current = state;
  interruptedSlot = el("div", { style: "display:contents" });
  root.replaceChildren(head("Updater"), interruptedSlot);

  if (data.restartFor) {
    root.append(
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

  const running = installed
    ? installedWords(installed.os, installed.version)
    : state.installedVersion
      ? installedWords(state.os, state.installedVersion)
      : "";
  root.append(
    el("h2", {}, "Installed release"),
    say(running ? `This system runs ${running}.` : "The release this system runs could not be read."),
    el("h2", {}, "Updates"),
    releaseCard(data.known, {
      go: "Install %1",
      onGo: (version) => askApply(version, false),
      onCheck: (next) => {
        current = next;
        drawInterrupted();
      },
    }),
  );

  if (!data.installedBefore) {
    root.append(
      panel(
        "This system has one root",
        { tone: "plain" },
        say("There is no second root to fall back to. The previous kernel stays as a second boot entry."),
      ),
    );
  }
}

// An earlier install that did not finish comes first: the first thing
// offered is to finish it. It follows the card's state, as the app's page does.
function drawInterrupted() {
  if (!interruptedSlot) return;
  if (!current || !current.interrupted) {
    interruptedSlot.replaceChildren();
    return;
  }
  const version = current.interrupted.version;
  interruptedSlot.replaceChildren(
    panel(
      "An earlier update did not finish",
      { tone: "wrong" },
      say(
        `Release ${version} was being installed when it stopped. Until it is finished, ` +
          "some files of this system are new and some are old.",
      ),
      el("div", { class: "row" }, button("Finish the update", { main: true, onPress: () => askApply(version, true) })),
    ),
  );
}

// ---------------------------------------------------------------- the changes

async function askApply(version, finishing) {
  const known = current && current.version === version ? current : null;
  const download = known ? known.downloadBytes : 0;
  const partly = !finishing && known && known.unfinished.length > 0;
  const first = finishing
    ? `The install of release ${version} stopped part of the way. It carries on from where it stopped.`
    : partly
      ? `The system itself is release ${version} already. ${unfinishedWords(known.unfinished)} ` +
        "The missing programs are downloaded while installing and need the network."
      : `The system part of release ${version}${download > 0 ? ` (${bytes(download)})` : ""} is downloaded and ` +
        "checked before any file changes; the programs that changed are downloaded while installing and need the network.";
  showQuestion(
    before({
      title: finishing || partly ? `Finish installing release ${version}?` : `Install release ${version}?`,
      happens: [
        first,
        "The release is installed into this system's one root. Programs that are running keep their old files " +
          "until they are restarted, so you are asked to restart at the end.",
        "This system has one root, so there is no second root to fall back to. The previous kernel stays as a second boot entry.",
        await adminLine(),
      ],
      command: "recupdate apply --json",
      go: finishing || partly ? "Finish the update" : `Install ${version}`,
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
  showQuestion(
    await askRestart(
      { singleRoot: true },
      { onGo: () => restartNow(replacePage, () => show()), onCancel: () => show() },
    ),
  );
}

// ---------------------------------------------------------------- the page

export const page = {
  path: "/updater",

  async read() {
    // A system with two roots is updated through the two roots.
    const who = await quiet(hello());
    if (who && Number(who.roots) === 2) {
      go("/roots");
      return { gone: true };
    }
    const into = { known: null, problem: null, restartFor: "", installedBefore: false };
    try {
      into.known = await ask("release.known");
    } catch (error) {
      into.problem = error;
    }

    // What an install left behind is read from its run: finished well, and
    // the computer has not been restarted since.
    const about = await quiet(ask("system.about"));
    const bootedAt = about && about.uptime_secs > 0 ? Date.now() / 1000 - about.uptime_secs : 0;
    const listed = await quiet(runs());
    const applied = (Array.isArray(listed) ? listed : []).filter((one) => one.op === "release.apply");
    into.installedBefore = applied.some((one) => one.end && Number(one.end.code) === 0);
    const newest = applied[0];
    if (newest && newest.end && Number(newest.end.code) === 0 && (!bootedAt || newest.end.ended >= bootedAt)) {
      const seen = await whatRunSaid(newest.id);
      const done = seen.filter((event) => event.event === "done").pop();
      if (done && done.restart_needed !== false && !done.up_to_date && done.version) into.restartFor = done.version;
    }
    return into;
  },

  draw(next) {
    data = next || {};
    root = stack();
    if (data.gone) {
      root.append(el("p", { class: "dim" }, "Taking you to A and B…"));
      return root;
    }
    show();
    return root;
  },

  // A question is not thrown away by a reading of its own.
  holds: () => Boolean(asked?.isConnected),

  leave() {
    interruptedSlot = null;
  },
};
