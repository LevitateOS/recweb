// Overview: what needs a person first. Brief 6.
//
// Every row here comes from a command: a failed unit out of system.about, a
// mount out of disks.read, recab's own status, recupdate's own answer. Nothing
// is worked out here that the system did not say.

import { ask, change } from "../api.js";
import { el } from "../kit/dom.js";
import { go, flash, readAgain } from "../kit/frame.js";
import { panel, facts, button } from "../kit/panel.js";
import { bar } from "../kit/steps.js";
import { before } from "../kit/before.js";
import { bytes, list } from "../kit/words.js";
import { showUnit } from "./logs.js";

// A mount this full is shown as needing a person.
const FULL = 0.9;

async function quiet(promise) {
  try {
    return await promise;
  } catch {
    return null;
  }
}

function stack(...children) {
  return el(
    "div",
    { style: "display:flex;flex-direction:column;gap:14px;width:100%;min-width:0" },
    ...children,
  );
}

function head(title, detail, actions) {
  const left = el("div", null, el("h1", null, title));
  if (detail) left.append(el("p", null, detail));
  const node = el("div", { class: "hd" }, left);
  if (actions && actions.length) node.append(el("div", { class: "row" }, ...actions));
  return node;
}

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

function percent(value) {
  return `${Math.round(value * 100)}%`;
}

function mountName(mount, roots) {
  if (mount.target === "/") return roots === 2 ? "Root A" : "The running system";
  return mount.target;
}

function disksOf(tree) {
  const devices = tree?.blockdevices;
  return Array.isArray(devices) ? devices : [];
}

function fullMounts(disks) {
  const mounts = disks?.mounts;
  if (!Array.isArray(mounts)) return [];
  return mounts
    .filter((mount) => mount.size > 0 && part(mount.used, mount.size) >= FULL)
    .sort((a, b) => part(b.used, b.size) - part(a.used, a.size));
}

function addressOf(network) {
  const links = network?.links;
  if (!Array.isArray(links)) return "";
  for (const link of links) {
    for (const address of link.addresses ?? []) {
      if (String(address).includes(".")) return address;
    }
  }
  for (const link of links) {
    const first = (link.addresses ?? [])[0];
    if (first) return first;
  }
  return "";
}

function signedIn(who) {
  const others = who?.others;
  if (!Array.isArray(others) || others.length === 0) return "No one else";
  return list(
    others.map((other) => (other.from ? `${other.user}, from ${other.from}` : other.user)),
  );
}

// recupdate's answer: the running release's manifest and the daily check's
// file, kept apart as `release.known` answers them. Only a release the check
// found counts.
function releaseRow(release, roots) {
  const newer = release && release.check && release.check.available;
  if (!newer || !newer.version) return null;
  const installed =
    (release.installed && release.installed.version) ||
    (release.check && release.check.installed && release.check.installed.version);
  let text;
  if (roots === 2) {
    text = "It is installed into the other root. The running root is not changed.";
  } else if (installed) {
    text = `This system runs ${installed}.`;
  } else {
    text = "It is installed into this system's one root.";
  }
  return {
    title: `Release ${newer.version} is available`,
    text,
    action: "See the release",
    press: () => go(roots === 2 ? "/roots" : "/updater"),
  };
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
  if (status.other_changed === true) {
    return {
      title: "The other root was changed by hand",
      text: "A copy or a release into it is refused until those changes are discarded.",
      action: roots,
      press,
    };
  }
  if (status.settings_set_aside) {
    return {
      title: "Settings were set aside for this boot",
      text: "The files set aside can be kept or dropped. Until then this boot runs on the settings the other root shipped.",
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

function barLine(name, amount, value) {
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
    bar(value),
  );
}

function inUse(about, disks) {
  const lines = [];
  if (about.cpus > 0) {
    const load = Number(about.load?.[0] ?? 0);
    const value = Math.min(1, Math.max(0, load / about.cpus));
    lines.push(barLine("Processor", `${percent(value)} of ${about.cpus} cores`, value));
  }
  const total = Number(about.memory?.total ?? 0);
  if (total > 0) {
    const available = Number(about.memory?.available ?? 0);
    lines.push(
      barLine("Memory", `${bytes(total - available)} of ${bytes(total)}`, part(total - available, total)),
    );
  }
  const mounts = disks?.mounts;
  if (Array.isArray(mounts)) {
    const root = mounts.find((mount) => mount.target === "/");
    if (root) {
      lines.push(
        barLine(
          mountName(root, about.roots),
          `${bytes(root.used)} of ${bytes(root.size)}`,
          part(root.used, root.size),
        ),
      );
    }
    const others = mounts
      .filter((mount) => mount.target !== "/" && mount.size > 0)
      .sort((a, b) => part(b.used, b.size) - part(a.used, a.size));
    const fullest = others[0];
    if (fullest) {
      lines.push(
        barLine(
          fullest.target,
          `${bytes(fullest.used)} of ${bytes(fullest.size)}`,
          part(fullest.used, fullest.size),
        ),
      );
    }
  }
  return panel("In use now", {}, ...lines);
}

function aboutFacts(about, network, who) {
  const os = [about.os?.name, about.os?.version].filter(Boolean).join(" ");
  const rows = [
    ["System", os || "—"],
    ["Kernel", about.kernel ? `Linux ${about.kernel}` : "—"],
    ["Processor", about.cpus ? `${about.cpus} cores` : "—"],
    ["Memory", about.memory?.total ? bytes(about.memory.total) : "—"],
    ["Swap", about.swap?.total ? bytes(about.swap.total) : "None"],
    [
      "Load",
      Array.isArray(about.load) ? about.load.map((value) => Number(value).toFixed(2)).join(", ") : "—",
    ],
  ];
  const address = addressOf(network);
  if (address) rows.push(["Address", address]);
  rows.push(["Signed in", signedIn(who)]);
  return panel("This server", {}, facts(rows));
}

async function restart() {
  try {
    await change("system.restart", {});
    flash("Restarting. This page waits for the server to answer again.");
  } catch (error) {
    if (error && error.kind) flash(error.text || "The restart was refused.");
    else flash("The connection ended while the server was restarting.");
  }
}

function askRestart(view, about, who) {
  const others = Array.isArray(who?.others) ? who.others : [];
  const happens = ["The server restarts at once. Anything unsaved is lost."];
  if (others.length === 0) {
    happens.push("No one else is signed in.");
  } else if (others.length === 1) {
    happens.push(
      `One other person is signed in to this server, ${others[0].user}${others[0].from ? ` from ${others[0].from}` : ""}, and everything it serves stops until it is back.`,
    );
  } else {
    happens.push(
      `${others.length} other people are signed in to this server, and everything it serves stops until it is back.`,
    );
  }
  happens.push("This page waits for the server and asks you to sign in when it answers.");
  view.replaceChildren(
    before({
      title: "Restart this server now?",
      lead: "Nothing has started. This is what will happen if you go on.",
      happens,
      command: "/sbin/reboot",
      go: "Restart now",
      onGo: () => restart(),
      onCancel: () => readAgain(),
    }),
  );
}

export const page = {
  path: "/overview",

  async read() {
    const about = await ask("system.about", {});
    const [who, disks, network, release, recab] = await Promise.all([
      quiet(ask("system.who", {})),
      quiet(ask("disks.read", {})),
      quiet(ask("network.read", {})),
      quiet(ask("release.known", {})),
      about && about.roots === 2 ? quiet(ask("recab.status", {})) : Promise.resolve(null),
    ]);
    return { about, who, disks, network, release, recab };
  },

  draw(data) {
    const { about, who, disks, network, release, recab } = data;
    const title = about.host || "This server";
    const clauses = [];
    const os = [about.os?.name, about.os?.version].filter(Boolean).join(" ");
    if (os) clauses.push(os);
    if (about.kernel) clauses.push(`Linux ${about.kernel}`);
    const detail = `${clauses.join(" on ")}. Running for ${duration(about.uptime_secs)}.`;

    const view = stack(
      head(title, detail, [
        button("Restart…", { onPress: () => askRestart(view, about, who) }),
      ]),
    );

    const needs = [];
    const newer = releaseRow(release, about.roots);
    if (newer) needs.push(newer);
    const recabNeeds = recabRow(recab);
    if (recabNeeds) needs.push(recabNeeds);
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
        title: `${mountName(mount, about.roots)} is ${percent(part(mount.used, mount.size))} full`,
        text: `${bytes(mount.free)} left of ${bytes(mount.size)}.`,
        action: "See the disks",
        press: () => go("/disks"),
      });
    }
    if (needs.length) view.append(needsPanel(needs));

    view.append(el("div", { class: "two" }, inUse(about, disks), aboutFacts(about, network, who)));
    return view;
  },

  leave() {},
};
