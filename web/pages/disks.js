// Disks. Brief 6.
//
// lsblk's tree and df's numbers, from `disks.read`. Full filesystems come
// first on the Overview; here every mounted filesystem is shown.

import { ask } from "../api.js";
import { el } from "../kit/dom.js";
import { go } from "../kit/frame.js";
import { bar } from "../kit/steps.js";
import { bytes } from "../kit/words.js";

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

function head(title, detail) {
  const left = el("div", null, el("h1", null, title));
  if (detail) left.append(el("p", null, detail));
  return el("div", { class: "hd" }, left);
}

function part(used, total) {
  const whole = Number(total);
  if (!(whole > 0)) return 0;
  return Math.min(1, Math.max(0, Number(used) / whole));
}

function basename(path) {
  const text = String(path || "");
  const cut = text.lastIndexOf("/");
  return cut >= 0 ? text.slice(cut + 1) : text;
}

function mountName(mount, roots) {
  if (mount.target === "/") return roots === 2 ? "Root A" : "The running system";
  return mount.target;
}

function plural(count, one, many) {
  return `${count} ${count === 1 ? one : many}`;
}

// The disks lsblk names, each with the device names under it. A mount belongs
// to the disk whose tree holds the name of its source.
function diskTree(tree) {
  const devices = tree?.blockdevices;
  if (!Array.isArray(devices)) return [];
  const disks = [];
  for (const device of devices) {
    if (device?.type !== "disk") continue;
    const disk = { name: device.name, size: device.size, names: new Set() };
    const walk = (node) => {
      if (!node) return;
      if (node.name) disk.names.add(node.name);
      for (const child of node.children ?? []) walk(child);
    };
    walk(device);
    disks.push(disk);
  }
  return disks;
}

function groupOf(diskList, source) {
  const name = basename(source);
  return diskList.find((disk) => disk.names.has(name)) || null;
}

function diskRow(mount, roots) {
  const fraction = part(mount.used, mount.size);
  const small = [basename(mount.source), mount.fs_type].filter(Boolean).join(", ");
  const detail = mount.target === "/" && roots === 2 ? `${small}, running` : small;
  const amount = mount.size > 0 ? `${bytes(mount.used)} of ${bytes(mount.size)}` : "Size not known";
  return el(
    "div",
    { class: "r disk" },
    el(
      "div",
      null,
      el("strong", null, mountName(mount, roots)),
      el("small", null, detail),
    ),
    bar(fraction),
    el("span", { class: `end ${fraction >= FULL ? "warn" : "dim"}` }, amount),
  );
}

function groupHeading(name, size) {
  return el("h2", null, size ? `${name} · ${size}` : name);
}

export const page = {
  path: "/disks",

  async read() {
    const disks = await ask("disks.read", {});
    const about = await quiet(ask("system.about", {}));
    return { disks, about };
  },

  draw(data) {
    const { disks, about } = data;
    const roots = about?.roots === 2 ? 2 : 1;
    const mounts = Array.isArray(disks?.mounts) ? disks.mounts : [];
    const tree = diskTree(disks?.disks);
    const view = stack();

    const detail = `${plural(tree.length, "disk", "disks")}, ${plural(mounts.length, "mounted filesystem", "mounted filesystems")}.`;
    view.append(head("Disks", detail));

    const groups = new Map();
    const other = [];
    for (const mount of mounts) {
      const disk = groupOf(tree, mount.source);
      if (!disk) {
        other.push(mount);
        continue;
      }
      if (!groups.has(disk.name)) groups.set(disk.name, { disk, mounts: [] });
      groups.get(disk.name).mounts.push(mount);
    }

    if (groups.size === 0 && other.length === 0) {
      view.append(el("p", { class: "dim" }, "No mounted filesystems were read."));
    }

    for (const { disk, mounts: inDisk } of groups.values()) {
      view.append(groupHeading(disk.name, disk.size));
      const panel = el("section", { class: "panel rows" });
      for (const mount of inDisk.sort((a, b) => a.target.localeCompare(b.target))) {
        panel.append(diskRow(mount, roots));
      }
      view.append(panel);
    }

    if (other.length > 0) {
      const named = groups.size === 0 ? "Mounted filesystems" : "Not on a listed disk";
      view.append(el("h2", null, named));
      const panel = el("section", { class: "panel rows" });
      for (const mount of other.sort((a, b) => a.target.localeCompare(b.target))) {
        panel.append(diskRow(mount, roots));
      }
      view.append(panel);
    }

    const note = el("p", { class: "dim" }, "What Recipe keeps on this server is under Recipe, ");
    note.append(el("button", { class: "l", type: "button", onPress: () => go("/storage") }, "Storage"), ".");
    view.append(note);
    return view;
  },

  leave() {},
};
