// The page of every run (#/run/ID,ID). A recipe run is drawn from its events;
// a release (recab.update, release.apply) by the release kit.

import { runs } from "../api.js";
import { runView } from "../kit/run.js";
import { releaseRun } from "../kit/release.js";

function routeParts() {
  const raw = String(location.hash || "").replace(/^#\/?/, "");
  const cut = raw.indexOf("?");
  return (cut < 0 ? raw : raw.slice(0, cut)).split("/").filter(Boolean);
}

function idsFrom(params) {
  const given = (params && (params.ids || params.id || params[0])) || routeParts()[1] || "";
  return String(given).split(",").map((id) => id.trim()).filter(Boolean);
}

async function knownIds() {
  try {
    return await runs();
  } catch (error) {
    return [];
  }
}

export const page = {
  path: "/run",

  async read(params) {
    const ids = idsFrom(params);
    if (!ids.length) throw new Error("No run was named.");
    return { ids, seen: await knownIds() };
  },

  draw(data) {
    const ids = data.ids;
    const first = (data.seen || []).find((run) => run.id === ids[0]) || null;
    const release = first && (first.op === "recab.update" || first.op === "release.apply");

    // The run view shows the result itself; nothing here reads the page again
    // when it ends, or a finished run would replace itself without end.
    const onEnd = () => {};

    if (release) return releaseRun(ids[0], { onEnd });
    return runView(ids, { onEnd });
  },

  leave() {},
};
