// Browse the catalog: the search, the source and the kind, then the recipes.
// Install and Update start at once; an update that asks for more opens the
// program's page instead.

import { ask, change } from "../api.js";
import { el } from "../kit/dom.js";
import { button } from "../kit/panel.js";
import { go, flash } from "../kit/frame.js";

const SOURCE_FILTER = "recweb.browse.source";

const CATEGORIES = {
  office: "Office",
  mail: "Mail",
  chat: "Chat",
  web: "Web",
  media: "Media",
  graphics: "Graphics",
  development: "Developer tools",
  games: "Games",
  utilities: "Utilities",
  "drivers-codecs": "Drivers and codecs",
};

const categoryTitle = (id) => CATEGORIES[id] || id || "";
const shown = (recipe) => (recipe.about && recipe.about.title) || recipe.name;

// A newer recipe asks for more: exactly what Recipe called "added" or
// "raised". recweb does not classify anything Recipe did not.
function changeAsksMore(change) {
  if (!change) return false;
  const kind = String(change.kind || "");
  return kind === "added" || kind === "raised";
}

function updateAsksMore(update) {
  return Boolean(update) && Array.isArray(update.changes) && update.changes.some(changeAsksMore);
}

// The last sentence of a not-runnable reason is the command that installs it
// anyway, which this window does not offer.
function unavailableLine(recipe) {
  let why = String(recipe.not_runnable_reason || "");
  const anyway = why.indexOf(" To install it anyway:");
  if (anyway >= 0) why = why.slice(0, anyway);
  return why.split("\n")[0].trim();
}

const refusalText = (error) => String((error && error.text) || error || "").trim();

function rememberSource(name) {
  try {
    if (name) sessionStorage.setItem(SOURCE_FILTER, name);
    else sessionStorage.removeItem(SOURCE_FILTER);
  } catch (error) {
    // The filter is a convenience only.
  }
}

function rememberedSource() {
  try {
    return sessionStorage.getItem(SOURCE_FILTER) || "";
  } catch (error) {
    return "";
  }
}

async function soft(op, args, fallback = null) {
  try {
    return await ask(op, args);
  } catch (error) {
    return fallback;
  }
}

export const page = {
  path: "/browse",

  async read() {
    const listAnswer = await ask("recipe.list", {});
    const [me, everyone, updatesMe, updatesEveryone] = await Promise.all([
      soft("recipe.installed", { place: "me" }),
      soft("recipe.installed", { place: "everyone" }),
      soft("recipe.updates", { place: "me" }),
      soft("recipe.updates", { place: "everyone" }),
    ]);
    return { list: listAnswer, me, everyone, updatesMe, updatesEveryone };
  },

  draw(data) {
    const recipes = (data.list.recipes || []).filter((recipe) => !recipe.about || recipe.about.kind !== "library");
    const origins = data.list.sources || [];

    const originShown = (origin) => {
      if (origin.title) return origin.title;
      if (origin.name === "local") return "your own recipes";
      if (origin.name === "image") return "the recipes shipped with the system";
      return origin.name;
    };
    const songsWithRecipes = new Set(recipes.map((recipe) => recipe.source));

    const manyRoots = Boolean(data.everyone && data.everyone.booted);
    const otherRoot = manyRoots ? String((data.everyone.other && data.everyone.other.root) || "") : "";
    const bootedRoot = manyRoots ? String(data.everyone.booted.root || "") : "";
    const systemGroup = manyRoots ? "other" : "computer";

    const isReserved = (name) => name === "system-effects" || name === "previous-kernel";
    const heldIn = (place) => {
      if (place === "me") return (data.me && data.me.packages || []).filter((item) => !isReserved(item.name));
      const list = manyRoots
        ? (place === "other" ? (data.everyone.other && data.everyone.other.packages) : data.everyone.booted.packages) || []
        : data.everyone && data.everyone.packages || [];
      return list.filter((item) => !isReserved(item.name));
    };
    const meHeld = new Map(heldIn("me").map((item) => [item.name, item]));
    const computerHeld = new Map(heldIn(manyRoots ? "booted" : "computer").map((item) => [item.name, item]));
    const otherHeld = new Map(heldIn("other").map((item) => [item.name, item]));

    const meUpdates = data.updatesMe && Array.isArray(data.updatesMe.updates) ? data.updatesMe.updates : null;
    const systemUpdates = data.updatesEveryone && Array.isArray(data.updatesEveryone.updates) ? data.updatesEveryone.updates : null;

    const updateFor = (name) => {
      const own = meUpdates && meUpdates.find((update) => update.name === name);
      if (own) return { update: own, place: "me" };
      if (systemUpdates) {
        const system = systemUpdates.find((update) => update.name === name);
        if (system) return { update: system, place: "everyone" };
      }
      const mark = meHeld.get(name);
      if (mark && mark.update) return { update: mark.update, place: "me" };
      return null;
    };

    const systemOnly = new Set();
    const systemRecipes = recipes.filter((recipe) => recipe.about && recipe.about.kind === "system");
    const libraryNeeded = (name, seen = new Set()) => {
      if (seen.has(name)) return false;
      seen.add(name);
      for (const group of systemRecipes) {
        if ((group.deps || []).includes(name)) return true;
      }
      for (const recipe of recipes) {
        if (recipe.about && recipe.about.kind === "library" && (recipe.deps || []).includes(name) && libraryNeeded(recipe.name, seen)) {
          return true;
        }
      }
      return false;
    };
    for (const recipe of recipes) {
      if (recipe.about && recipe.about.kind === "system") systemOnly.add(recipe.name);
      else if (recipe.about && recipe.about.kind === "library" && libraryNeeded(recipe.name)) systemOnly.add(recipe.name);
    }

    const installPlace = (name) => {
      if (!meHeld.has(name) && !systemOnly.has(name)) return "me";
      if (!computerHeld.has(name) && !otherHeld.has(name)) return "everyone";
      return null;
    };

    const start = async (op, name, place) => {
      try {
        const args = op === "recipe.install" ? { place, name } : { place, names: [name] };
        const answer = await change(op, args);
        if (answer && answer.run) go(`/run/${answer.run}`);
      } catch (error) {
        flash(refusalText(error));
      }
    };

    const fromRow = (name, place) => {
      const found = updateFor(name);
      if (found && updateAsksMore(found.update)) {
        flash(`${shown(recipes.find((recipe) => recipe.name === name) || { name })} may use more than before. Read what changes, then press Update.`);
        go(`/program/${name}`);
        return;
      }
      start("recipe.update", name, place);
    };

    let search = "";
    let category = "";
    let origin = rememberedSource();
    if (origin && !origins.some((each) => each.name === origin)) origin = "";

    const listRoot = el("section", { class: "panel rows" });

    const title = el("h1", {}, "All software");
    const subtitle = el("p", { class: "dim" }, "Each one is installed from a recipe you can read.");
    const root = el("div", { style: "display:flex;flex-direction:column;gap:14px;min-width:0" });

    const paint = () => {
      const from = origins.find((each) => each.name === origin);
      title.textContent = search ? `Search: ${search}` : category ? categoryTitle(category) : "All software";
      let words = "Each one is installed from a recipe you can read.";
      if (search && category) words = `Only in ${categoryTitle(category)}. ${words}`;
      if (from) words = `Only what ${originShown(from)} has. ${words}`;
      subtitle.textContent = words;

      listRoot.replaceChildren();
      const needle = search.toLowerCase();
      const shownRecipes = recipes.filter((recipe) => {
        if (category && recipe.about && recipe.about.category !== category) return false;
        if (origin && recipe.source !== origin) return false;
        if (!needle) return true;
        return [recipe.name, shown(recipe), recipe.description || ""]
          .some((text) => String(text).toLowerCase().includes(needle));
      });

      if (!shownRecipes.length) {
        listRoot.append(el("div", { class: "r", style: "justify-items:center;padding:22px" },
          el("span", { class: "dim" }, search ? `No recipe matches “${search}”.` : "Nothing here.")));
        return;
      }

      shownRecipes.sort((left, right) => shown(left).localeCompare(shown(right)));
      for (const recipe of shownRecipes) {
        const name = recipe.name;
        const found = updateFor(name);
        const held = meHeld.has(name) || computerHeld.has(name) || otherHeld.has(name);
        const unavailable = recipe.runs_here === false ? unavailableLine(recipe) : "";
        const from = origins.find((each) => each.name === recipe.source);

        const words = el("div", {},
          el("a", { href: `#/program/${name}` }, el("strong", {}, shown(recipe))),
          el("p", {}, recipe.description || ""));
        if (recipe.about && /^proprietary/i.test(String(recipe.about.license || ""))) {
          words.append(el("p", { class: "warn" }, "Proprietary software"));
        }
        if (unavailable && !held) words.append(el("p", { class: "dim" }, unavailable));

        const where = el("div", { class: "dim hp" });
        where.append(categoryTitle(recipe.about && recipe.about.category));
        if (songsWithRecipes.size > 1 && from) {
          where.append(el("br"), `from ${originShown(from)}`);
        }

        const end = el("span", { class: "end" });
        if (found) {
          end.append(button("Update", { onPress: () => fromRow(name, found.place) }));
        } else if (!held && unavailable) {
          end.append(el("span", { class: "dim" }, "Not available"));
        } else if (!held) {
          const place = installPlace(name);
          if (place) end.append(button("Install", { onPress: () => start("recipe.install", name, place) }));
        } else if (otherHeld.has(name) && !meHeld.has(name) && !computerHeld.has(name)) {
          end.append(el("span", { class: "dim" }, otherRoot ? `In root ${otherRoot}` : "In the other root"));
        } else {
          end.append(el("span", { class: "dim" }, "Installed"));
        }

        listRoot.append(el("div", { class: "r br" },
          el("span", { class: "tile", "aria-hidden": "true" }, shown(recipe).slice(0, 1).toLowerCase()),
          words,
          where,
          el("span", { class: "dim hp" }, recipe.version || ""),
          end));
      }
    };

    const searchBox = el("input", {
      class: "f",
      type: "search",
      "aria-label": "Search software",
      placeholder: "Search by name or by what it does",
      style: "flex: 1 1 300px",
      onInput: (event) => {
        search = event.target.value.trim();
        paint();
      },
    });

    const sourceBox = el("select", {
      class: "f grow",
      "aria-label": "Recipes from",
      onChange: (event) => {
        origin = event.target.value;
        rememberSource(origin);
        paint();
      },
    }, el("option", { value: "" }, "From all sources"));
    for (const each of origins) {
      if (!recipes.some((recipe) => recipe.source === each.name)) continue;
      sourceBox.append(el("option", { value: each.name }, `From ${originShown(each)}`));
    }
    sourceBox.value = origin;

    const kindBox = el("select", {
      class: "f grow",
      "aria-label": "Kind of software",
      onChange: (event) => {
        category = event.target.value;
        paint();
      },
    }, el("option", { value: "" }, "All kinds"));
    const kinds = [];
    for (const recipe of recipes) {
      const id = recipe.about && recipe.about.category;
      if (id && !kinds.includes(id)) kinds.push(id);
    }
    for (const id of kinds) kindBox.append(el("option", { value: id }, categoryTitle(id)));

    paint();

    root.append(el("div", { class: "hd" }, el("div", {}, title, subtitle)));
    root.append(el("div", { class: "row" }, searchBox, sourceBox, kindBox));
    root.append(listRoot);
    return root;
  },

  leave() {},
};
