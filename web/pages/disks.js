// Disks.
//
// lsblk's tree and df's numbers, from `disks.read`. Full filesystems come
// first on the Overview; here every mounted filesystem of this computer's own
// disks is shown. `disks.read` lists no network drives.

import { ask } from "../api.js";
import { el } from "../kit/dom.js";
import { go } from "../kit/frame.js";
import { head, stack } from "../kit/panel.js";
import { bar } from "../kit/steps.js";
import { bytes, counted, quiet } from "../kit/words.js";

// A filesystem this full is shown as needing a person.
const FULL = 0.9;

// Filesystems that are no disk of the person's to fill: memory, images that
// are read-only by design, and what the kernel makes up.
const NOT_FILLED = new Set([
  "tmpfs",
  "devtmpfs",
  "ramfs",
  "overlay",
  "squashfs",
  "erofs",
  "iso9660",
  "udf",
  "cramfs",
  "efivarfs",
  "proc",
  "sysfs",
  "cgroup2",
  "devpts",
  "securityfs",
  "debugfs",
  "tracefs",
  "configfs",
  "fusectl",
  "bpf",
  "pstore",
  "mqueue",
  "hugetlbfs",
  "autofs",
  "binfmt_misc",
  "nsfs",
]);

// What `df` itself calls "Use%": used of what is used and still free, not of
// the size, which holds blocks only root may fill.
export function usedPart(mount) {
  const whole = Number(mount.used) + Number(mount.free);
  if (!(whole > 0)) return 0;
  return Math.min(1, Math.max(0, Number(mount.used) / whole));
}

export function usedPercent(mount) {
  return Math.ceil(usedPart(mount) * 100);
}

// The writable, local filesystems with a size, fullest first.
export function filledMounts(disks) {
  const mounts = disks?.mounts;
  if (!Array.isArray(mounts)) return [];
  return mounts
    .filter((mount) => mount.size > 0 && !NOT_FILLED.has(mount.type))
    .sort((a, b) => usedPart(b) - usedPart(a));
}

// Those that are 90 % full or more.
export function fullMounts(disks) {
  return filledMounts(disks).filter((mount) => usedPart(mount) >= FULL);
}

// The roots as recab names them: { booted, other, otherMount }, or null on a
// system with one root, or when recab could not say.
export function rootsOf(status) {
  if (!status || !status.booted || !status.other) return null;
  return { booted: status.booted, other: status.other, otherMount: status.other_mount || "" };
}

export function mountName(mount, roots) {
  if (mount.target === "/") return roots ? `Root ${roots.booted}` : "The running system";
  if (roots && roots.otherMount && mount.target === roots.otherMount) return `Root ${roots.other}`;
  if (roots && mount.target === "/boot") return "Boot files";
  if (roots && mount.target === "/boot/efi") return "Boot files (/boot/efi)";
  return mount.target;
}

function basename(path) {
  const text = String(path || "");
  const cut = text.lastIndexOf("/");
  return cut >= 0 ? text.slice(cut + 1) : text;
}

// The disks lsblk names, each with the device names under it. A mount belongs
// to the disk whose tree holds the name of its source.
function diskTree(tree) {
  const devices = Array.isArray(tree) ? tree : tree?.blockdevices;
  if (!Array.isArray(devices)) return [];
  const disks = [];
  for (const device of devices) {
    if (device?.type !== "disk") continue;
    const disk = { name: device.name, size: Number(device.size), names: new Set() };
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
  const fraction = usedPart(mount);
  const small = [basename(mount.source), mount.type].filter(Boolean).join(", ");
  const detail =
    roots && mount.target === "/"
      ? `${small}, running`
      : roots && mount.target === roots.otherMount
        ? `${small}, the other root`
        : small;
  // `used` is left out when df could not say.
  const known = mount.used !== undefined;
  const amount = mount.size > 0 ? `${known ? `${bytes(mount.used)} of ` : ""}${bytes(mount.size)}` : "Size not known";
  return el(
    "div",
    { class: "r disk" },
    el(
      "div",
      null,
      el("strong", null, mountName(mount, roots)),
      el("small", null, detail),
    ),
    known ? bar(fraction, fraction >= FULL) : el("span"),
    el("span", { class: `end ${fraction >= FULL && !NOT_FILLED.has(mount.type) ? "warn" : "dim"}` }, amount),
  );
}

function groupHeading(name, size) {
  return el("h2", null, size > 0 ? `${name} · ${bytes(size)}` : name);
}

export const page = {
  path: "/disks",

  async read() {
    const disks = await ask("disks.read", {});
    const about = await quiet(ask("system.about", {}));
    const status = about && about.roots === 2 ? await quiet(ask("recab.status", {})) : null;
    return { disks, roots: rootsOf(status) };
  },

  draw(data) {
    const { disks, roots } = data;
    const mounts = (Array.isArray(disks?.mounts) ? disks.mounts : []).filter((mount) => !NOT_FILLED.has(mount.type));
    const tree = diskTree(disks?.disks);
    const view = stack();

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

    const detail = `${counted(groups.size, "disk", "disks")}, ${counted(mounts.length, "mounted filesystem", "mounted filesystems")}.`;
    view.append(head("Disks", detail));
    if (disks?.why) {
      // df worked when it said of any mount how much is used; then `why` is lsblk's.
      const sized = (disks.mounts || []).some((mount) => mount.used !== undefined);
      const what = sized ? "The disks could not be listed" : "How full the disks are could not be read";
      view.append(el("p", { class: "dim" }, `${what}: ${disks.why}`));
    } else if (groups.size === 0 && other.length === 0) {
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
