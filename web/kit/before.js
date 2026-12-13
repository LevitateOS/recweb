// The page before a change: title, what happens, the command, and two buttons.
// Its shape is BeforePage's in tools/gui/kit.

import { el } from "./dom.js";
import { button, facts, panel } from "./panel.js";

export function before({ title, lead, happens, command, go, onGo, onCancel } = {}) {
  const page = document.createDocumentFragment();

  page.append(
    el(
      "div",
      { class: "hd" },
      el(
        "div",
        {},
        el("h1", {}, title || ""),
        el("p", {}, lead || "Nothing has started. This is what will happen if you go on."),
      ),
    ),
  );

  const lines = happens === null || happens === undefined ? [] : Array.isArray(happens) ? happens : [happens];
  const sentences = lines.filter(Boolean);
  if (sentences.length) {
    page.append(
      panel("What happens", {}, el("ul", { class: "say" }, ...sentences.map((line) => el("li", {}, line)))),
    );
  }

  if (command) {
    const shown = Array.isArray(command) ? command.join(" ") : String(command);
    page.append(panel("The command that runs", {}, facts([["Command", el("span", { class: "m" }, shown)]])));
  }

  page.append(
    el(
      "div",
      { class: "row", style: "justify-content:flex-end" },
      button("Cancel", { onPress: onCancel || (() => history.back()) }),
      button(go || "Go on", { main: true, onPress: onGo }),
    ),
  );

  return page;
}
