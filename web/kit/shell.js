// What is different here from the other program that shows these pages.
//
// The pages of Recipe, the kit's run and its question are recmcp's. They ask
// this file where software can be and what that means in words, who ran a
// command, and where its page is. Here software is the person's own or for
// everyone, and on a computer with two roots a change for everyone goes into
// the other one. recmcp has a file of the same name and the same exports for a
// container, where there is one place.

import { ask, hello } from "../api.js";
import { afterCopy, copyAbout, pausePanel } from "./behind.js";
import { el } from "./dom.js";
import { copyForAgent, panel, say } from "./panel.js";
import { isInternal, quiet, soft, unavailableLine } from "./words.js";

// What the person is told about the password, as it is now. Asked when the
// question is built, because administrator access can be turned on or off
// between two pages.
export async function adminLine() {
  const said = await quiet(hello());
  return said && said.admin
    ? "Administrator access is on, so no password is asked."
    : "Administrator access is off: your password is asked first.";
}

// Everything the Recipe pages need of the installed software, read together.
// What is for the person and its updates must be read, or the page says why
// (the throw). What is for everyone may fail without taking the rest down: its
// words are in `everyoneProblem` and `updatesEveryoneProblem`.
export async function readPlaces(options) {
  const [me, updatesMe] = await Promise.all([
    ask("recipe.installed", { place: "me" }, options),
    ask("recipe.updates", { place: "me" }, options),
  ]);
  const [everyone, updatesEveryone, history] = await Promise.all([
    soft(ask("recipe.installed", { place: "everyone" }, options)),
    soft(ask("recipe.updates", { place: "everyone" }, options)),
    soft(ask("recipe.history", { place: "everyone" }, options)),
  ]);
  return {
    me,
    updatesMe,
    everyone: everyone.answer,
    everyoneProblem: everyone.problem,
    updatesEveryone: updatesEveryone.answer,
    historyEveryone: history.answer,
    updatesEveryoneProblem: updatesEveryone.problem,
  };
}

// The name of this system, for its base in the list of what is installed.
export async function systemName(options) {
  const about = await quiet(ask("system.about", {}, options));
  return (about && about.os && about.os.name) || "";
}

const rootWords = (many, root, plain) => (many && root ? `${plain} (${root})` : plain);

// Where software for everyone is. `everyone` is the answer of recipe.installed
// for everyone: two roots (`booted`, `other`) or one (`packages`).
//
// The pages know three places: "me", "here" (for everyone, active now) and
// "next" (in the other root, active when that is started). A change for
// everyone goes to `target`: the other root on a computer with two, the only
// root otherwise. The base system is a package too, marked `base`.
export function placesOf(everyone) {
  const many = Boolean(everyone && everyone.booted);
  const keep = (packages) =>
    (packages || []).filter((item) => !isInternal(item.name)).map((item) => ({ ...item, base: Boolean(item.release) }));
  const here = many ? keep(everyone.booted.packages) : keep(everyone && everyone.packages);
  const next = many ? keep(everyone.other && everyone.other.packages) : [];
  const target = many ? next : here;
  const bootedRoot = many ? String(everyone.booted.root || "") : "";
  const otherRoot = many ? String((everyone.other && everyone.other.root) || "") : "";
  const runningWords = rootWords(many, bootedRoot, "the running root");
  const otherWords = rootWords(many, otherRoot, "the other root");
  const rootName = otherRoot || "B";

  return {
    here,
    next,
    target,

    // "For everyone, in the running root (A)".
    label(place) {
      if (place === "me") return "For me";
      if (place === "next") return `In ${otherWords}`;
      return many ? `For everyone, in ${runningWords}` : "For everyone";
    },

    // The same for a button: "Update for everyone".
    where(place) {
      return place === "me" ? "for me" : place === "next" ? "in the other root" : "for everyone";
    },

    // The heading over a group of the installed software.
    title(place) {
      if (place === "next") return `In ${otherWords} · active when root ${rootName} is started`;
      return many ? `For everyone · in ${runningWords}, active now` : "For everyone · part of the system, active now";
    },

    // When what is there counts, beside its version.
    when(place) {
      if (place === "next") return `active when root ${rootName} is started`;
      return place === "here" && many ? "active now" : "";
    },

    // Where a program is, as a sentence after what it does.
    about(place) {
      if (place === "next") return ` Only ${otherWords} holds it. It becomes active when root ${rootName} is started.`;
      return many
        ? ` It is in ${runningWords}, for everyone, and active now.`
        : " It is part of this computer's system, for everyone, and active now.";
    },

    // Where an update of what is there goes, as a sentence after it.
    change(place) {
      if (place !== "here") return "";
      return many
        ? ` The change is written into ${otherWords}, not into ${runningWords}, and is active when root ${rootName} is started.`
        : " The change is written into this computer's system and is active at once.";
    },

    // Where Install puts software for everyone.
    put(onlySystem) {
      const password = "Asks for the administrator password, unless administrator access is already on.";
      if (onlySystem) {
        return many
          ? `It becomes part of the system, so it is written into ${otherWords} and is active when root ${rootName} is started. The running root is not touched. ${password}`
          : `It becomes part of the system, so it is written into this computer's root and is active at once; programs that are already running may need a restart. ${password}`;
      }
      return many
        ? `For everyone: written into ${otherWords}, not into the running root. It becomes active, for everyone, when root ${rootName} is started. The running root is not touched. ${password}`
        : `For everyone: written into this computer's system. It is active at once; programs that are already running may need a restart. ${password}`;
    },

    // What taking a program out of there does.
    takenOut(place) {
      if (!many) {
        return "It is taken out of this computer's system, for everyone, at once. Programs that are already running may need a restart.";
      }
      return place === "next"
        ? `It is taken out of ${otherWords}, which is the only root that holds it.`
        : `It is taken out of ${otherWords}. Root ${bootedRoot} keeps it until root ${rootName} is started.`;
    },

    // What else follows when a program for everyone goes, or "".
    afterwards(name) {
      const held = target.find((item) => item.name === name);
      if (!held || !held.sessions || target.some((item) => item.name !== name && item.sessions > 0)) return "";
      return `This is the last desktop in ${many ? otherWords : "this computer"}. After it is removed the computer starts to a text login. A desktop can be installed again with Recipe from there: recipe --system install ${name}, with the name of the desktop.`;
    },

    // "3 more only in the other root (B)", after the count of what is installed.
    more(count) {
      return many && count ? ` ${count} more only in ${otherWords}.` : "";
    },

    // Beside a program in Browse that only the other root holds.
    nextShort: otherRoot ? `In root ${otherRoot}` : "In the other root",

    // The base system in the list: what it is, and the page of its updates.
    baseAbout:
      "The files of the system release this computer runs. A newer release replaces it as a whole; it is not updated or removed like a program. \"Check for updates\" says whether there is one.",
    basePage: many ? "/roots" : "/updater",

    // System changes that were wiped from the other root and could not be
    // written again: Recipe's error, and the facts for one's own agent.
    notDone() {
      return ((everyone && everyone.not_done) || []).map((entry) => {
        const issue = `Recipe could not write ${entry.package} into ${otherWords} again after it was wiped from there.`;
        const text = `The issue:\n${issue}\n\nThe facts:\n- Recipe's own message: ${entry.error}\n- ${entry.package} is gone from ${otherWords} because it was made a copy of ${runningWords}.\n- Recipe tries again by itself on the next system action.\n`;
        return panel(`Not done yet: ${entry.package}`, { tone: "open" },
          el("p", {}, `${entry.package} was written into ${otherWords} and is gone from it, because ${otherWords} was made a copy of ${runningWords}. Writing it again did not work. Recipe tries again by itself the next time you change system software.`),
          el("p", {}, entry.error),
          el("div", { class: "row" }, copyForAgent(() => text)));
      });
    },
  };
}

// A change of the system that is running or was cut off, as a panel, or null.
// `read` is what readPlaces returned.
export function changeUnderWay(read) {
  const systemChange = (read.everyone && read.everyone.system_change) || (read.updatesEveryone && read.updatesEveryone.system_change) || null;
  if (!systemChange) return null;
  return panel(
    systemChange.state === "unknown"
      ? "A system change may be running"
      : `A system change (${systemChange.operation}) ${systemChange.state === "running" ? "is running" : "was interrupted"}`,
    { tone: "open" },
    say(systemChange.message),
    systemChange.state === "running" || systemChange.state === "unknown"
      ? null
      : say("recweb does not run recovery. Open Terminal and run: sudo recipe --system recover", "dim"));
}

// Where a change for everyone went, after "for everyone" in what was done.
export function wentInto(entry) {
  const root = String(entry.root || "");
  // "B" is a root of an A/B system, a path is another folder, "/" is nothing to say.
  return !root || root === "/" ? "" : root.includes("/") ? `, in ${root}` : `, in root ${root}`;
}

// A command the way a person would type it: what runs as root, with sudo.
export const typed = (command) =>
  /^(recab|recupdate|recipe --system|systemctl|reboot)\b/.test(command) ? `sudo ${command}` : command;

// The command that takes a source away, as PLAN 3.2 says it.
export const removeSourceCommand = (name) => `recipe source remove ${name} --package-root /var/lib/recipe`;

// ---- runs --------------------------------------------------------------------

// Where "Back" goes from a run of this program's own, or "".
export function ownBack(op) {
  if (op.startsWith("recab.")) return "/roots";
  if (op.startsWith("release.")) return "/updater";
  return "";
}

// Who spoke of its failure, or "".
export function ownSpeaker(op) {
  if (op.startsWith("recab.")) return "recab";
  if (op.startsWith("release.")) return "recupdate";
  return "";
}

// Said while Recipe's own package runs its steps, which get no row.
export const INTERNAL_NOTE = "Rebuilding the root's caches";

// Where a change for everyone went, from the answer's own fields, or null.
export function wentWhere(answer) {
  if (answer && answer.operation === "remove" && answer.other_root) {
    return el(
      "p",
      { class: "dim" },
      `Removed from the other root (${answer.other_root}). It is gone from this system when root ${answer.other_root} is started.`,
    );
  }
  if (!answer || !answer.in_other_root || !answer.other_root) return null;
  return el(
    "p",
    { class: "dim" },
    answer.active_now === false
      ? `Written into the other root (${answer.other_root}). It becomes active when root ${answer.other_root} is started.`
      : `Written into the other root (${answer.other_root}), and active now.`,
  );
}

// The result of a run that failed in a way only this program knows, or null.
// recab says an exit 21 in its own words on stderr, not in an event: the page
// of the two roots knows which refusal it is and has the way on.
export function ownResult({ code, op, lines, reason, failure, record }) {
  const paused = pausePanel({ code, failure, record, back: "/installed" });
  if (paused) return paused;
  const refusal = lines.filter((line) => String(line).includes("recab:")).pop() || reason;
  if (code !== 21 || op !== "recab.copy" || !refusal) return null;
  return panel(
    "The copy stopped",
    { tone: "wrong" },
    el("p", {}, String(refusal).replace(/^recab: (\[[^\]]*\] )?/, "")),
    el(
      "div",
      { class: "row" },
      copyForAgent(() => String(refusal)),
      el("a", { class: "b p", href: "#/roots" }, "The two roots"),
    ),
  );
}

// ---- where the two programs' pages differ --------------------------------------

// The sentences and switches the shared pages read. recmcp's file has the same
// keys.
export const says = {
  hostAsks: false,
  browseTitle: "All software",
  onlyRunnable: false,
  loneSource: true,
  originNote: () => "",
  header: "Each one is installed from a recipe you can read.",
  use: "What the recipe allows while it runs. The sandbox refuses anything else.",
  compactUse: false,
  commandInHead: true,
  needed: "installed with it",
  unavailable: "Not available on this system.",
  linkNote: "",
  installNote: "Install starts at once",
  storageTitle: (size) => `Recipe holds ${size} on this computer`,
  storageHead: "One line for each kind of what it keeps, with a way to remove it.",
  installedSummary: null,
  installedGroup: null,
  baseNote: () => "",
  nothingInstalled: "Everything installed here comes from a recipe. Browse shows what there is to install.",
  runWhere: "",
  sourcesHead:
    "Where recipes come from: repositories whose list is fetched, and folders on this computer. Nothing is installed from a source until you ask.",
  folderLabel: "A folder on this computer",
  folderPlaceholder: "/home/you/my-recipes",
  folderNote: "The folder must be one this computer can read. Recipe reads its .rhai files, one recipe for each.",
  folderOwn: "A folder on this computer, read as it is",
  ownRecipes: true,
};

// Whether this system can run a recipe, and the line that says why not.
export const runsHere = (recipe) => recipe.runs_here !== false;
export const unrunnable = (recipe) => (recipe.runs_here === false ? unavailableLine(recipe) : "");

// A link is an ordinary link here, and nothing is told to an agent.
export const openAddress = null;
export const toAgent = null;

// What a run's page says beside the run itself: a copy that a change waits for.
export const runAbout = copyAbout;
export const afterRun = afterCopy;
