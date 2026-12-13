// Storage: what Recipe holds on disk, by kind, with a way to remove each, and
// what was done. Recipe reports the person's store; the system's own software
// has no size.

import { ask, change } from "../api.js";
import { el } from "../kit/dom.js";
import { panel, button } from "../kit/panel.js";
import { go, flash } from "../kit/frame.js";
import { bytes, when } from "../kit/words.js";

const refusalText = (error) => String((error && error.text) || error || "").trim().replace(/^Error:\s*/, "");

const counted = (n, one, many) => `${n} ${n === 1 ? one : many}`;

async function soft(op, args, fallback = null) {
  try {
    return await ask(op, args);
  } catch (error) {
    return fallback;
  }
}

const shown = (recipes, name) => {
  const found = recipes.find((recipe) => recipe.name === name);
  return (found && found.about && found.about.title) || (found && found.name) || name;
};

// One line of `recipe history`, as a sentence.
function historySentence(recipes, entry) {
  const name = shown(recipes, entry.package);
  const what = String(entry.what || "");
  if (what === "install") {
    let words = entry.from && entry.from !== entry.to
      ? `Installed ${name} ${entry.to}, over ${entry.from}`
      : `Installed ${name} ${entry.to}`;
    if (entry.source) words += `, from ${entry.source}`;
    return words;
  }
  if (what === "update") {
    let words = entry.from && entry.from !== entry.to
      ? `Updated ${name} from ${entry.from} to ${entry.to}`
      : `Updated ${name} to ${entry.to}`;
    if (entry.source) words += `, from ${entry.source}`;
    return words;
  }
  if (what === "remove") return `Removed ${name} ${entry.from}`;
  return entry.package ? `${entry.what} ${entry.package}` : String(entry.what || "");
}

export const page = {
  path: "/storage",

  async read() {
    const listAnswer = await ask("recipe.list", {});
    const storage = await ask("recipe.storage", {});
    const [history, everyone] = await Promise.all([
      soft("recipe.history", { place: "me" }),
      soft("recipe.installed", { place: "everyone" }),
    ]);
    let historyEveryone = null;
    let historyProblem = "";
    try {
      historyEveryone = await ask("recipe.history", { place: "everyone" });
    } catch (error) {
      historyProblem = refusalText(error);
    }
    return { list: listAnswer, storage, history, historyEveryone, historyProblem, everyone };
  },

  draw(data) {
    const recipes = data.list.recipes || [];
    const kinds = data.storage.kinds || [];
    const total = Number(data.storage.total_bytes) || kinds.reduce((sum, kind) => sum + (Number(kind.bytes) || 0), 0);

    const kindOf = (name) => kinds.find((kind) => kind.kind === name) || { kind: name, bytes: 0, removable: false, programs: [] };

    const notInstalled = ["downloaded", "built", "kept", "unfinished"]
      .reduce((sum, name) => sum + (Number(kindOf(name).bytes) || 0), 0);

    // A system change writes into the other root (B) on an A/B computer; its
    // software has no store of its own that Recipe reports.
    const manyRoots = Boolean(data.everyone && data.everyone.booted);
    const otherRoot = manyRoots ? String((data.everyone.other && data.everyone.other.root) || "") : "";
    const otherWords = otherRoot ? `the other root (${otherRoot})` : "the other root";
    const systemPackages = manyRoots
      ? ((data.everyone.other && data.everyone.other.packages) || []).filter((item) => !item.release)
      : [];
    const hasSystem = Boolean(data.everyone);

    const root = el("div", { style: "display:flex;flex-direction:column;gap:14px;min-width:0" });

    const start = async (op, args) => {
      try {
        const answer = await change(op, args);
        if (answer && answer.run) go(`/run/${answer.run}`);
      } catch (error) {
        flash(refusalText(error));
      }
    };

    root.append(el("div", { class: "hd" },
      el("div", {},
        el("h1", {}, `Recipe holds ${bytes(total)} in your own store`),
        el("p", { class: "dim" }, "One line for each kind of what it keeps, with a way to remove it.")),
      el("div", { class: "row" },
        button("Clean up everything not installed", {
          off: notInstalled === 0,
          onPress: () => start("recipe.cleanup", {}),
        }))));

    // One line for each of the seven kinds, with its programs and what removes it.
    const kindWords = {
      installed: "The files of what is installed. A program is removed from Installed.",
      downloaded: "Downloads of programs that are not installed.",
      built: "Build material and results of programs that are not installed.",
      kept: "Downloads and build material of installed programs that have the keep option.",
      unfinished: "What a run that was interrupted left behind.",
      build_image: "The cached compiler image. It is fetched again when a recipe needs it.",
      logs: "Diagnostic logs of runs.",
    };
    const order = ["installed", "downloaded", "built", "kept", "unfinished", "build_image", "logs"];

    const panelBody = el("section", { class: "panel" });
    for (const name of order) {
      const kind = kinds.find((each) => each.kind === name);
      if (!kind) continue;
      let words = kindWords[name] || name;
      if (kind.path) words += ` In ${kind.path}.`;

      const action = el("span", { class: "end" });
      if (name === "installed") {
        action.append(el("a", { class: "b", href: "#/installed" }, "Show what is installed"));
      } else if (name === "build_image") {
        action.append(button("Remove", {
          off: !kind.removable || !kind.bytes,
          onPress: () => start("recipe.remove-image", {}),
        }));
      } else if (name === "logs") {
        action.append(button("Remove", {
          off: !kind.removable || !kind.bytes,
          onPress: () => start("recipe.cleanup-logs", {}),
        }));
      }

      panelBody.append(el("div", { class: "row", style: "justify-content:space-between;border-top:1px solid var(--hair);padding-top:9px" },
        el("div", {},
          el("strong", {}, name === "installed" ? "Installed programs"
            : name === "downloaded" ? "Downloaded"
            : name === "built" ? "Built"
            : name === "kept" ? "Kept by choice"
            : name === "unfinished" ? "Unfinished runs"
            : name === "build_image" ? "Build image"
            : name === "logs" ? "Logs" : kind.kind),
          el("small", { class: "dim" }, words)),
        el("span", {}, bytes(kind.bytes)),
        action));

      // Each program of a kind that is removed one at a time.
      if (["downloaded", "built", "kept", "unfinished"].includes(name)) {
        for (const program of kind.programs || []) {
          const what = name === "downloaded" ? { name: program.name, what: "downloads" }
            : name === "kept" ? { name: program.name }
            : { name: program.name, what: "build" };
          panelBody.append(el("div", { class: "row", style: "justify-content:space-between;padding-left:18px" },
            el("span", { class: "dim" }, shown(recipes, program.name)),
            el("span", { class: "dim" }, bytes(program.bytes)),
            el("span", { class: "end" },
              button("Remove", {
                off: !kind.removable,
                onPress: () => start("recipe.cleanup", what),
              }))));
        }
      }
    }
    root.append(panelBody);

    if (hasSystem) {
      const line = systemPackages.length
        ? `${counted(systemPackages.length, "program", "programs")} only in ${otherWords}, active when it is started. Recipe reports no size for the system's own software.`
        : "Recipe reports no size for the system's own software.";
      root.append(panel("Software of the system", {}, el("p", { class: "dim" }, line)));
    }

    // What was done, newest first across the stores.
    const done = [];
    let known = false;
    const problem = data.historyProblem || "";
    if (data.history && Array.isArray(data.history.history)) {
      known = true;
      for (const entry of data.history.history) done.push({ entry, place: "for me" });
    }
    if (data.historyEveryone && Array.isArray(data.historyEveryone.history)) {
      known = true;
      for (const entry of data.historyEveryone.history) done.push({ entry, place: "for everyone" });
    }
    done.sort((left, right) => (Number(right.entry.at) || 0) - (Number(left.entry.at) || 0));

    const historyBody = panel("What was done", {},
      el("p", { class: "dim" }, "Newest first. Recipe keeps the newest entries of this record."));
    if (done.length) {
      for (const each of done) {
        historyBody.append(el("div", { class: "row", style: "justify-content:space-between" },
          el("span", { style: "flex:1 1 240px" }, historySentence(recipes, each.entry)),
          el("span", { class: "dim end" }, `${when(each.entry.at)} · ${each.place}`)));
      }
    } else {
      historyBody.append(el("p", { class: "dim" }, known
        ? "Nothing has been done to the installed software yet"
        : "Recipe could not say what was done."));
    }
    if (problem) {
      historyBody.append(el("p", { class: "dim" },
        `Recipe cannot yet say what was done for everyone: ${problem}`));
    }
    root.append(historyBody);

    return root;
  },

  leave() {},
};
