// Any run, drawn from its events: plan, progress, Stop, output and result.
// The events are the ones of tools/gui/kit/run.h and run.cpp: `recipe`'s
// machine events, and recab's and recupdate's `step`/`progress`/`done`.

import { el } from "./dom.js";
import { button, copyForAgent, facts, panel, problem } from "./panel.js";
import { percentOf, plan, sequence, stepWords } from "./steps.js";
import { setStatus } from "./frame.js";
import * as api from "../api.js";

const CANONICAL = ["download", "build", "install", "cleanup"];
const ANSI = /\u001b\[[0-9;]*[A-Za-z]/g;
const MAX_LINES = 4000;
const MAX_COPY = 2000;

const STATE_OF = {
  running: "run",
  done: "done",
  already: "done",
  none: "skip",
  skipped: "skip",
  failed: "fail",
};

// runView("r-…", {onEnd}) or runView("r-a,r-b", {onEnd}): one block per run,
// on one page. onEnd gets each run's end as it comes.
export function runView(ids, { onEnd } = {}) {
  const list = (Array.isArray(ids) ? ids : String(ids ?? "").split(","))
    .map((id) => String(id).trim())
    .filter(Boolean);
  const page = document.createDocumentFragment();
  if (!list.length) {
    page.append(panel("There is no run to show", { tone: "wrong" }, el("p", {}, "Start a change, or open one from the page it belongs to.")));
    return page;
  }
  for (const id of list) page.append(drawRun(id, { onEnd, several: list.length > 1 }));
  return page;
}

function letter(text) {
  const first = String(text || "?").trim().charAt(0);
  return first ? first.toUpperCase() : "?";
}

function wordsOf(value) {
  if (value === null || value === undefined) return "";
  if (typeof value === "string") return value;
  if (typeof value === "number" || typeof value === "boolean") return String(value);
  if (typeof value === "object") {
    return value.text || value.reason || value.error || value.message || "";
  }
  return String(value);
}

function drawRun(id, { onEnd, several }) {
  const block = el("section", { class: "runblock" });
  const record = { value: null };
  const state = {
    programs: [],
    sequence: [],
    progress: null,
    note: "",
    lines: [],
    failure: null,
    end: null,
    stopAsked: false,
    stopProblem: "",
    stoppable: true,
    stopPart: "",
    stopSeconds: 0,
    done: false,
    version: "",
    restart: false,
    upToDate: false,
    planned: false,
  };

  const tile = el("span", { class: "tile", "aria-hidden": "true" }, "…");
  const heading = el(several ? "h2" : "h1", {}, "A change");
  const command = el("p", { class: "m dim" });
  command.hidden = true;

  const stopButton = button("Stop");
  const stopNote = el("span", { class: "dim" });
  const stopBox = el("div", { class: "col", style: "width:auto;align-items:flex-end" }, stopButton, stopNote);
  stopBox.hidden = true;

  const head = el(
    "div",
    { class: "row", style: "gap:16px" },
    tile,
    el("div", { style: "flex:1 1 300px;min-width:0" }, heading, command),
    stopBox,
  );
  block.append(head);

  const planBox = el("div");
  planBox.hidden = true;
  const stepsBox = el("div", { class: "steps" });
  stepsBox.hidden = true;
  const barEl = el("div", { class: "bar", role: "img", "aria-label": "Progress: 0%" }, el("i", { style: "width:0%" }));
  barEl.hidden = true;
  const note = el("p", { class: "dim" });
  note.hidden = true;
  const progressPanel = panel(null, {}, planBox, stepsBox, barEl, note);
  // The result comes first, as Failed.html has it: a finished run says how it
  // went before it shows the lines that led there.
  const result = el("div", { class: "result" });
  block.append(result, progressPanel);

  const out = el("pre", { class: "code out", tabindex: "0", "aria-label": "Output" });
  const outHead = el("div", { class: "row" }, el("h2", {}, "Output"), el("span", { class: "sp" }), copyForAgent(() => agentText()));
  block.append(outHead, out);

  // ---- the plan and its bar ------------------------------------------------

  let scheduled = 0;
  function refresh() {
    if (scheduled) return;
    const run = () => {
      scheduled = 0;
      if (state.programs.length) {
        planBox.hidden = false;
        planBox.replaceChildren(plan(state.programs));
      }
      if (state.sequence.length) {
        stepsBox.hidden = false;
        stepsBox.replaceChildren(sequence(state.sequence));
      }
      const hasProgress = state.planned || state.progress !== null;
      barEl.hidden = !hasProgress;
      if (hasProgress) setBar(progressPart());
      note.textContent = state.note;
      note.hidden = !state.note;
      progressPanel.hidden = !(state.programs.length || state.sequence.length || hasProgress || state.note);
      paintStop();
    };
    if (typeof requestAnimationFrame === "function") scheduled = requestAnimationFrame(run);
    else run();
  }

  function progressPart() {
    if (state.progress && state.progress.total > 0) {
      return state.progress.done / state.progress.total;
    }
    const steps = state.programs.flatMap((program) => program.steps);
    const counted = steps.length ? steps : state.sequence;
    if (!counted.length) return 0;
    const finished = counted.filter((step) => step.state === "done" || step.state === "skip").length;
    return finished / counted.length;
  }

  function setBar(part) {
    const percent = percentOf(part);
    const inner = barEl.querySelector("i");
    if (inner) inner.style.width = `${percent}%`;
    barEl.setAttribute("aria-label", `Progress: ${percent}%`);
  }

  // ---- Stop ----------------------------------------------------------------

  function paintStop() {
    const known = record.value;
    stopBox.hidden = state.end !== null || (known && known.end) || (known && known.stoppable === false);
    stopButton.textContent = state.stopAsked ? "Stopping…" : "Stop";
    stopButton.disabled = state.stopAsked || !state.stoppable || state.done;
    if (state.stopAsked) {
      stopNote.textContent = "It stops after the current step.";
    } else if (state.stopProblem) {
      stopNote.textContent = state.stopProblem;
    } else if (!state.stoppable) {
      const part = stepWords(state.stopPart);
      const seconds = state.stopSeconds > 0 ? ` It takes up to ${state.stopSeconds} s.` : "";
      stopNote.textContent = `${part || "This step"} cannot be stopped once begun.${seconds}`;
    } else {
      stopNote.textContent = "Stopping keeps what is already fetched and built.";
    }
  }

  stopButton.addEventListener("click", async () => {
    if (state.stopAsked || state.end) return;
    state.stopAsked = true;
    state.stopProblem = "";
    refresh();
    try {
      await api.stop(id);
    } catch (failure) {
      state.stopAsked = false;
      state.stopProblem =
        failure && failure.kind === "cancelled" ? "The run was not told to stop." : failure?.text || "It could not be stopped.";
      refresh();
    }
  });

  // ---- the events ----------------------------------------------------------

  function programFor(name) {
    const key = String(name || "");
    let program = state.programs.find((one) => one.name === key);
    if (!program) {
      program = {
        name: key,
        steps: CANONICAL.map((step, index) => ({ key: step, label: stepWords(step), state: "wait", number: index + 1 })),
      };
      state.programs.push(program);
    }
    return program;
  }

  function addPlan(event) {
    state.planned = true;
    if (Array.isArray(event.recipes)) {
      state.programs = [];
      for (const recipe of event.recipes) {
        const program = programFor(recipe.name);
        if (Array.isArray(recipe.steps)) {
          for (const step of program.steps) {
            if (!recipe.steps.includes(step.key)) step.state = "skip";
          }
        }
      }
    } else if (event.recipe) {
      const program = programFor(event.recipe);
      if (Array.isArray(event.steps)) {
        for (const step of program.steps) {
          if (!event.steps.includes(step.key)) step.state = "skip";
        }
      }
    }
  }

  function addStep(event) {
    // recab's and recupdate's step: {n, of, text}
    if (typeof event.n === "number" && event.text !== undefined) {
      if (state.sequence.length) state.sequence[state.sequence.length - 1].state = "done";
      state.sequence.push({ text: String(event.text || ""), state: "run", number: event.n });
      state.note = String(event.text || "");
      return;
    }
    if (!event.recipe) return;
    const program = programFor(event.recipe);
    let step = program.steps.find((one) => one.key === event.step);
    if (!step) {
      step = { key: event.step, label: stepWords(event.step), state: "wait", number: program.steps.length + 1 };
      program.steps.push(step);
    }
    step.state = STATE_OF[event.status] || "wait";
    if (step.state === "run" && event.msg) state.note = String(event.msg);
    if (step.state === "fail" && !state.failure) state.failure = { reason: event.msg || "" };
  }

  function addProgress(event) {
    const done = Number(event.done) || 0;
    const total = Number(event.total) || 0;
    state.progress = total > 0 ? { done, total } : null;
    if (event.what) state.note = String(event.what);
  }

  function addFetch(event) {
    const done = Number(event.bytes) || 0;
    const total = Number(event.total) || 0;
    if (total > 0) state.progress = { done, total };
    state.note = `Fetching ${event.source || "a file"}`;
  }

  function onEvent(event) {
    switch (event.event) {
      case "plan":
        addPlan(event);
        break;
      case "step":
        addStep(event);
        break;
      case "progress":
        addProgress(event);
        break;
      case "fetch":
        addFetch(event);
        break;
      case "stoppable":
        state.stoppable = event.value !== false;
        state.stopPart = typeof event.part === "string" ? event.part : "";
        state.stopSeconds = Number(event.seconds) || 0;
        break;
      case "note":
        state.note = String(event.text || "");
        break;
      case "done":
        // The command's last word, not the process's: with several recipes it
        // comes once per recipe, so Stop stays until the run itself ends.
        if (event.version) state.version = String(event.version);
        state.restart = event.restart_needed === true;
        state.upToDate = event.up_to_date === true;
        break;
      case "failed":
        state.failure = event;
        break;
      case "output":
        addLine(event.line ?? "");
        return;
      default:
        // An event this page does not know: it says nothing rather than guess.
        return;
    }
    refresh();
  }

  function onLine(line) {
    if (!line || typeof line !== "object") return;
    try {
      if (line.event && typeof line.event === "object") onEvent(line.event);
      else if (typeof line.text === "string") addLine(line.text);
    } catch {
      // An event this page cannot read says nothing rather than break the run.
    }
  }

  // ---- the output ----------------------------------------------------------

  function addLine(text) {
    const line = String(text ?? "").replace(ANSI, "");
    if (!line.trim()) return;
    state.lines.push(line);
    const atBottom = out.scrollTop + out.clientHeight >= out.scrollHeight - 16;
    out.append(el("span", { class: "ln" }, line));
    while (out.childNodes.length > MAX_LINES) out.firstChild.remove();
    if (atBottom) out.scrollTop = out.scrollHeight;
  }

  function agentText() {
    const parts = [];
    if (record.value) {
      parts.push(`${record.value.title || record.value.op || record.value.id} (${record.value.id})`);
      if (record.value.command) parts.push(`$ ${record.value.command}`);
    } else {
      parts.push(`Run ${id}`);
    }
    if (state.lines.length) parts.push(state.lines.slice(-MAX_COPY).join("\n"));
    const reason = wordsOf(state.failure);
    if (reason) parts.push(reason);
    if (state.end) parts.push(describeEnd(state.end));
    return parts.filter(Boolean).join("\n\n");
  }

  // ---- the end -------------------------------------------------------------

  function describeEnd(end) {
    if (typeof end.code === "number" && end.code === 0) return "It ended with exit code 0.";
    if (typeof end.code === "number") return `It ended with exit code ${end.code}.`;
    if (typeof end.signal === "number") return `It was ended by signal ${end.signal}.`;
    return "It has no end.";
  }

  // Run::onFinished's rule: recipe's `cancelled`, recab's and recupdate's
  // `stopped` class, or the codes they end with when the person stopped them.
  function stoppedClass() {
    const failure = state.failure || {};
    return failure.category === "cancelled" || failure.class === "stopped" || failure.code === 23;
  }

  function resultOf(end, asked) {
    const answer = end && typeof end.answer === "object" && end.answer ? end.answer : null;
    const code = end ? end.code : undefined;
    const signal = end ? end.signal : undefined;

    if (typeof code !== "number" && typeof signal !== "number") {
      return panel(
        "This run was cut off",
        {},
        el("p", {}, "It has no end, for example because the machine lost power. How it ended is not known."),
      );
    }
    if (code === 0) {
      const body = [];
      let title = "Done";
      if (state.upToDate || (answer && answer.up_to_date)) title = "Already up to date";
      if (answer && answer.version) {
        body.push(el("p", {}, `${answer.name ? `${answer.name} ` : ""}${answer.version}`));
      }
      if ((answer && answer.restart_needed) || state.restart) {
        body.push(el("p", {}, "Restart the computer to start it."));
      }
      if (!body.length) body.push(el("p", {}, state.upToDate ? "Nothing needed to change." : "The command finished."));
      return panel(title, { tone: "ready" }, ...body);
    }
    if (asked || code === 23 || code === 143 || stoppedClass()) {
      return panel(
        "Stopped",
        {},
        el("p", {}, "What was already done stays. A stopped run is not a failed run."),
      );
    }
    const reason =
      wordsOf(state.failure) || (answer ? wordsOf(answer.error) : "") || describeEnd(end);
    const rows = [];
    if (state.failure && state.failure.recipe) rows.push(["The program", state.failure.recipe]);
    if (state.failure && state.failure.step) rows.push(["The step", stepWords(state.failure.step)]);
    if (record.value && record.value.command) {
      rows.push(["The command", el("span", { class: "m" }, record.value.command)]);
    }
    if (typeof code === "number") rows.push(["Exit code", String(code)]);
    // recab says an exit 21 in its own words on stderr, not in an event: the
    // page of the two roots knows which refusal it is and has the way on.
    const refusal = state.lines.filter((line) => String(line).includes("recab:")).pop();
    if (code === 21 && record.value && record.value.op === "recab.copy" && refusal) {
      return panel(
        "The copy stopped",
        { tone: "wrong" },
        el("p", {}, String(refusal).replace(/^recab: (\[[^\]]*\] )?/, "")),
        el(
          "div",
          { class: "row" },
          copyForAgent(() => String(refusal)),
          el("a", { class: "b p", href: "#/roots" }, "The two roots"),
        ),
      );
    }
    return panel("It did not finish", { tone: "wrong" }, el("p", {}, reason), rows.length ? facts(rows) : null);
  }

  async function finish(end) {
    const asked = state.stopAsked;
    const ok = end && end.code === 0;
    state.end = end;
    state.done = true;
    state.note = "";
    state.stopAsked = false;
    // The last step's own event may not have come: the end says how it went.
    for (const program of state.programs) {
      for (const step of program.steps) {
        if (step.state === "run") step.state = ok ? "done" : "fail";
      }
    }
    if (state.sequence.length && state.sequence[state.sequence.length - 1].state === "run") {
      state.sequence[state.sequence.length - 1].state = ok ? "done" : "fail";
    }
    refresh();
    result.replaceChildren(resultOf(end, asked));
    if (!several) setStatus(ok ? "Done" : "It did not finish");
    if (onEnd) {
      try {
        onEnd(end);
      } catch {
        // The page this came from is going; its end has still happened.
      }
    }
    window.dispatchEvent(new CustomEvent("recweb:run-end", { detail: { id, end } }));
  }

  // ---- the run itself ------------------------------------------------------

  // Stop is there from the first moment, unless run.json says it cannot be.
  refresh();

  // A page that goes away takes its read with it, so a long run is not
  // followed into a page nobody sees any more.
  const abort = new AbortController();
  const watch = setInterval(() => {
    if (!block.isConnected) abort.abort();
  }, 2000);
  const stopWatching = () => clearInterval(watch);

  api
    .runs()
    .then((list) => {
      record.value = list.find((run) => run && run.id === id) || null;
      if (!record.value) return;
      const words = record.value.title || record.value.op || id;
      heading.textContent = words;
      tile.textContent = letter(words);
      if (!several && !record.value.end) setStatus(words);
      if (record.value.command) {
        command.textContent = record.value.command;
        command.hidden = false;
      }
      refresh();
    })
    .catch(() => {
      // The follow below says what is wrong with the run itself.
    });

  api
    .follow(id, 0, onLine, abort.signal)
    .then((end) => {
      stopWatching();
      finish(end);
    })
    .catch((failure) => {
      stopWatching();
      if (failure && failure.name === "AbortError") return;
      if (state.end) return;
      state.end = { ended: Math.floor(Date.now() / 1000) };
      state.done = true;
      refresh();
      result.replaceChildren(
        failure && failure.kind === "gone"
          ? panel(
              "This run was cut off",
              {},
              el("p", {}, "It is no longer there, and it has no end, so how it ended is not known."),
            )
          : problem(failure),
      );
    });

  return block;
}
