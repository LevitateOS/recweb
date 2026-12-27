// Overview: what needs a person first.
//
// Every row here comes from a command: a failed unit out of system.about, a
// mount out of disks.read, recab's own status, recupdate's own answer. Nothing
// is worked out here that the system did not say.

import { ask, runs } from "../api.js";
import { el } from "../kit/dom.js";
import { go, readAgain } from "../kit/frame.js";
import { panel, facts, button, head, stack } from "../kit/panel.js";
import { askRestart, releaseState, restartNow, unfinishedWords } from "../kit/release.js";
import {
  changesOf,
  changesWords,
  eachWithoutCommands,
  goesBackByItself,
  holdsRelease,
  notDefault,
  readStatus,
  serviceName,
  copyUnfinished,
  withoutCommands,
} from "../kit/roots.js";
import { bar } from "../kit/steps.js";
import { bytes, counted, list, quiet, unqualified, when } from "../kit/words.js";
import { filledMounts, fullMounts, mountName, rootsOf, usedPart, usedPercent } from "./disks.js";
import { showUnit } from "./logs.js";

function duration(seconds) {
  const whole = Math.max(0, Math.floor(Number(seconds) || 0));
  const days = Math.floor(whole / 86400);
  const hours = Math.floor((whole % 86400) / 3600);
  const minutes = Math.floor((whole % 3600) / 60);
  if (days > 0) return hours > 0 ? `${days} days and ${hours} hours` : `${days} days`;
  if (hours > 0) return minutes > 0 ? `${hours} hours and ${minutes} minutes` : `${hours} hours`;
  if (minutes > 0) return `${minutes} minutes`;
  return `${whole} seconds`;
}

function part(used, total) {
  const whole = Number(total);
  if (!(whole > 0)) return 0;
  return Math.min(1, Math.max(0, Number(used) / whole));
}

function addressOf(network) {
  const links = network?.links;
  if (!Array.isArray(links)) return "";
  // The loopback link is no address of this server's.
  const real = links.filter((link) => link.name !== "lo");
  for (const link of real) {
    for (const address of link.addresses ?? []) {
      if (String(address).includes(".")) return String(address).split("/")[0];
    }
  }
  for (const link of real) {
    const first = (link.addresses ?? [])[0];
    if (first) return String(first).split("/")[0];
  }
  return "";
}

function signedIn(who) {
  const others = who?.others;
  if (!Array.isArray(others)) return "Could not be told";
  if (others.length === 0) return "No one";
  return list(
    others.map((other) => (other.from ? `${other.user}, from ${other.from}` : other.user)),
  );
}

// recupdate's answer, read as the apps read it (`releaseState`): a newer
// release, an update that did not finish, a channel that was refused or is
// stale. Each is told by recupdate; nothing is worked out here.
function releaseRows(release, roots, recab) {
  const { state, installed } = releaseState(release);
  const target = roots === 2 ? "/roots" : "/updater";
  const rows = [];
  const see = { action: "See the release", press: () => go(target) };
  if (state.interrupted) {
    rows.push({
      title: "An earlier update did not finish",
      text:
        `Release ${state.interrupted.version} was being installed when it stopped. Until it is finished, ` +
        "some files of this system are new and some are old.",
      ...see,
    });
  }
  if (state.kind === "failed") {
    rows.push({ title: "The check for updates did not work", text: state.error, ...see });
  }
  if (state.kind === "available" && state.version) {
    const running = installed ? installed.version : state.installedVersion;
    let text;
    if (roots === 2) {
      text =
        recab && recab.other && recab.booted
          ? `It goes into ${recab.other}. ${recab.booted}, which you are using, is not changed.`
          : "It goes into the other root. The one you are using is not changed.";
    } else if (running) {
      text = `This system runs ${running}.`;
    } else {
      text = "It is installed into this system's one root.";
    }
    if (state.unfinished.length > 0) {
      rows.push({
        title: `Release ${state.version} is partly installed`,
        text: `The system itself is updated. ${unfinishedWords(state.unfinished)}`,
        ...see,
      });
    } else {
      rows.push({ title: `Release ${state.version} is available`, text, ...see });
    }
  }
  if (state.stale && (state.kind === "available" || state.kind === "up-to-date")) {
    rows.push({ title: "The update channel may be out of date", text: state.stale, ...see });
  }
  return rows;
}

// recab's own status: the states in which it waits for a person, in the words
// of the page A and B.
function recabRow(status) {
  if (!status) return null;
  const B = status.booted;
  const O = status.other;
  const need = (title, text) => ({ title, text, action: "See A and B", press: () => go("/roots") });
  if (status.startup === "held_back") {
    const failed = Array.isArray(status.new_failures) ? status.new_failures : [];
    return need(
      `${B} is running, but not everything started`,
      `${failed.length ? `${list(failed.map(serviceName))} did not start. ` : ""}The next start goes back to ${O}, unless you keep ${B}.`,
    );
  }
  // A start that is still running may still make it the default by itself.
  if (notDefault(status) && !["starting", "restarting"].includes(status.startup)) {
    return need(`The next start does not use ${B}`, `It goes back to ${status.boot_default || O}, unless you keep ${B}.`);
  }
  if (copyUnfinished(status) || status.other_bootable === false) {
    return need(`${O} is not finished`, `${O} cannot be started. Copy ${B} to ${O} to finish it.`);
  }
  const aside = status.settings_set_aside;
  if (aside && aside.fstab && aside.this_boot) {
    return need(
      "Your change to /etc/fstab was set aside",
      `Mounts belong to A and B each. Put the line into ${status.other_mount || "/run/recab/other"}/etc/fstab and restart into ${O}.`,
    );
  }
  if (status.settings === "locked" || status.settings === "temporary") {
    return need(
      status.settings === "locked" ? "The settings are locked at this start" : "Changes to settings are lost at the next start",
      withoutCommands(status.settings_reason) || "This start uses the settings the system ships.",
    );
  }
  if (status.other_healthy === false) {
    return need(`${O} should not be started`, eachWithoutCommands(status.other_problems)[0] || "Its checks found a problem.");
  }
  // What is listed is not the whole difference then, so nothing is offered here.
  if (status.relation === "unknown") {
    return need("recab cannot tell how A and B compare", "See A and B for what it knows and what you can do.");
  }
  const its = changesOf(status, O);
  if (its.length && changesOf(status, B).length) {
    return need(
      "A and B each have changes the other does not",
      holdsRelease(its)
        ? `${O} holds another release, waiting to be started. Copying ${B} to ${O} removes that release.`
        : `Copying ${B} to ${O} can keep what only ${O} has.`,
    );
  }
  if (its.length) return need(`${O} has ${changesWords(its.length)} to try`, `Restart to use ${O}. ${goesBackByItself(O, B)}`);
  return null;
}

function needsPanel(rows) {
  const section = el("section", { class: "panel rows" });
  for (const row of rows) {
    section.append(
      el(
        "div",
        { class: "r need" },
        el("div", null, el("strong", null, row.title), el("small", null, row.text)),
        el(
          "span",
          { class: "end" },
          row.press
            ? button(row.action, { onPress: row.press })
            : el("span", { class: "dim" }, row.action),
        ),
      ),
    );
  }
  return section;
}

// How a run that is over ended, as its own page tells it.
function outcomeWords(end) {
  if (typeof end?.code !== "number" && typeof end?.signal !== "number") return "Cut off";
  if (end.code === 0) return "Finished";
  const stopped = end.code === 143 || end.code === 23 || end.signal === 15 || end.answer?.stopped === true;
  return stopped ? "Stopped" : "Did not work";
}

// The latest runs that are over, ended or cut off: the way back to the result
// and the output of one that ended while nobody was looking. Newest first, as
// the server lists them.
function pastRunsPanel(listed) {
  const past = (Array.isArray(listed) ? listed : []).filter((run) => run && !run.running).slice(0, 3);
  if (!past.length) return null;
  const section = needsPanel(
    past.map((run) => ({
      title: unqualified(run.title) || run.op || run.id,
      text: `${outcomeWords(run.end)}. ${run.end ? "Ended" : "Started"} ${when(run.end ? run.end.ended : run.started)}.`,
      action: "Open",
      press: () => go(`/run/${run.id}`),
    })),
  );
  section.prepend(el("h2", null, "Last changes"));
  return section;
}

function barLine(name, amount, value, warn = false) {
  return el(
    "div",
    { style: "display:flex;flex-direction:column;gap:5px;width:100%" },
    el(
      "div",
      { class: "row" },
      el("span", null, name),
      el("span", { class: "sp" }),
      el("span", { class: "dim" }, amount),
    ),
    bar(value, warn),
  );
}

function inUse(about, disks, roots) {
  const lines = [];
  const total = Number(about.memory?.total ?? 0);
  if (total > 0) {
    const available = Number(about.memory?.available ?? 0);
    lines.push(
      barLine("Memory", `${bytes(total - available)} of ${bytes(total)}`, part(total - available, total)),
    );
  }
  const mounts = Array.isArray(disks?.mounts) ? disks.mounts : [];
  const base = mounts.find((mount) => mount.target === "/");
  // `used` is left out when df could not say; then there is no bar to draw.
  if (base && base.used !== undefined) {
    lines.push(barLine(mountName(base, roots), `${bytes(base.used)} of ${bytes(base.size)}`, usedPart(base), usedPart(base) >= 0.9));
  }
  const fullest = filledMounts(disks).find((mount) => mount.target !== "/" && mount.used !== undefined);
  if (fullest) {
    lines.push(
      barLine(mountName(fullest, roots), `${bytes(fullest.used)} of ${bytes(fullest.size)}`, usedPart(fullest), usedPart(fullest) >= 0.9),
    );
  }
  return panel("In use now", {}, ...lines);
}

function aboutFacts(about, network, who) {
  const address = addressOf(network);
  const rows = [
    ["Processor", about.cpus ? `${about.cpus} cores` : "—"],
    ["Memory", about.memory?.total ? bytes(about.memory.total) : "—"],
    ["Swap", about.swap?.total ? bytes(about.swap.total) : "None"],
    ...(address ? [["Address", address]] : []),
    ["Load", Array.isArray(about.load) ? about.load.map((value) => Number(value).toFixed(2)).join(", ") : "—"],
    ["Signed in", signedIn(who)],
  ];
  return panel("This server", {}, facts(rows));
}

// The question before a restart, while it is on the screen.
let asked = null;

async function askRestartHere(view, about, recab) {
  const question = await askRestart(
    { status: recab, singleRoot: about.roots !== 2 },
    { onGo: () => restartNow((element) => view.replaceChildren(element), () => readAgain()), onCancel: () => readAgain() },
  );
  asked = question.firstElementChild;
  view.replaceChildren(question);
}

export const page = {
  path: "/overview",

  async read() {
    const about = await ask("system.about", {});
    const [who, disks, network, release, recab, mine, everyone, listed] = await Promise.all([
      quiet(ask("system.who", {})),
      quiet(ask("disks.read", {})),
      quiet(ask("network.read", {})),
      quiet(ask("release.known", {})),
      about && about.roots === 2 ? quiet(ask("recab.status", {})) : Promise.resolve(null),
      quiet(ask("recipe.updates", { place: "me" })),
      quiet(ask("recipe.updates", { place: "everyone" })),
      quiet(runs()),
    ]);
    return { about, who, disks, network, release, recab: readStatus(recab).status, mine, everyone, listed };
  },

  draw(data) {
    const { about, who, disks, network, release, recab, mine, everyone, listed } = data;
    const roots = rootsOf(recab);
    const title = about.host || "This server";
    const clauses = [];
    const os = [about.os?.name, about.os?.version].filter(Boolean).join(" ");
    if (os) clauses.push(os);
    if (about.kernel) clauses.push(`Linux ${about.kernel}`);
    const detail = `${clauses.join(" on ")}. Running for ${duration(about.uptime_secs)}.`;

    const view = stack(head(title, detail, [button("Restart…", { onPress: () => askRestartHere(view, about, recab) })]));

    const needs = [];
    needs.push(...releaseRows(release, about.roots, recab));
    const recabNeeds = recabRow(recab);
    if (recabNeeds) needs.push(recabNeeds);
    // Recipe's own count; no row when there is none or it could not be read.
    const named = [mine, everyone].map((answer) => (answer && Array.isArray(answer.updates) ? answer.updates.length : null));
    const programs = named.reduce((sum, count) => sum + (count || 0), 0);
    if (named.some((count) => count !== null) && programs > 0) {
      needs.push({
        title: `${counted(programs, "program", "programs")} can be updated now`,
        text: "The recipes name a newer version.",
        action: "Show what is installed",
        press: () => go("/installed"),
      });
    }
    for (const unit of about.failed ?? []) {
      needs.push({
        title: `${unit} failed`,
        text: "The service is not running. Its log says what stopped it.",
        action: "Open its log",
        press: () => {
          showUnit(unit);
          go("/logs");
        },
      });
    }
    for (const mount of fullMounts(disks)) {
      needs.push({
        title: `${mountName(mount, roots)} is ${usedPercent(mount)}% full`,
        text: `${bytes(mount.free)} left of ${bytes(mount.size)}.`,
        action: "See the disks",
        press: () => go("/disks"),
      });
    }
    if (needs.length) view.append(needsPanel(needs));

    view.append(el("div", { class: "two" }, inUse(about, disks, roots), aboutFacts(about, network, who)));
    const past = pastRunsPanel(listed);
    if (past) view.append(past);
    return view;
  },

  // A question is not thrown away by a reading of its own.
  holds: () => Boolean(asked?.isConnected),

  leave() {},
};
