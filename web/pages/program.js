// One program: what it is, where it is, what it may use, what comes with it,
// the steps, the recipe itself, and the changes. Install and Update start at
// once; Remove asks first. Nothing here decides anything about software.

import { ask, change } from "../api.js";
import { el } from "../kit/dom.js";
import { panel, facts, button, copyForAgent } from "../kit/panel.js";
import { before } from "../kit/before.js";
import { go, flash } from "../kit/frame.js";
import { bytes } from "../kit/words.js";

const COUNTED = {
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

const categoryTitle = (id) => COUNTED[id] || id || "";
const shown = (recipe) => (recipe && recipe.about && recipe.about.title) || (recipe && recipe.name) || "";

const LIST_FIELDS = ["network", "inputs", "outputs"];

function namesIn(value) {
  if (!value || value === "none") return [];
  return String(value).split(", ").filter(Boolean);
}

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

const refusalText = (error) => String((error && error.text) || error || "").trim().replace(/^Error:\s*/, "");

async function soft(op, args, fallback = null) {
  try {
    return await ask(op, args);
  } catch (error) {
    return fallback;
  }
}

function routeParts() {
  const raw = String(location.hash || "").replace(/^#\/?/, "");
  const cut = raw.indexOf("?");
  return (cut < 0 ? raw : raw.slice(0, cut)).split("/").filter(Boolean);
}

function pageName(params) {
  const given = (params && (params.name || params[0])) || routeParts()[1];
  return given ? decodeURIComponent(String(given)) : "";
}

const counted = (n, one, many) => `${n} ${n === 1 ? one : many}`;

function longDate(seconds) {
  if (!seconds) return "";
  return new Date(seconds * 1000).toLocaleDateString(undefined, {
    day: "numeric",
    month: "long",
    year: "numeric",
  });
}

function hostOf(address) {
  const match = String(address || "").match(/^(?:[a-z][a-z0-9+.-]*:\/\/)?(?:[^@/]+@)?([^/:?#]+)/i);
  return match ? match[1] : String(address || "");
}

function endpointText(endpoint) {
  const text = String(endpoint || "");
  const colon = text.lastIndexOf(":");
  if (colon < 0) return text;
  return `${text.slice(0, colon)} (port ${text.slice(colon + 1)})`;
}

function endpointsText(endpoints) {
  return (endpoints || []).map(endpointText).join(", ");
}

function pinWords(source) {
  if (source.commit) return `pinned to commit ${String(source.commit).slice(0, 10)}`;
  if (source.checksum_from === "publisher") return "checked against the checksum the project publishes";
  if (source.checksum_from === "signature") return "checked against the project's signature";
  return "checked against a checksum the recipe's author took at first download";
}

// The upstream answers the person asked for: kept across reads, as in the app.
const upstreamAnswers = new Map();

export const page = {
  path: "/program",

  async read(params) {
    const name = pageName(params);
    if (!name) throw new Error("No program was named.");
    const listAnswer = await ask("recipe.list", {});
    const [me, everyone, updatesMe, updatesEveryone, state] = await Promise.all([
      ask("recipe.installed", { place: "me" }),
      ask("recipe.installed", { place: "everyone" }),
      soft("recipe.updates", { place: "me" }),
      soft("recipe.updates", { place: "everyone" }),
      soft("recipe.state", { name }),
    ]);
    return { name, list: listAnswer, me, everyone, updatesMe, updatesEveryone, state };
  },

  draw(data, params) {
    const name = data.name || pageName(params);
    const recipe = (data.list.recipes || []).find((each) => each.name === name) || null;
    const origins = data.list.sources || [];

    const manyRoots = Boolean(data.everyone && data.everyone.booted);
    const bootedRoot = manyRoots ? String(data.everyone.booted.root || "") : "";
    const otherRoot = manyRoots ? String((data.everyone.other && data.everyone.other.root) || "") : "";
    const runningWords = bootedRoot ? `the running root (${bootedRoot})` : "the running root";
    const otherWords = otherRoot ? `the other root (${otherRoot})` : "the other root";
    const rootName = otherRoot || "B";

    const isReserved = (item) => item.name === "system-effects" || item.name === "previous-kernel";
    const findIn = (packages) => (packages || []).find((item) => item.name === name && !isReserved(item));
    const meItem = findIn(data.me.packages);
    const systemItems = manyRoots ? data.everyone.booted.packages || [] : data.everyone.packages || [];
    const computerItem = findIn(systemItems);
    const otherItem = manyRoots ? findIn(data.everyone.other && data.everyone.other.packages) : null;
    const held = [];
    if (meItem) held.push({ place: "me", item: meItem });
    if (computerItem) held.push({ place: manyRoots ? "booted" : "computer", item: computerItem });
    if (otherItem) held.push({ place: "other", item: otherItem });

    const meUpdates = data.updatesMe && Array.isArray(data.updatesMe.updates) ? data.updatesMe.updates : null;
    // As the Recipe app's `readSystemUpdates` does: a mark is kept only for
    // software the booted root lists, and it belongs to that root's item. The
    // `--system update` writes into the other root, but the running root is
    // what the person sees and updates.
    const bootedNames = new Set(systemItems.filter((item) => !item.release).map((item) => item.name));
    const systemUpdates = data.updatesEveryone && Array.isArray(data.updatesEveryone.updates)
      ? data.updatesEveryone.updates.filter((update) => bootedNames.has(update.name))
      : null;
    const meUpdate = (meUpdates && meUpdates.find((update) => update.name === name))
      || (meItem && meItem.update) || null;
    const systemUpdate = systemUpdates ? systemUpdates.find((update) => update.name === name) || null : null;
    const systemPlace = manyRoots ? "other" : "computer";

    const updateOf = (place) => {
      if (place === "me") return meUpdate;
      if (place === "booted") return computerItem ? systemUpdate : null;
      if (place === "computer" && !manyRoots) return computerItem ? systemUpdate : null;
      return null;
    };

    const originOf = (source) => origins.find((each) => each.name === source) || null;
    const originShown = (origin) => {
      if (!origin) return "";
      if (origin.title) return origin.title;
      if (origin.name === "local") return "your own recipes";
      if (origin.name === "image") return "the recipes shipped with the system";
      return origin.name;
    };

    const qualified = () => (recipe && recipe.source ? `${recipe.source}:${name}` : name);

    // Software of the system itself: never "for me".
    const libraryNeededBySystem = (wanted, seen = new Set()) => {
      if (seen.has(wanted)) return false;
      seen.add(wanted);
      for (const each of data.list.recipes || []) {
        if (!each.about || each.about.kind !== "system") continue;
        if ((each.deps || []).includes(wanted)) return true;
      }
      for (const each of data.list.recipes || []) {
        if (!each.about || each.about.kind !== "library") continue;
        if ((each.deps || []).includes(wanted) && libraryNeededBySystem(each.name, seen)) return true;
      }
      return false;
    };
    const systemOnly = (each) => {
      if (!each || !each.about) return false;
      if (each.about.kind === "system") return true;
      return each.about.kind === "library" && libraryNeededBySystem(each.name);
    };
    const onlySystem = systemOnly(recipe);

    const freePlaces = () => {
      const free = [];
      if (!meItem && !onlySystem) free.push("me");
      if (!computerItem && !otherItem) free.push("everyone");
      return free;
    };

    const groupItems = (place) => {
      if (place === "me") return data.me.packages || [];
      if (place === "other") return manyRoots ? (data.everyone.other && data.everyone.other.packages) || [] : [];
      return systemItems;
    };
    const neededBy = (place) => groupItems(place)
      .filter((item) => item.name !== name && !item.release && Array.isArray(item.dependencies) && item.dependencies.includes(name))
      .map((item) => shown((data.list.recipes || []).find((each) => each.name === item.name)) || item.name)
      .sort();

    const sameAsBefore = "What it may use is the same as before: the update asks for nothing new.";
    // The person's own store, as `recipe state NAME --json` says it. Its
    // `on_disk` is the only place a download with nothing installed shows up.
    const personState = data.state || {};
    const changesWords = (update) => {
      if (!update || !Array.isArray(update.changes)) return "";
      if (!update.changes.length) return sameAsBefore;
      const parts = [];
      for (const change of update.changes) {
        const title = changeTitle(change);
        parts.push(`${title}: ${changeWords(change)}`);
      }
      return `What it may use changes: ${parts.join(" ")}`;
    };

    // What the person pressed on this drawing of the page.
    let chosenPlace = null;
    // The keep option: sent only for one's own store, and only once touched.
    let keepChoice = null;
    let openSteps = false;
    let asking = null;
    let code = null;
    let codeProblem = "";

    const keepArg = (place) => (place === "me" && keepChoice !== null ? keepChoice : undefined);

    const start = async (op, args) => {
      try {
        const answer = await change(op, args);
        if (answer && answer.run) go(`/run/${answer.run}`);
      } catch (error) {
        flash(refusalText(error));
      }
    };

    const runInstall = (place) => start("recipe.install", { place, name, keep: keepArg(place) });
    const runUpdate = (place) => start("recipe.update", { place, names: [name], keep: keepArg(place) });
    const runStep = (thePlace, step) => {
      if (step === "download") start("recipe.download", { name });
      else if (step === "build") start("recipe.build", { name, keep: keepArg(thePlace) });
      else start("recipe.install", { place: thePlace, name, keep: keepArg(thePlace) });
    };
    const runCleanup = (what) => start("recipe.cleanup", what ? { name, what } : { name });
    const runRemoveOnly = (place) => start("recipe.remove", { place: place === "me" ? "me" : "everyone", name, only_program: true });

    const checkUpstream = async () => {
      try {
        const answer = await ask("recipe.upstream", { names: [name] });
        upstreamAnswers.set(name, (answer && answer.upstream) || []);
        show();
      } catch (error) {
        flash(refusalText(error));
      }
    };

    const readRecipe = async () => {
      try {
        code = await ask("recipe.read", { name });
        codeProblem = "";
      } catch (error) {
        code = null;
        codeProblem = refusalText(error);
      }
      show();
    };

    const removeCommand = (place, onlyProgram) =>
      `${place === "me" ? "recipe" : "sudo recipe --system"} remove ${qualified()} --machine-events${onlyProgram ? " --keep" : ""} --stop-on-stdin-close`;

    const lastDesktop = (place) => {
      const mine = groupItems(place).find((item) => item.name === name);
      if (!mine || !mine.sessions) return "";
      if (groupItems(place).some((item) => item.name !== name && item.sessions > 0)) return "";
      const where = manyRoots ? `the other root (${otherRoot})` : "this computer";
      return `This is the last desktop in ${where}. After it is removed the computer starts to a text login. A desktop can be installed again with Recipe from there: recipe --system install ${name}, with the name of the desktop.`;
    };

    const removeHappens = (place) => {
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
      const desktop = lastDesktop(place);
      if (desktop) parts.push(desktop);
      return parts.join(" ");
    };

    const placeLabel = (place) => {
      if (place === "me") return "For me";
      if (place === "other") return `In the other root (${otherRoot})`;
      if (manyRoots) return `For everyone, in ${runningWords}`;
      return "For everyone";
    };

    const placeSentence = (place) => {
      const password = "Asks for the administrator password, unless administrator access is already on.";
      if (place === "me") return "For me: into your own folder. It works at once, for you only. No password.";
      if (onlySystem) {
        return manyRoots
          ? `It becomes part of the system, so it is written into ${otherWords} and is active when root ${rootName} is started. The running root is not touched. ${password}`
          : `It becomes part of the system, so it is written into this computer's root and is active at once; programs that are already running may need a restart. ${password}`;
      }
      return manyRoots
        ? `For everyone: written into ${otherWords}, not into the running root. It becomes active, for everyone, when root ${rootName} is started. The running root is not touched. ${password}`
        : `For everyone: written into this computer's system. It is active at once; programs that are already running may need a restart. ${password}`;
    };

    const render = () => {
      if (asking) {
        const placeArg = asking.place === "me" ? "me" : "everyone";
        return el("div", { style: "display:flex;flex-direction:column;gap:14px;min-width:0" },
          before({
            title: `Remove ${shown(recipe) || name}${asking.version ? ` ${asking.version}` : ""}?`,
            lead: "Nothing has started. This is what will happen if you go on.",
            happens: removeHappens(asking.place),
            command: removeCommand(asking.place, false),
            go: `Remove ${shown(recipe) || name}`,
            onGo: async () => {
              try {
                const answer = await change("recipe.remove", { place: placeArg, name });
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
      }
      return renderPage();
    };

    const stack = (...children) => el("div", { style: "display:flex;flex-direction:column;gap:14px;min-width:0" }, ...children);

    const whereItIs = () => {
      const body = panel("Where it is", {});
      const rows = [];
      for (const place of ["me", "computer", "other"]) {
        if (place === "other" && !otherItem) continue;
        if (place === "me" && !meItem && onlySystem) continue;
        const item = place === "me" ? meItem : place === "computer" ? computerItem : otherItem;
        const at = place === "computer" && manyRoots ? "booted" : place;
        const label = place === "computer" ? (manyRoots ? `For everyone, in ${runningWords}` : "For everyone") : placeLabel(place);
        let value;
        if (!item) {
          value = "Not installed";
        } else {
          const parts = [`Version ${item.version}`];
          if (item.installed_on) parts.push(`installed on ${longDate(item.installed_on)}`);
          if (item.size_bytes) parts.push(bytes(item.size_bytes));
          if (place === "other") parts.push(`active when root ${rootName} is started`);
          value = parts.join(" · ");
          const sentences = [];
          if (place !== "me") {
            const needed = neededBy(at);
            if (needed.length) sentences.push(`Needed by: ${needed.join(", ")}.`);
          }
          const update = updateOf(at);
          if (update) sentences.push(`${update.to} is ready.`);
          if (sentences.length) value += `. ${sentences.join(" ")}`;
        }
        rows.push([label, value]);
      }
      body.append(facts(rows));
      return body;
    };

    const whatItMayUse = () => {
      const needs = (recipe && recipe.needs) || {};
      const body = panel("What it may use", {},
        el("p", { class: "dim" }, "What the recipe allows while it runs. The sandbox refuses anything else."));
      const rows = [];
      rows.push(["Network", needs.network && needs.network.length ? `${endpointsText(needs.network)}. Nothing else.` : "none"]);
      if (needs.network_max_bytes) rows.push(["Download", `up to ${bytes(needs.network_max_bytes)}`]);
      if (needs.memory_mib) rows.push(["Memory", `up to ${bytes(needs.memory_mib * 1048576)}`]);
      rows.push(["Disk", needs.storage_max_bytes ? `up to ${bytes(needs.storage_max_bytes)} while it builds` : "the standard limit"]);
      if (needs.timeout_secs) rows.push(["Time", `up to ${timeWords(needs.timeout_secs)}`]);
      rows.push(["Your files", "none while it is built"]);
      body.append(facts(rows));
      return body;
    };

    const whatComesWithIt = () => {
      const about = (recipe && recipe.about) || {};
      const body = panel("What comes with it", {});
      const rows = [];
      const adds = addsWords();
      rows.push(["It adds", adds || "its files only"]);
      if (about.after_install === "restart") rows.push(["Afterwards", "The computer must be restarted."]);
      else if (about.after_install === "log-in-again") rows.push(["Afterwards", "You must log in again."]);
      if ((recipe && recipe.deps || []).length) {
        rows.push(["Needs", `${shownNames(recipe.deps)}, installed with it`]);
      }
      const buildOnly = (recipe && recipe.build_deps || []).filter((each) => !(recipe.deps || []).includes(each));
      if (buildOnly.length) rows.push(["To build it", shownNames(buildOnly)]);
      if ((about.keeps || []).length) {
        rows.push(["It keeps", `its settings in ${about.keeps.join(", ")}. They stay when it is removed.`]);
      }
      if (about.license) {
        const proprietary = /^proprietary/i.test(String(about.license));
        rows.push(["Licence", proprietary ? `${about.license} (proprietary, not free software)` : about.license]);
      }
      if (about.homepage) {
        rows.push(["Home page", el("a", { class: "l", href: about.homepage }, hostOf(about.homepage))]);
      }
      if (!recipe || (!about.details && !about.homepage && !about.license)) {
        rows.push(["About", "This recipe says nothing about itself yet."]);
      }
      body.append(facts(rows));
      return body;
    };

    const shownNames = (names) => (names || [])
      .map((each) => {
        const found = (data.list.recipes || []).find((item) => item.name === each);
        return found ? shown(found) : each;
      })
      .join(", ");

    const addsWords = () => {
      const about = (recipe && recipe.about) || {};
      const adds = about.adds || {};
      const parts = [];
      if ((adds.menu || []).length) parts.push(`the menu entry ${adds.menu.join(", ")}`);
      if ((adds.programs || []).length === 1) parts.push(`the program ${adds.programs[0]}`);
      else if ((adds.programs || []).length > 1) parts.push(`the programs ${adds.programs.join(", ")}`);
      return parts.join(" and ");
    };

    const fetchSentence = () => {
      const sources = Object.entries((recipe && recipe.sources) || {});
      if (!sources.length) {
        return (recipe && recipe.needs && (recipe.needs.network || []).length)
          ? "Fetches over the network, from the hosts listed beside this and no others."
          : "Nothing is fetched from the network.";
      }
      const parts = sources.map(([, source]) => `from ${hostOf(source.git || source.url)}, ${pinWords(source)}`);
      return `Gets the source ${parts.join("; and ")}.`;
    };

    const buildSentence = () => {
      if (!(recipe && (recipe.steps || []).includes("build"))) return "The recipe has no build step.";
      let sentence = "Runs the recipe's build step on this computer, inside the sandbox. It sees none of your files.";
      const only = (recipe.build_deps || []).filter((each) => !(recipe.deps || []).includes(each));
      if (only.length) sentence += ` Builds first: ${shownNames(only)}.`;
      return sentence;
    };

    const onDisk = () => {
      const disk = (meItem && meItem.on_disk) || personState.on_disk || {};
      return Number(disk.downloads || 0) + Number(disk.build || 0) + Number(disk.unfinished || 0);
    };

    const diskParts = () => {
      const disk = (meItem && meItem.on_disk) || personState.on_disk || {};
      const parts = [];
      if (disk.downloads) parts.push(`downloads ${bytes(disk.downloads)}`);
      if (disk.build) parts.push(`build ${bytes(disk.build)}`);
      if (disk.unfinished) parts.push(`unfinished run ${bytes(disk.unfinished)}`);
      return parts;
    };

    const statePanel = () => {
      const body = panel("State", {});
      const version = recipe ? recipe.installed_version : null;
      let now;
      const storeState = personState.state; // "none", "downloaded", "built" or "installed" in the person's store
      if (held.length === 1) {
        now = `Installed, version ${held[0].item.version}.`;
      } else if (held.length > 1) {
        now = `Installed in ${held.length} places: ${held.map((each) => `${placeLabel(each.place).toLowerCase()} ${each.item.version}`).join(", ")}.`;
      } else if (storeState === "downloaded") {
        now = "Downloaded. Not built or installed.";
      } else if (storeState === "built") {
        now = "Built. Not installed.";
      } else if (storeState === "installed" || recipe.state === "installed") {
        const found = version || personState.installed_version;
        now = found ? `Installed, version ${found}.` : "Installed.";
      } else {
        now = onDisk() > 0
          ? "Nothing is installed. Part of its downloads or an unfinished run is here."
          : "Nothing of it is here.";
      }
      body.append(el("p", {}, now));
      const parts = diskParts();
      if (parts.length) body.append(el("p", { class: "dim" }, `On disk beside the installed files: ${parts.join(", ")}.`));
      for (const each of held) {
        const update = updateOf(each.place);
        if (!update) continue;
        const what = update.reason === "recipe"
          ? `the recipe has changed for the installed version ${each.item.version}`
          : `the recipe installs ${update.to}, the installed version is ${each.item.version}`;
        let words = `Update: ${what}.`;
        if (each.place === "booted") {
          words += ` The change is written into ${otherWords}, not into ${runningWords}, and is active when root ${rootName} is started.`;
        } else if (each.place === "computer") {
          words += ` The change is written into this computer's system and is active at once.`;
        }
        body.append(el("p", {}, el("strong", {}, words)));
      }
      if (meItem && (meItem.hidden || []).length) {
        body.append(el("p", { class: "warn" },
          `Its commands come before ${meItem.hidden.map((each) => each.hidden).join(", ")} on your PATH. Run the full path for the system one.`));
      }
      for (const each of held) {
        if (each.place === "me" || each.item.release) continue;
        const needed = neededBy(each.place === "booted" ? (manyRoots ? "booted" : "computer") : each.place);
        if (needed.length) {
          body.append(el("p", { class: "dim" },
            `Needed by ${needed.join(", ")}, so it cannot be removed while they are installed. Remove those first.`));
        }
      }

      // "Newer upstream" is its own mark, never mixed with "Update".
      const answers = upstreamAnswers.get(name);
      const upstream = answers ? answers.find((item) => item.name === name) : null;
      if (upstream && upstream.error) {
        body.append(el("p", { class: "dim" }, `Upstream could not be asked about this one: ${upstream.error}`));
      } else if (upstream && upstream.newer) {
        const recipeVersion = upstream.recipe_version || (recipe && recipe.version) || "";
        body.append(el("p", { class: "warn" },
          el("strong", {}, `Newer upstream: upstream has ${upstream.latest}, this recipe installs ${recipeVersion}`)));
        body.append(el("p", { class: "dim" },
          "Nothing to press here. Recipe never changes a recipe: the recipe has to be updated by hand, or by your own agent in your own window."));
        const issue = `The recipe for ${name} installs ${recipeVersion}, but upstream has ${upstream.latest}.`;
        const issueFacts = [
          `The recipe installs version ${recipeVersion}.`,
          `Upstream has version ${upstream.latest}.`,
        ];
        if (held.length) issueFacts.push(`Installed here: ${held[0].item.version}.`);
        if (upstream.how) issueFacts.push(`How Recipe asked upstream: ${upstream.how}.`);
        if (recipe && recipe.path) issueFacts.push(`The recipe file: ${recipe.path}`);
        issueFacts.push("Recipe pins one version and its checksum; changing the version means changing the pin and the checksum.");
        const text = `The issue:\n${issue}\n\nThe facts:\n- ${issueFacts.join("\n- ")}\n`;
        body.append(el("div", { class: "row" }, copyForAgent(() => text)));
      }

      const declared = Boolean(recipe && recipe.upstream);
      if (declared) {
        const row = el("div", { class: "row" },
          button("Check for updates", {
            onPress: checkUpstream,
          }));
        if (upstream && !upstream.error && !upstream.newer) {
          const version = upstream.recipe_version || (recipe && recipe.version) || "";
          row.append(el("span", { class: "dim" }, `Upstream has nothing newer than ${version}.`));
        }
        body.append(row);
      } else {
        body.append(el("p", { class: "dim" }, "This recipe does not say where its newest version is, so Recipe cannot look for one."));
      }
      return body;
    };

    const recipePanel = () => {
      const origin = originOf(recipe && recipe.source);
      const baseName = recipe && recipe.path ? String(recipe.path).split("/").pop() : "";
      const head = el("div", { class: "row" },
        el("h2", {}, "The recipe"),
        baseName ? el("span", { class: "m" }, baseName) : "",
        origin ? el("span", { class: "dim" }, `from ${originShown(origin)}`) : "",
        el("span", { class: "sp" }),
        button("Read it", { onPress: readRecipe }));
      return el("section", { class: "panel" }, head,
        el("div", { class: "row" },
          el("button", { class: "l", type: "button", onPress: () => { openSteps = !openSteps; show(); } },
            openSteps ? "One step at a time ‹" : "One step at a time ›")));
    };

    const stepRow = (title, sentence, buttons) => el("div", { class: "row", style: "justify-content:space-between;align-items:flex-start" },
      el("div", {}, el("strong", {}, title), el("small", { class: "dim" }, sentence)),
      el("div", { class: "row" }, ...buttons));

    const stepsPanel = () => {
      const disk = (meItem && meItem.on_disk) || personState.on_disk || {};
      const rawPlace = held.length ? held[0].place : freePlaces()[0] || "everyone";
      const stepPlace = rawPlace === "me" ? "me" : "everyone";
      const rows = [];
      const notes = (recipe && recipe.about && recipe.about.steps) || {};
      const note = (step) => (notes[step] ? ` The author's note: ${notes[step]}` : "");
      if ((recipe.steps || []).includes("download")) {
        rows.push(stepRow("Download",
          `${fetchSentence()} Holds ${bytes(disk.downloads || 0)} on disk.${note("download")}`,
          [button("Download", { onPress: () => runStep(stepPlace, "download") }),
           button("Remove the download", { off: !disk.downloads, onPress: () => runCleanup("downloads") })]));
      }
      if ((recipe.steps || []).includes("build")) {
        const heldBuild = Number(disk.build || 0) + Number(disk.unfinished || 0);
        rows.push(stepRow("Build",
          `${buildSentence()} Holds ${bytes(heldBuild)} on disk.${note("build")}`,
          [button("Build", { onPress: () => runStep(stepPlace, "build") }),
           button("Remove the build", { off: !heldBuild, onPress: () => runCleanup("build") })]));
      }
      const installSteps = addsWords();
      const installSentence = `${installSteps ? `Adds ${installSteps}.` : "Puts its files in place."}${(recipe.about && recipe.about.after_install === "restart") ? " The computer must be restarted afterwards." : (recipe.about && recipe.about.after_install === "log-in-again") ? " You must log in again afterwards." : ""}`;
      const removable = held.length && !held[0].item.release && (held[0].place === "me" || !neededBy(systemPlace).length);
      rows.push(stepRow("Install",
        `${installSentence}${held.length ? ` Holds ${bytes(held[0].item.size_bytes || 0)} on disk.` : ""}${note("install")}`,
        [button("Install", { onPress: () => runStep(stepPlace, "install") }),
         button("Remove only the program", { off: !removable, onPress: () => runRemoveOnly(held[0].place) })]));
      rows.push(stepRow("Clean up",
        `Deletes its downloads and build material. The installed program stays. Holds ${bytes(onDisk())} on disk.`,
        [button("Clean up", { off: onDisk() === 0, onPress: () => runCleanup("") })]));

      const body = panel("One step at a time", {});
      body.append(el("p", { class: "dim" }, "Download, Build and Clean up work in your own store: Recipe does not yet do these steps for everyone from here."));
      for (const row of rows) body.append(row);
      const box = el("input", {
        type: "checkbox",
        onChange: (event) => {
          keepChoice = event.target.checked;
        },
      });
      box.checked = keepChoice === null ? Boolean(recipe.keep) : keepChoice;
      body.append(el("label", { class: "row" }, box, "Keep downloads and build after installing"));
      body.append(el("p", { class: "dim" }, "Off: an install deletes them when it is done. On: they stay, and Storage lists them as kept."));
      return body;
    };

    const codePanel = () => {
      if (code === null && !codeProblem) return null;
      const origin = originOf(recipe && recipe.source);
      return panel("The recipe", {},
        codeProblem ? el("p", {}, codeProblem) : "",
        el("p", { class: "dim" }, origin ? `From ${originShown(origin)}. ` : "",
          "This is the file Recipe runs for it. You can read it here; it cannot be changed from this window."),
        el("pre", { class: "code", tabindex: "0", "aria-label": "The recipe" }, code || ""),
        el("div", { class: "row" }, button("Close", { onPress: () => { code = null; codeProblem = ""; show(); } })));
    };

    const header = () => {
      const origin = originOf(recipe.source);
      const line = [`Version ${recipe.version} in the recipe`];
      if (recipe.about && recipe.about.category) line.push(categoryTitle(recipe.about.category));
      if (origin) line.push(`from ${originShown(origin)}`);
      const prose = el("div", { style: "flex: 1 1 360px" },
        el("h1", {}, shown(recipe)),
        el("p", {}, recipe.description || ""),
        el("p", { class: "dim" }, line.join(" · ")));
      if (recipe.about && /^proprietary/i.test(String(recipe.about.license || ""))) {
        prose.append(el("p", { class: "warn" }, `Proprietary software. Its licence: ${recipe.about.license}.`));
      }
      if (recipe.runs_here === false) {
        prose.append(el("p", {}, `Not available on this system. ${unavailableLine(recipe)}`));
      }

      const free = freePlaces();
      const available = recipe.runs_here !== false;
      const actions = el("div", { class: "row" });

      let chosen = chosenPlace;
      if (!chosen || !free.includes(chosen)) chosen = free[0] || null;
      chosenPlace = chosen;

      for (const each of held) {
        if (each.item.release) continue;
        const update = updateOf(each.place);
        if (!update) continue;
        const where = each.place === "me" ? "for me" : each.place === "other" ? "in the other root" : "for everyone";
        const label = held.length > 1 || each.place !== "me" ? `Update ${where}` : "Update";
        actions.append(button(label, { main: true, onPress: () => runUpdate(each.place === "me" ? "me" : "everyone") }));
      }

      if (available && free.length) {
        if (free.length > 1) {
          const select = el("select", {
            class: "f",
            "aria-label": "Where Install puts it",
            onChange: (event) => {
              chosenPlace = event.target.value;
              show();
            },
          });
          for (const place of free) {
            select.append(el("option", { value: place }, place === "me" ? "For me" : "For everyone"));
          }
          select.value = chosen;
          actions.append(select);
        }
        actions.append(button(held.length && free.length === 1 ? `Install ${free[0] === "me" ? "for me" : "for everyone"}` : "Install", { main: true, onPress: () => runInstall(chosen) }));
      }

      for (const each of held) {
        if (each.item.release) continue;
        const blockers = each.place === "me" ? [] : neededBy(manyRoots ? "other" : "computer");
        if (blockers.length) continue;
        const where = each.place === "me" ? "for me" : each.place === "other" ? "in the other root" : "for everyone";
        actions.append(button(`Remove${held.length > 1 ? ` ${where}` : "…"}`, {
          onPress: () => {
            asking = { place: each.place, version: each.item.version };
            show();
          },
        }));
      }
      if (!held.length && recipe.state && recipe.state !== "none") {
        actions.append(button("Remove", { onPress: () => runCleanup("") }));
      }

      let note = free.length && available ? "Install starts at once" : "Update starts at once";
      if (!available && !held.length) note = "Not available on this system";
      else if (held.length && !held.some((each) => updateOf(each.place))) note = "Installed";

      const column = el("div", { class: "col", style: "width:auto;align-items:flex-end" },
        actions,
        el("span", { class: "dim" }, note));

      return el("div", { class: "hd", style: "align-items:flex-start;gap:16px" },
        el("span", { class: "tile big", "aria-hidden": "true" }, shown(recipe).slice(0, 1).toLowerCase()),
        prose,
        column);
    };

    const renderPage = () => {
      if (!recipe) return receipt();

      const root = stack();
      root.append(el("a", { class: "back", href: "#/browse" }, "‹ All software"));
      root.append(header());

      const free = freePlaces();
      if (free.length && recipe.runs_here !== false && chosenPlace) {
        root.append(el("p", { class: "dim" }, placeSentence(chosenPlace)));
      }

      for (const each of held) {
        const update = updateOf(each.place);
        if (!update || !Array.isArray(update.changes)) continue;
        const words = changesWords(update);
        root.append(el("p", { class: words === sameAsBefore ? "dim" : "warn" }, words));
      }

      if (recipe.about && recipe.about.details) root.append(el("p", {}, recipe.about.details));

      root.append(statePanel());
      root.append(whereItIs());
      root.append(el("div", { class: "wide" }, whatItMayUse(), whatComesWithIt()));
      root.append(recipePanel());
      if (openSteps) root.append(stepsPanel());
      const shownCode = codePanel();
      if (shownCode) root.append(shownCode);
      return root;
    };

    // Installed software outlives its recipe: what its receipt says, and Remove.
    const receipt = () => {
      const root = stack();
      root.append(el("a", { class: "back", href: "#/installed" }, "‹ Installed"));
      root.append(el("div", { class: "hd", style: "align-items:flex-start;gap:16px" },
        el("span", { class: "tile big", "aria-hidden": "true" }, name.slice(0, 1).toLowerCase()),
        el("div", { style: "flex:1 1 360px" },
          el("h1", {}, name),
          el("p", {}, "Its recipe is gone: no recipe for it is in the collection or in the sources any more. This page says what its receipt says."),
          el("p", { class: "dim" }, held.length ? `Version ${held[0].item.version}` : ""))));
      root.append(whereItIs());

      for (const each of held) {
        if (each.item.release) continue;
        const body = panel(held.length > 1 ? `What its receipt says (${placeLabel(each.place).toLowerCase()})` : "What its receipt says", {});
        const rows = [["Name", each.item.name], ["Version", each.item.version]];
        if (each.item.installed_on) rows.push(["Installed on", longDate(each.item.installed_on)]);
        if (each.item.size_bytes) rows.push(["Size", bytes(each.item.size_bytes)]);
        rows.push(["It came from", each.item.source
          ? `The source ${originShown(originOf(each.item.source)) || each.item.source}${each.item.commit ? `, at commit ${each.item.commit}` : ""}`
          : "The receipt names no source: Recipe records one only for a recipe fetched from a remote source."]);
        if (each.item.recipe) rows.push(["Its recipe file", each.item.recipe]);
        body.append(facts(rows));
        root.append(body);
      }

      const actions = el("div", { class: "row" });
      for (const each of held) {
        if (each.item.release) continue;
        actions.append(button("Remove…", {
          onPress: () => {
            asking = { place: each.place, version: each.item.version };
            show();
          },
        }));
      }
      root.append(panel("Remove", {}, el("p", { class: "dim" }, "The program is removed; its recipe is not needed for that."), actions));
      return root;
    };

    const unavailableLine = (each) => {
      let why = String(each.not_runnable_reason || "");
      const anyway = why.indexOf(" To install it anyway:");
      if (anyway >= 0) why = why.slice(0, anyway);
      return why.split("\n")[0].trim();
    };

    // One element holds the page: drawing it again keeps the handlers working.
    const host = el("div", { style: "display:flex;flex-direction:column;gap:14px;min-width:0" });
    const show = () => {
      host.replaceChildren(render());
    };
    show();
    return host;
  },

  leave() {},
};

function timeWords(seconds) {
  const count = Number(seconds) || 0;
  if (count >= 120) {
    const minutes = Math.floor(count / 60);
    return `${minutes} ${minutes === 1 ? "minute" : "minutes"}`;
  }
  return `${count} ${count === 1 ? "second" : "seconds"}`;
}

function changeTitle(change) {
  const titles = {
    network: "Network",
    network_max_bytes: "Download",
    inputs: "Reads",
    outputs: "Writes",
    memory_mib: "Memory",
    storage_max_objects: "Files while it runs",
    storage_max_bytes: "Disk while it runs",
    timeout_secs: "Time",
  };
  return titles[change.field] || change.field;
}

function changeWords(change) {
  if (!LIST_FIELDS.includes(change.field)) {
    const how = change.kind === "raised" ? "more than before" : change.kind === "lowered" ? "less than before" : "changed";
    return `${amount(change.before)} → ${amount(change.after)} (${how})`;
  }
  const network = change.field === "network";
  const format = (names) => (network ? endpointsText(names) : names.join(", "));
  const before = namesIn(change.before);
  const after = namesIn(change.after);
  const parts = [];
  const added = after.filter((each) => !before.includes(each));
  const removed = before.filter((each) => !after.includes(each));
  const stays = before.filter((each) => after.includes(each));
  if (added.length) parts.push(`New: ${format(added)}.`);
  if (removed.length) parts.push(`No longer: ${format(removed)}.`);
  if (stays.length) parts.push(`As before: ${format(stays)}.`);
  return parts.join(" ");
}

function amount(value) {
  const text = String(value || "");
  const space = text.indexOf(" ");
  const number = Number(text.slice(0, space));
  const unit = text.slice(space + 1);
  if (space < 0 || !Number.isFinite(number)) return text;
  if (unit === "bytes") return bytes(number);
  if (unit === "MiB") return bytes(number * 1048576);
  if (unit === "s") return timeWords(number);
  if (unit === "objects") return counted(number, "file", "files");
  return text;
}
