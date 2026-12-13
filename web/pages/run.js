// The page of every run (#/run/ID,ID). A recipe run is drawn from its events;
// a release (recab.update, release.apply) by the release kit.

import { runs } from "../api.js";
import { backOf, leave, runView } from "../kit/run.js";
import { releaseRun } from "../kit/release.js";
import { setRail } from "../kit/frame.js";

export const page = {
  path: "/run",

  async read(params) {
    if (!params.runs.length) throw new Error("No run was named.");
    return { ids: params.runs, seen: await runs() };
  },

  draw({ ids, seen }) {
    const first = seen.find((run) => run.id === ids[0]);
    setRail(backOf(first && first.op));
    if (first && (first.op === "recab.update" || first.op === "release.apply")) return releaseRun(first.id, first);
    return runView(ids, { records: seen });
  },

  // Going away ends every follow at once, so that a run that finishes now
  // does not write its words on the next page.
  leave,
};
