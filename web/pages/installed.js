// Installed: for me, for everyone in the running root, and in the other root.
// Every mark comes from Recipe: nothing here compares versions on its own.

import { ask, change } from "../api.js";
import { el } from "../kit/dom.js";
import { panel, button, copyForAgent } from "../kit/panel.js";
import { table } from "../kit/table.js";
import { before } from "../kit/before.js";
import { go, setBadge, flash } from "../kit/frame.js";
import { bytes, list } from "../kit/words.js";

const counted = (n, one, many) => `${n} ${n === 1 ? one : many}`;

function stack(...children) {
  return el("div", { style: "display:flex;flex-direction:column;gap:14px;min-width:0" }, ...children);
}

async function soft(op, args, fallback = null) {
  try {
    return await ask(op, args);
  } catch (error) {
    return fallback;
  }
}

const refusalText = (error) => String((error && error.text) || error || "").trim().replace(/^Error:\s*/, "");

// A newer recipe asks for more: exactly what Recipe called "added" or
// "raised". recweb does not classify anything Recipe did not.
function changeAsksMore(change) {
  if (!change) return false;
  const kind = String(change.kind || "");
  return kind === "added" || kind === "raised";
}

function updateAsksMore(update) {
  return Array.isArray(update.changes) && update.changes.some(changeAsksMore);
}

function dateOnly(seconds) {
  if (!seconds) return "";
  return new Date(seconds * 1000).toLocaleDateString(undefined, {
    day: "numeric",
    month: "short",
    year: "numeric",
  });
}

const shown = (recipe) => (recipe && recipe.about && recipe.about.title) || (recipe && recipe.name) || "";

// The upstream answer of the last "Check for updates": kept across reads, as
// in the Recipe app.
let upstream = null;
let upstreamChecked = false;

export const page = {
  path: "/installed",

  async read() {
    const listAnswer = await ask("recipe.list", {});
    const [me, everyone, updatesMe, about] = await Promise.all([
      ask("recipe.installed", { place: "me" }),
      ask("recipe.installed", { place: "everyone" }),
      soft("recipe.updates", { place: "me" }),
      soft("system.about", {}),
    ]);
    // Recipe's own words when it cannot say what can be updated for everyone.
    let updatesEveryone = null;
    let updatesProblem = "";
    try {
      updatesEveryone = await ask("recipe.updates", { place: "everyone" });
    } catch (error) {
      updatesProblem = refusalText(error);
    }
    return { list: listAnswer, me, everyone, updatesMe, updatesEveryone, updatesProblem, about };
  },

  draw(data) {
    const recipes = new Map();
    for (const recipe of data.list.recipes || []) {
      if (!recipes.has(recipe.name)) recipes.set(recipe.name, recipe);
    }
    const sources = data.list.sources || [];

    // The system's own software: two roots (`booted`, `other`) or one (`packages`).
    const manyRoots = Boolean(data.everyone && data.everyone.booted);
    const bootedRoot = manyRoots ? String(data.everyone.booted.root || "") : "";
    const otherRoot = manyRoots ? String((data.everyone.other && data.everyone.other.root) || "") : "";
    const runningWords = bootedRoot ? `the running root (${bootedRoot})` : "the running root";
    const otherWords = otherRoot ? `the other root (${otherRoot})` : "the other root";
    const rootName = otherRoot || "B";

    const isReserved = (name) => name === "system-effects" || name === "previous-kernel";
    const bootedPackages = manyRoots
      ? (data.everyone.booted.packages || []).filter((item) => !isReserved(item.name))
      : (data.everyone.packages || []).filter((item) => !isReserved(item.name));
    const otherPackages = manyRoots
      ? (data.everyone.other && data.everyone.other.packages || []).filter((item) => !isReserved(item.name))
      : [];
    const notDone = (data.everyone && data.everyone.not_done) || [];

    const mePackages = (data.me.packages || []).filter((item) => !isReserved(item.name));
    // The person's updates: `recipe updates` names some, and each installed
    // item carries its own "Update" mark. The app adds the mark, then merges
    // the answer; the answer's `changes` say what the update newly asks for.
    const answerUpdates = data.updatesMe && Array.isArray(data.updatesMe.updates) ? data.updatesMe.updates : [];
    const meUpdates = answerUpdates.map((update) => ({ ...update }));
    for (const item of mePackages) {
      const mark = item.update;
      if (!mark || !mark.to) continue;
      if (meUpdates.some((update) => update.name === item.name)) continue;
      meUpdates.push({ name: item.name, from: item.version, to: mark.to, reason: mark.reason });
    }
    // For everyone it needs brief 7's answer; when Recipe does not support it,
    // the page says so and shows the rest. As the Recipe app does, a mark is
    // kept only for software the booted root lists, and it sits on that row:
    // the `--system update` writes into the other root, but the running root's
    // list is what the person sees and updates.
    const bootedNames = new Set(bootedPackages.filter((item) => !item.release).map((item) => item.name));
    const systemUpdates = data.updatesEveryone && Array.isArray(data.updatesEveryone.updates)
      ? data.updatesEveryone.updates.filter((update) => bootedNames.has(update.name))
      : null;
    const updatesProblem = data.updatesProblem || "";

    // The group whose rows carry the system marks: the running root on A/B,
    // the only root on a computer with one.
    const systemMarkGroup = manyRoots ? "booted" : "computer";

    const updateOf = (group, name) => {
      if (group === "me") return meUpdates.find((item) => item.name === name) || null;
      if (group === systemMarkGroup && systemUpdates) {
        return systemUpdates.find((item) => item.name === name) || null;
      }
      return null;
    };

    const upstreamOf = (name) => (upstream || []).find((item) => item.name === name) || null;

    const baseWords = (item) => {
      const name = data.about && data.about.os && data.about.os.name;
      return `${name || "This system"} ${item.version}, the base system`;
    };

    const groupOf = (place) => {
      if (place === "me") return mePackages;
      if (place === "other") return otherPackages;
      return bootedPackages;
    };

    // What else in the root the change goes into needs this one.
    const neededBy = (name, place) => {
      const items = groupOf(place === "me" ? (manyRoots ? "me" : "computer") : place);
      return items
        .filter((item) => item.name !== name && !item.release && Array.isArray(item.dependencies) && item.dependencies.includes(name))
        .map((item) => shown(recipes.get(item.name)) || item.name)
        .sort();
    };

    const lastDesktopWords = (item, place) => {
      if (!item.sessions) return "";
      const items = groupOf(place);
      if (items.some((other) => other.name !== item.name && other.sessions > 0)) return "";
      const where = manyRoots ? `the other root (${otherRoot})` : "this computer";
      return `This is the last desktop in ${where}. After it is removed the computer starts to a text login. A desktop can be installed again with Recipe from there: recipe --system install ${item.name}, with the name of the desktop.`;
    };

    const updateCell = (update) => {
      if (!update) return "";
      return update.reason === "recipe" ? "Update, another recipe" : `Update to ${update.to}`;
    };

    const upstreamCell = (name) => {
      const found = upstreamOf(name);
      return found && found.newer ? `upstream has ${found.latest}` : "";
    };

    const commandOf = (name, place, onlyProgram) => {
      const qualified = recipes.has(name) && recipes.get(name).source ? `${recipes.get(name).source}:${name}` : name;
      return `${place === "me" ? "recipe" : "sudo recipe --system"} remove ${qualified} --machine-events${onlyProgram ? " --keep" : ""} --stop-on-stdin-close`;
    };

    // The upstream ask: every installed program that has a recipe, once.
    const checkUpstream = async () => {
      const names = [];
      for (const item of data.me.packages || []) if (!isReserved(item.name)) names.push(item.name);
      for (const item of bootedPackages) if (!item.release) names.push(item.name);
      for (const item of otherPackages) if (!item.release && !names.includes(item.name)) names.push(item.name);
      try {
        const answer = await ask("recipe.upstream", { names });
        upstream = (answer && answer.upstream) || [];
        upstreamChecked = true;
        show();
      } catch (error) {
        flash(refusalText(error));
      }
    };

    // Update all: one run for everyone first, then one for the person. A newer
    // recipe that asks for more is left out, by name, to be read on its page.
    const updateAll = async () => {
      const takenMe = [];
      const takenEveryone = [];
      const waiting = [];
      const unknown = [];
      for (const update of meUpdates) {
        // Recipe did not say what it newly asks for: the app includes it anyway.
        if (!Array.isArray(update.changes)) {
          unknown.push(update);
          takenMe.push(update);
        } else if (updateAsksMore(update)) waiting.push(update);
        else takenMe.push(update);
      }
      for (const update of systemUpdates || []) {
        if (!Array.isArray(update.changes)) {
          unknown.push(update);
          takenEveryone.push(update);
        } else if (updateAsksMore(update)) waiting.push(update);
        else takenEveryone.push(update);
      }
      const ids = [];
      let problem = "";
      try {
        if (takenEveryone.length) {
          const answer = await change("recipe.update", {
            place: "everyone",
            names: takenEveryone.map((update) => update.name),
          });
          if (answer && answer.run) ids.push(answer.run);
        }
        if (takenMe.length) {
          const answer = await change("recipe.update", {
            place: "me",
            names: takenMe.map((update) => update.name),
          });
          if (answer && answer.run) ids.push(answer.run);
        }
      } catch (error) {
        problem = refusalText(error);
      }
      if (ids.length) {
        if (problem) flash(problem);
        go(`/run/${ids.join(",")}`);
      } else if (problem) {
        flash(problem);
      }
    };

    // The question before a removal, on this page, as the Remove screen.
    let asking = null;
    let selection = null;

    // One element holds the page; drawing it again keeps press handlers working.
    const host = el("div", { style: "display:flex;flex-direction:column;gap:14px;min-width:0" });
    const show = () => {
      host.replaceChildren(content());
    };

    const removeWords = (item, place) => {
      const recipe = recipes.get(item.name);
      const parts = [];
      if (place === "me") {
        const menu = (recipe && recipe.about && recipe.about.adds && recipe.about.adds.menu) || [];
        parts.push(menu.length
          ? `${shown(recipe)} leaves the applications menu and is no longer installed.`
          : "It is no longer installed.");
      } else if (manyRoots) {
        parts.push(place === "other"
          ? `It is taken out of ${otherWords}, which is the only root that holds it.`
          : `It is taken out of ${otherWords}. ${runningWords.charAt(0).toUpperCase() + runningWords.slice(1)} keeps it until root ${rootName} is started.`);
      } else {
        parts.push("It is taken out of this computer's system, for everyone, at once. Programs that are already running may need a restart.");
      }
      parts.push("Whatever is left of its downloads and build is removed with it.");
      const keeps = (recipe && recipe.about && recipe.about.keeps) || [];
      parts.push(keeps.length
        ? `What it wrote in your home folder stays: ${keeps.join(", ")}.`
        : "What it wrote in your home folder stays.");
      return parts.join(" ");
    };

    const content = () => {
      const root = stack();

      if (asking) {
        const { item, place } = asking;
        const placeArg = place === "me" ? "me" : "everyone";
        const command = commandOf(item.name, place, false);
        root.append(before({
          title: `Remove ${shown(recipes.get(item.name)) || item.name} ${item.version}?`,
          lead: "Nothing has started. This is what will happen if you go on.",
          happens: [removeWords(item, place), lastDesktopWords(item, place)].filter(Boolean).join(" "),
          command,
          go: `Remove ${shown(recipes.get(item.name)) || item.name}`,
          onGo: async () => {
            try {
              const answer = await change("recipe.remove", { place: placeArg, name: item.name });
              if (answer && answer.run) go(`/run/${answer.run}`);
            } catch (error) {
              flash(refusalText(error));
              asking = null;
              show();
            }
          },
          onCancel: () => {
            asking = null;
            show();
          },
        }));
        return root;
      }

      // The top: what is installed, and what can be done with it as a whole.
      const meCount = mePackages.filter((item) => !item.release).length;
      const bootedCount = bootedPackages.filter((item) => !item.release).length;
      const otherCount = otherPackages.filter((item) => !item.release).length;
      const meSize = mePackages.reduce((sum, item) => sum + (Number(item.size_bytes) || 0), 0);

      const meUpdateCount = meUpdates.length;
      const systemUpdateCount = (systemUpdates || []).length;
      const updateCount = meUpdateCount + systemUpdateCount;
      setBadge("/installed", updateCount);
      // What Update all would really start: everything except an update whose
      // newer recipe asks for more. Unknown changes are runnable.
      const allUpdates = [...meUpdates, ...(systemUpdates || [])];
      const runnableUpdates = allUpdates.filter((update) => !Array.isArray(update.changes) || !updateAsksMore(update));

      let summary;
      if (!meCount && !bootedCount && !otherCount) {
        summary = "Nothing is installed from recipes yet.";
      } else if (!manyRoots) {
        summary = `${counted(meCount + bootedCount, "program", "programs")}: ${meCount} for me, ${bootedCount} for everyone.`;
      } else {
        summary = `${counted(meCount + bootedCount, "program", "programs")}: ${meCount} for me, ${bootedCount} for everyone.`;
        if (otherCount) summary += ` ${otherCount} more only in ${otherWords}.`;
      }

      const heading = el("div", {},
        el("h1", {}, "Installed"),
        el("p", { class: "dim" }, summary));
      if (updateCount) {
        heading.append(el("p", { class: "dim" },
          `${counted(updateCount, "program", "programs")} can be updated now: the recipes name a newer version.`));
      }
      if (upstreamChecked) {
        const newer = (upstream || []).filter((item) => item.newer).length;
        heading.append(el("p", { class: "dim" }, newer
          ? `Upstream has a newer version than the recipe installs for ${counted(newer, "program", "programs")}. Nothing to press for those: the recipe has to be updated first.`
          : "Upstream has nothing newer than the recipes install."));
      }
      if (updatesProblem) {
        heading.append(el("p", { class: "dim" },
          `Recipe cannot yet say which programs for everyone can be updated: ${updatesProblem}`));
      }

      const actions = el("div", { class: "row" },
        button("Check for updates", { off: !(data.me.packages || []).length && !bootedPackages.length && !otherPackages.length, onPress: checkUpstream }),
        button("Update all", { main: true, off: !runnableUpdates.length, onPress: updateAll }));

      root.append(el("div", { class: "hd" }, heading, actions));

      // What Update all takes, what it leaves out, and what Recipe does not know.
      const waiting = [];
      const unknown = [];
      for (const update of [...meUpdates, ...(systemUpdates || [])]) {
        if (!Array.isArray(update.changes)) unknown.push(update);
        else if (updateAsksMore(update)) waiting.push(update);
      }
      if (updateCount) {
        const taken = [...meUpdates, ...(systemUpdates || [])]
          .filter((update) => !waiting.includes(update))
          .map((update) => shown(recipes.get(update.name)) || update.name);
        const sentence = el("p", { class: "dim" });
        if (taken.length) sentence.append(`Update all takes ${list(taken)}. `);
        if (waiting.length) {
          sentence.append(waiting.length === 1
            ? `${shown(recipes.get(waiting[0].name)) || waiting[0].name} waits: its newer recipe asks for more. `
            : `${list(waiting.map((update) => shown(recipes.get(update.name)) || update.name))} wait: their newer recipes ask for more. `);
          waiting.forEach((update, index) => {
            if (index) sentence.append(" · ");
            sentence.append(el("a", { class: "l", href: `#/program/${update.name}` },
              `See what ${shown(recipes.get(update.name)) || update.name} asks`));
          });
        }
        root.append(sentence);
        if (unknown.length) {
          const names = list(unknown.map((update) => shown(recipes.get(update.name)) || update.name));
          const one = unknown.length === 1;
          root.append(el("p", { class: "dim" },
            `Recipe does not know what ${one ? "change" : "changes"} ${names} ${one ? "asks" : "ask"} for, so Update all includes ` +
              `${one ? "it as it is" : "them as they are"}.`));
        }
      }

      // The groups: where the software is. Each says what its place means.
      const groups = [];
      if (mePackages.length) {
        groups.push({
          key: "me",
          place: "me",
          label: "For me",
          title: `For me · works at once, for you only · ${counted(meCount, "program", "programs")}${meSize ? `, ${bytes(meSize)}` : ""}`,
          items: mePackages,
        });
      }
      if (bootedPackages.length) {
        groups.push({
          key: manyRoots ? "booted" : "computer",
          place: manyRoots ? "booted" : "computer",
          label: manyRoots ? `For everyone, in ${runningWords}` : "For everyone",
          title: manyRoots
            ? `For everyone · in ${runningWords}, active now · ${counted(bootedCount, "program", "programs")}`
            : `For everyone · part of the system, active now · ${counted(bootedCount, "program", "programs")}`,
          items: bootedPackages,
        });
      }
      if (otherPackages.length) {
        groups.push({
          key: "other",
          place: "other",
          label: `In ${otherWords}`,
          title: `In ${otherWords} · active when root ${rootName} is started · ${counted(otherCount, "program", "programs")}`,
          items: otherPackages,
        });
      }

      for (const group of groups) {
        const system = group.place !== "me";
        const columns = system
          ? [
              { name: "Name", width: "28%" },
              { name: "Version", width: "12%", hidden: true },
              { name: "Update", width: "21%" },
              { name: "Newer upstream", width: "20%", hidden: true },
              { name: "Installed", width: "12%", hidden: true },
            ]
          : [
              { name: "Name", width: "28%" },
              { name: "Version", width: "12%", hidden: true },
              { name: "Update", width: "21%" },
              { name: "Newer upstream", width: "20%", hidden: true },
              { name: "Installed", width: "12%", hidden: true },
              { name: "Size", width: "7%", hidden: true },
            ];
        const rows = group.items.map((item) => {
          const name = shown(recipes.get(item.name)) || item.name;
          if (item.release) {
            return system
              ? [baseWords(item), "", "", "", ""]
              : [baseWords(item), "", "", "", "", ""];
          }
          const mark = updateOf(group.place, item.name);
          return system
            ? [name, item.version || "", updateCell(mark), upstreamCell(item.name), ""]
            : [
                name,
                item.version || "",
                updateCell(mark),
                upstreamCell(item.name),
                dateOnly(item.installed_on),
                item.size_bytes ? bytes(item.size_bytes) : "",
              ];
        });
        const chosen = selection && selection.group === group.key ? selection.index : -1;
        root.append(el("h2", {}, group.title));
        root.append(table(columns, rows, {
          label: group.label,
          chosen,
          onChoose: (index) => {
            if (!rows[index]) return;
            selection = { group: group.key, index };
            show();
          },
        }));
      }

      // System changes that were wiped from the other root and could not be
      // written again: Recipe's error, and the facts for one's own agent.
      for (const entry of notDone) {
        const issue = `Recipe could not write ${entry.package} into ${otherWords} again after it was wiped from there.`;
        const text = `The issue:\n${issue}\n\nThe facts:\n- Recipe's own message: ${entry.error}\n- ${entry.package} is gone from ${otherWords} because it was made a copy of ${runningWords}.\n- Recipe tries again by itself on the next system action.\n`;
        root.append(panel(`Not done yet: ${entry.package}`, { tone: "open" },
          el("p", {}, `${entry.package} was written into ${otherWords} and is gone from it, because ${otherWords} was made a copy of ${runningWords}. Writing it again did not work. Recipe tries again by itself the next time you change system software.`),
          el("p", {}, entry.error),
          el("div", { class: "row" }, copyForAgent(() => text))));
      }

      if (!groups.length) {
        root.append(panel("Nothing installed from recipes yet", {},
          el("p", { class: "dim" }, "Everything installed here comes from a recipe. Browse shows what there is to install."),
          el("a", { class: "b", href: "#/browse" }, "Browse the catalog")));
      }

      // The row chosen in a table: one panel for it, sticky above the status line.
      if (selection) {
        const group = groups.find((each) => each.key === selection.group);
        const item = group && group.items[selection.index];
        if (item) {
          const place = group.place;
          const placeArg = place === "me" ? "me" : "everyone";
          const recipe = recipes.get(item.name);
          const name = shown(recipe) || item.name;
          const mark = updateOf(place, item.name);
          const blocked = place === "me" ? [] : neededBy(item.name, place);
          const parts = [];
          let about;
          if (item.release) {
            about = "The files of the system release this computer runs. A newer release replaces it as a whole; it is not updated or removed like a program. \"Check for updates\" says whether there is one.";
          } else {
            about = recipe ? `${recipe.description || ""}` : "Its recipe is gone: no recipe for it is in the collection or the sources any more.";
            if (place === "me") about += " It is in your own store: only you have it.";
            else if (manyRoots && place === "booted") about += ` It is in ${runningWords}, for everyone, and active now.`;
            else if (manyRoots) about += ` Only ${otherWords} holds it. It becomes active when root ${rootName} is started.`;
            else about += " It is part of this computer's system, for everyone, and active now.";
            if (blocked.length) {
              about += ` Needed by: ${blocked.join(", ")}. It cannot be removed while ${blocked.length === 1 ? "it is" : "they are"} installed: remove ${blocked.length === 1 ? "it" : "them"} first.`;
            }
          }
          if (mark) {
            const what = mark.reason === "recipe"
              ? `the recipe has changed for the installed version ${item.version}`
              : `the recipe installs ${mark.to}`;
            let words;
            if (place === "booted") {
              words = `Update: ${what}. The change is written into ${otherWords}, not into ${runningWords}, and is active when root ${rootName} is started.`;
            } else if (place === "computer") {
              words = `Update: ${what}. The change is written into this computer's system and is active at once.`;
            } else {
              words = `Update: ${what}.`;
            }
            parts.push(el("p", {}, el("strong", {}, words)));
          }
          const actionsRow = el("div", { class: "row" });
          if (!item.release) {
            actionsRow.append(el("a", { class: "b", href: `#/program/${item.name}` }, "Its page"));
          }
          if (item.release) {
            actionsRow.append(button("Check for updates", { main: true, onPress: () => go(manyRoots ? "/roots" : "/updater") }));
          }
          if (!item.release && !blocked.length) {
            actionsRow.append(button("Remove…", {
              onPress: () => {
                asking = { item, place };
                show();
              },
            }));
          }
          if (mark) {
            actionsRow.append(button("Update", {
              main: true,
              onPress: async () => {
                const update = updateOf(place, item.name);
                if (updateAsksMore(update)) {
                  flash(`${name} may use more than before. Read what changes, then press Update.`);
                  go(`/program/${item.name}`);
                  return;
                }
                try {
                  const answer = await change("recipe.update", { place: placeArg, names: [item.name] });
                  if (answer && answer.run) go(`/run/${answer.run}`);
                } catch (error) {
                  flash(refusalText(error));
                }
              },
            }));
          }
          parts.unshift(el("div", { class: "row", style: "flex-wrap:wrap" },
            el("div", { style: "flex:1 1 420px" },
              el("h2", {}, `${name} ${item.release ? "" : item.version || ""}`.trim()),
              el("p", { class: "dim" }, about)),
            actionsRow));
          root.append(el("section", { class: "panel sticky" }, ...parts));
        }
      }
      return root;
    };

    show();
    return host;
  },

  leave() {},
};
