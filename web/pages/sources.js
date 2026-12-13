// Sources: where recipes come from, fetching their lists again, adding one,
// and removing one. A recipe of a source is named SOURCE:NAME.

import { ask, change } from "../api.js";
import { el } from "../kit/dom.js";
import { panel, button } from "../kit/panel.js";
import { before } from "../kit/before.js";
import { go, flash } from "../kit/frame.js";

// Browse's filter, kept in the tab so that "Show its recipes" arrives filtered.
const SOURCE_FILTER = "recweb.browse.source";

const refusalText = (error) => String((error && error.text) || error || "").trim().replace(/^Error:\s*/, "");

const counted = (n, one, many) => `${n} ${n === 1 ? one : many}`;

function shownOrigin(origin) {
  if (origin.title) return origin.title;
  if (origin.name === "local") return "your own recipes";
  if (origin.name === "image") return "the recipes shipped with the system";
  return origin.name;
}

function originState(origin) {
  if (origin.problem) return origin.problem;
  if (origin.kind !== "remote") return "A folder on this computer, read as it is";
  if (!origin.checked) return "Its list was never fetched";
  const when = new Date(origin.checked * 1000);
  const time = when.toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" });
  const today = new Date();
  if (when.toDateString() === today.toDateString()) return `Its list was fetched today at ${time}`;
  return `Its list was fetched on ${when.toLocaleDateString(undefined, { day: "numeric", month: "short", year: "numeric" })}`;
}

function rememberSourceFilter(name) {
  try {
    sessionStorage.setItem(SOURCE_FILTER, name);
  } catch (error) {
    // Browse starts with all sources then.
  }
}

export const page = {
  path: "/sources",

  async read() {
    const listAnswer = await ask("recipe.list", {});
    return { list: listAnswer };
  },

  draw(data) {
    const origins = data.list.sources || [];
    const problems = data.list.problems || [];
    const recipes = data.list.recipes || [];

    const countFrom = (origin) => recipes.filter((recipe) => recipe.source === origin && (!recipe.about || recipe.about.kind !== "library")).length;

    const start = async (op, args) => {
      try {
        const answer = await change(op, args);
        if (answer && answer.run) go(`/run/${answer.run}`);
      } catch (error) {
        flash(refusalText(error));
      }
    };

    let adding = false;
    let address = "";
    let folder = "";
    let asking = null;

    const root = el("div", { style: "display:flex;flex-direction:column;gap:14px;min-width:0" });

    const render = () => {
      root.replaceChildren();

      if (asking) {
        const origin = origins.find((each) => each.name === asking) || { name: asking };
        root.append(before({
          title: `Remove the source ${shownOrigin(origin)}?`,
          lead: "Nothing has started. This is what will happen if you go on.",
          happens: "Its recipes are no longer offered. What was installed from it stays installed.",
          command: `sudo recipe source remove ${asking} --package-root /var/lib/recipe`,
          go: `Remove ${shownOrigin(origin)}`,
          onGo: async () => {
            try {
              const answer = await change("recipe.source-remove", { name: asking });
              if (answer && answer.run) go(`/run/${answer.run}`);
            } catch (error) {
              flash(refusalText(error));
              asking = null;
              render();
            }
          },
          onCancel: () => {
            asking = null;
            render();
          },
        }));
        return;
      }

      const header = el("div", { class: "hd" },
        el("div", {},
          el("h1", {}, "Sources"),
          el("p", { class: "dim" }, "Where recipes come from: repositories whose list is fetched, and folders on this computer. Nothing is installed from a source until you ask.")),
        el("div", { class: "row" },
          button("Fetch all again", { onPress: () => start("recipe.refresh", {}) }),
          button("Add a source…", { main: true, onPress: () => { adding = !adding; render(); } })));
      root.append(header);

      if (adding) {
        const addressBox = el("input", {
          class: "f",
          type: "text",
          "aria-label": "The address of a repository of recipes",
          placeholder: "https://…",
          style: "flex: 1 1 320px",
          onInput: (event) => { address = event.target.value.trim(); },
        });
        const folderBox = el("input", {
          class: "f",
          type: "text",
          "aria-label": "A folder on this computer",
          placeholder: "/home/you/my-recipes",
          style: "flex: 1 1 320px",
          onInput: (event) => { folder = event.target.value.trim(); },
        });
        root.append(panel("Add a source", {},
          el("p", { class: "dim" }, "A repository of recipes is fetched and its list read again when it changes. A folder is read as it is; Recipe can read recipes of your own from one."),
          el("div", { class: "row" },
            addressBox,
            button("Add this address", {
              main: true,
              off: !address,
              onPress: () => address && start("recipe.source-add", { address }),
            })),
          el("div", { class: "row" },
            folderBox,
            button("Add this folder", {
              onPress: () => folder && start("recipe.source-add", { folder }),
            })),
          el("p", { class: "dim" }, "The folder must be one this computer can read. Recipe reads its .rhai files, one recipe for each.")));
      }

      for (const origin of origins) {
        const recipesHere = countFrom(origin.name);
        const title = shownOrigin(origin);
        const capital = title.charAt(0).toUpperCase() + title.slice(1);
        const body = el("div", { style: "flex: 1 1 340px" },
          el("h2", {}, capital === origin.name ? capital : `${capital} (${origin.name})`),
          el("p", { class: "dim m" }, origin.kind === "remote" ? origin.address : origin.path),
          el("p", { class: origin.problem ? "warn" : "" },
            `${counted(recipesHere, "recipe", "recipes")}. ${originState(origin)}.`));
        const actions = el("div", { class: "row" });
        if (recipesHere) {
          actions.append(button("Show its recipes", {
            onPress: () => {
              rememberSourceFilter(origin.name);
              go("/browse");
            },
          }));
        }
        if (origin.kind === "remote") {
          actions.append(button("Fetch again", { onPress: () => start("recipe.refresh", { source: origin.name }) }));
        }
        if (origin.name !== "local" && origin.name !== "image" && origin.kind !== "release") {
          actions.append(button("Remove…", {
            onPress: () => {
              asking = origin.name;
              render();
            },
          }));
        }
        body.append(actions);
        root.append(el("section", { class: "panel" }, el("div", { class: "row" }, body)));
      }

      if (!origins.length) {
        root.append(panel("recipe named no source", {},
          el("p", { class: "dim" }, "Recipe answered with no source at all. Add one above to give it recipes.")));
      }

      if (problems.length) {
        const body = panel(counted(problems.length, "recipe could not be read", "recipes could not be read"), {},
          el("p", { class: "dim" }, "They are not offered until they can be."));
        for (const problem of problems) {
          const file = String(problem.path || "").split("/").pop();
          body.append(el("div", { class: "row", style: "align-items:flex-start" },
            el("span", { class: "m", style: "min-width:130px" }, file),
            el("span", { style: "flex:1 1 240px" }, problem.problem || "")));
        }
        root.append(body);
      }
    };

    render();
    return root;
  },

  leave() {},
};
