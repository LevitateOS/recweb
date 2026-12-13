// Overview: what needs a person first. Brief 6.
//
// Every row here comes from a command: a failed unit out of system.about, a
// mount out of disks.read, recab's own status, recupdate's own answer. Nothing
// is worked out here that the system did not say.

import { ask } from "../api.js";
import { el } from "../kit/dom.js";
import { go, readAgain } from "../kit/frame.js";
import { panel, facts, button, head, stack } from "../kit/panel.js";
import { askRestart, releaseState, restartNow, unfinishedWords } from "../kit/release.js";
import { bar } from "../kit/steps.js";
import { bytes, counted, list, quiet } from "../kit/words.js";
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
          ? `It is installed into root ${recab.other}. Root ${recab.booted} is not changed.`
          : "It is installed into the other root. The running root is not changed.";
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

// recab's own status, schema 12: only the states in which it waits for a person.
function recabRow(status) {
  if (!status || typeof status !== "object") return null;
  const roots = "See the two roots";
  const press = () => go("/roots");
  const other = status.other ? `root ${status.other}` : "the other root";
  if (status.startup === "held_back") {
    const failed = Array.isArray(status.new_failures) ? status.new_failures : [];
    return {
      title: "This root was held back",
      text: failed.length
        ? `It finished starting with services failing that worked at the last good start of the default root: ${list(failed)}. Changes wait until you keep this root or start ${other}.`
        : `It finished starting worse than the default root did. Changes wait until you keep this root or start ${other}.`,
      action: roots,
      press,
    };
  }
  // While the booted root is not the boot default and the other root can be
  // started, nothing writes the other root until `recab keep`. A start that is
  // still running may still make it the default, so that is not this row.
  if (
    status.booted_is_default === false &&
    status.other_bootable !== false &&
    status.startup !== "starting" &&
    status.startup !== "restarting"
  ) {
    const parts = [
      status.booted
        ? `The booted root (${status.booted}) is not the boot default.`
        : "The booted root is not the boot default.",
    ];
    if (status.boot_default) parts.push(`The boot default is root ${status.boot_default}.`);
    if (status.next_boot_once) parts.push(`Root ${status.next_boot_once} is picked for the next boot, once.`);
    parts.push(`Nothing writes ${other} until you keep this root or start ${other}.`);
    return {
      title: "This root is not the boot default",
      text: parts.join(" "),
      action: roots,
      press,
    };
  }
  if (status.other_bootable === false) {
    const said = Array.isArray(status.other_problems) && status.other_problems[0];
    return {
      title: "The other root cannot be started",
      text: said || `A copy into ${other} did not finish.`,
      action: roots,
      press,
    };
  }
  const aside = status.settings_set_aside;
  if (aside && aside.fstab && aside.this_boot) {
    return {
      title: "Your change to /etc/fstab was set aside",
      text: "On an A/B system, mounts are part of the root. Put the line into /run/recab/other/etc/fstab and start that root ('recab boot-other').",
      action: roots,
      press,
    };
  }
  if (status.settings === "locked" || status.settings === "temporary") {
    return {
      title: "The settings could not be used",
      text: status.settings_reason || "This boot used the settings the root shipped.",
      action: roots,
      press,
    };
  }
  if (status.other_healthy === false) {
    const said = Array.isArray(status.other_problems) && status.other_problems[0];
    return {
      title: "The other root has problems",
      text: said || "Its checks found a problem.",
      action: roots,
      press,
    };
  }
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
  if (base) {
    lines.push(barLine(mountName(base, roots), `${bytes(base.used)} of ${bytes(base.size)}`, usedPart(base), usedPart(base) >= 0.9));
  }
  const fullest = filledMounts(disks).find((mount) => mount.target !== "/");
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

async function askRestartHere(view, about, recab) {
  view.replaceChildren(
    await askRestart(
      {
        starts: recab ? recab.next_boot_once || recab.boot_default || "" : "",
        nextOnce: Boolean(recab && recab.next_boot_once),
        singleRoot: about.roots !== 2,
      },
      { onGo: () => restartNow((element) => view.replaceChildren(element), () => readAgain()), onCancel: () => readAgain() },
    ),
  );
}

export const page = {
  path: "/overview",

  async read() {
    const about = await ask("system.about", {});
    const [who, disks, network, release, recab, mine, everyone] = await Promise.all([
      quiet(ask("system.who", {})),
      quiet(ask("disks.read", {})),
      quiet(ask("network.read", {})),
      quiet(ask("release.known", {})),
      about && about.roots === 2 ? quiet(ask("recab.status", {})) : Promise.resolve(null),
      quiet(ask("recipe.updates", { place: "me" })),
      quiet(ask("recipe.updates", { place: "everyone" })),
    ]);
    return { about, who, disks, network, release, recab, mine, everyone };
  },

  draw(data) {
    const { about, who, disks, network, release, recab, mine, everyone } = data;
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
    return view;
  },

  leave() {},
};
