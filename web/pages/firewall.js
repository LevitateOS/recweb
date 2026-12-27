// Firewall: what may reach this computer, from where and why.
//
// The page of docs/recfirewall.md, section 5. It shows what recfirewall's
// `state`, `change` and `check` answer, in their words, and has no rules,
// defaults or warnings of its own. The one thing it adds is which port it came
// in on. What a program or a person wrote (`why`, addresses, program names) is
// only ever a text node.

import { ask, change } from "../api.js";
import { el } from "../kit/dom.js";
import { adminIsOn, flash, readAgain } from "../kit/frame.js";
import { button, copyForAgent, head, panel, stack } from "../kit/panel.js";
import { before } from "../kit/before.js";

// `from`, as the person chooses it. Nothing is picked beforehand, and
// `multicast` is not offered.
const CHOICES = [
  ["private", "Private addresses", "Devices on the network you are in, also in a café"],
  ["anywhere", "Everyone", "Every network this computer is in, also the internet if it reaches you"],
  ["list", "Only these addresses", ""],
];

const list = (value) => (Array.isArray(value) ? value : []);

function fromWords(from) {
  if (Array.isArray(from)) return `Only ${from.join(", ")}`;
  if (from === "multicast") return "Discovery on the network";
  return CHOICES.find(([key]) => key === from)?.[1] || String(from ?? "");
}

function listeningWords(program) {
  if (program === null) return "Nothing uses this now";
  if (program === "unknown") return "A program listens here";
  if (typeof program === "string") return `${program} listens here`;
  return "";
}

// Whether `port` ("9090/tcp", "9000-9100/tcp") holds the port this page was
// asked for on.
function carriesPage(port) {
  const match = /^(\d+)(?:-(\d+))?\/tcp$/.exec(port);
  if (!match) return false;
  const here = Number(location.port || (location.protocol === "https:" ? 443 : 80));
  return here >= Number(match[1]) && here <= Number(match[2] ?? match[1]);
}

function quoted(word) {
  return /^[A-Za-z0-9_./,:=-]+$/.test(word) ? word : `'${word.replace(/'/g, "'\\''")}'`;
}

function commandOf({ action, port, from, why }) {
  const words = ["recfirewall", "change", action, quoted(port)];
  if (from !== undefined) words.push(`--from=${quoted([].concat(from).join(","))}`);
  if (why !== undefined) words.push(`--why=${quoted(why)}`);
  return words.join(" ");
}

function nextList(next) {
  if (list(next).length === 0) return null;
  return el(
    "ul",
    { class: "say" },
    ...next.map((step) =>
      el("li", null, step.say || "", step.command ? el("span", null, " ", el("span", { class: "m" }, step.command)) : null),
    ),
  );
}

function agentText(error) {
  const lines = [error.text || error.message || String(error)];
  for (const step of list(error.next)) {
    lines.push(`Next: ${step.say || ""}`);
    if (step.command) lines.push(`  Command: ${step.command}`);
    if (step.call) lines.push(`  Call: ${step.call.tool} ${JSON.stringify(step.call.arguments)}`);
  }
  return lines.join("\n");
}

// The sentence of a failure and what to do next, as recfirewall says both.
function failed(error, ...buttons) {
  return panel(
    null,
    { tone: "wrong" },
    el("p", null, error.text || error.message || "That did not work."),
    nextList(error.next),
    el("div", { class: "row" }, copyForAgent(() => agentText(error)), ...buttons),
  );
}

function row(title, detail, ...end) {
  return el(
    "div",
    { class: "r need" },
    el("div", null, el("strong", null, title), el("small", null, detail)),
    el("span", { class: "end" }, ...end),
  );
}

function part(title, rows) {
  return [el("h2", null, title), el("section", { class: "panel rows" }, ...rows)];
}

function field(label, attributes) {
  const input = el("input", { class: "f", type: "text", "aria-label": label, style: "flex:1 1 200px", ...attributes });
  return [el("label", { class: "row" }, el("span", null, label), input), input];
}

// The question before a change, while it is on the screen.
let asked = null;

export const page = {
  path: "/firewall",

  async read() {
    try {
      return { state: await ask("firewall.read", {}) };
    } catch (error) {
      // What recfirewall refused has a way on; anything else is the frame's.
      if (!error?.next) throw error;
      return { failure: error };
    }
  },

  draw({ state, failure }) {
    const view = stack();
    view.append(head("Firewall"));
    if (failure) {
      view.append(failed(failure, button("Try again", { onPress: () => readAgain() })));
      return view;
    }

    // The status.
    const active = state.active === "matches";
    view.append(
      panel(
        null,
        { tone: active ? "plain" : "wrong" },
        el("p", null, state.message || ""),
        !active && state.reason ? el("p", null, state.reason) : null,
        state.file_mistake?.message ? el("p", { class: "bad" }, state.file_mistake.message) : null,
        ...list(state.left_from_firewalld).map((left) => el("p", null, left)),
        nextList(state.next),
      ),
    );

    // Where "Open..." and a change's failure appear.
    const slot = el("div");
    view.append(slot);

    // Show what a change would do, and make it when the person says so.
    async function propose(ask_, fail) {
      let preview;
      try {
        preview = await ask("firewall.preview", ask_, { auto: false });
      } catch (error) {
        fail(error);
        return;
      }
      const happens = [preview.message];
      if (carriesPage(ask_.port)) happens.push("This page came in on this port.");
      const close = ask_.action === "close";
      const question = before({
        title: `${close ? "Close" : "Open"} ${ask_.port}?`,
        happens,
        command: commandOf(ask_),
        go: close ? "Close it" : "Open it",
        onCancel: () => readAgain(),
        onGo: async () => {
          try {
            const answer = await change("firewall.change", ask_);
            flash(answer?.message || "Done.");
            readAgain();
          } catch (error) {
            // The person turned down the password question.
            if (error?.kind === "cancelled") return;
            view.replaceChildren(head("Firewall"), failed(error, button("Back", { onPress: () => readAgain() })));
          }
        },
      });
      asked = question.firstElementChild;
      view.replaceChildren(question);
    }

    function openEditor(preset = "") {
      const [portRow, port] = field("Port", { placeholder: "8096/tcp", value: preset });
      const [addressRow, addresses] = field("Addresses", { placeholder: "192.168.1.20, 10.8.0.0/24" });
      const [whyRow, why] = field("Why", {});
      const radios = CHOICES.map(([key, title, detail]) => {
        const radio = el("input", { type: "radio", name: "from", value: key });
        radio.addEventListener("change", () => {
          addressRow.hidden = key !== "list";
        });
        const words = detail ? `${title}: ${detail}` : title;
        return [el("label", { class: "row" }, radio, el("span", null, words)), radio];
      });
      addressRow.hidden = true;
      const problem = el("div");
      const form = el(
        "section",
        { class: "panel open" },
        el("h2", null, "Open a port"),
        portRow,
        el("fieldset", null, el("legend", null, "From where"), ...radios.map(([label]) => label), addressRow),
        whyRow,
        problem,
        el(
          "div",
          { class: "row foot" },
          button("Cancel", { onPress: () => slot.replaceChildren() }),
          button("Continue", {
            main: true,
            onPress: () => {
              // What was not filled in is left out: recfirewall says what is
              // missing.
              const asked = { action: "open", port: port.value.trim() };
              const picked = radios.find(([, radio]) => radio.checked)?.[1].value;
              if (picked === "list") asked.from = addresses.value.split(/[\s,]+/).filter(Boolean);
              else if (picked) asked.from = picked;
              if (why.value.trim()) asked.why = why.value.trim();
              problem.replaceChildren();
              return propose(asked, (error) => problem.replaceChildren(failed(error)));
            },
          }),
        ),
      );
      slot.replaceChildren(form);
      (preset ? radios[0][1] : port).focus();
    }

    function close(port) {
      slot.replaceChildren();
      return propose({ action: "close", port }, (error) => {
        slot.replaceChildren(failed(error, button("Close", { onPress: () => slot.replaceChildren() })));
        slot.scrollIntoView({ block: "nearest" });
      });
    }

    // Open.
    const open = list(state.open).map((each) =>
      row(
        each.why || "",
        [each.port, fromWords(each.from), listeningWords(each.listening)].filter(Boolean).join(" · "),
        button("Close…", { onPress: () => close(each.port) }),
      ),
    );
    if (open.length === 0) open.push(el("div", { class: "r need" }, el("div", null, el("span", { class: "dim" }, "Nothing is open"))));
    view.append(
      el("div", { class: "row" }, el("h2", null, "Open"), el("span", { class: "sp" }), button("Open…", { onPress: () => openEditor() })),
      el("section", { class: "panel rows" }, ...open),
    );

    const closed = list(state.listening_but_closed);
    if (closed.length) {
      view.append(
        ...part(
          "Wants to be reached",
          closed.map((each) =>
            row(
              each.program === "unknown" ? "A program" : each.program,
              each.port,
              button("Open…", { onPress: () => openEditor(each.port) }),
            ),
          ),
        ),
      );
    }

    // The check is at the bottom; "Why?" above fills it in.
    const [portRow, port] = field("Port", { placeholder: "8096/tcp" });
    const [fromRow, from] = field("Address of the device, if you know it", { placeholder: "192.168.1.20" });
    const answer = el("div", { role: "status" });
    const check = button("Check", {
      main: true,
      onPress: async () => {
        const asked = {};
        if (port.value.trim()) asked.port = port.value.trim();
        if (from.value.trim()) asked.from = from.value.trim();
        try {
          const found = await ask("firewall.check", asked, { auto: false });
          answer.replaceChildren(
            el("p", null, found.message || ""),
            found.cause === "no_opening"
              ? el("div", { class: "row" }, button("Open…", { onPress: () => openEditor(found.port) }))
              : "",
          );
        } catch (error) {
          answer.replaceChildren(failed(error));
        }
      },
    });

    // null: recfirewall could not look, which is not the same as nothing there.
    const unseen = () => {
      const words = adminIsOn() ? "Not looked at" : "Not looked at: needs administrator access";
      return el("div", { class: "r need" }, el("div", null, el("span", { class: "dim" }, words)));
    };

    const refused = list(state.refused_lately);
    if (state.refused_lately === null) view.append(...part("Refused in the last hour", [unseen()]));
    else if (refused.length) {
      view.append(
        ...part(
          "Refused in the last hour",
          refused.map((each) =>
            row(
              each.address,
              `${each.port} · ${each.times} ${each.times === 1 ? "time" : "times"}`,
              button("Why?", {
                onPress: () => {
                  port.value = each.port;
                  from.value = each.address;
                  answer.replaceChildren();
                  check.scrollIntoView({ block: "nearest" });
                  check.focus();
                },
              }),
            ),
          ),
        ),
      );
    }

    const others = list(state.other_rules).filter((each) => list(each.ports).length);
    if (state.other_rules === null) view.append(...part("Opened by other programs", [unseen()]));
    else if (others.length) {
      view.append(
        ...part(
          "Opened by other programs",
          others.map((each) => row(each.program || each.table, each.ports.join(", "))),
        ),
      );
    }

    view.append(
      el("h2", null, "A device cannot connect"),
      el("section", { class: "panel" }, portRow, fromRow, el("div", { class: "row" }, check), answer),
    );
    return view;
  },

  // A question is not thrown away by a reading of its own.
  holds: () => Boolean(asked?.isConnected),

  leave() {},
};
