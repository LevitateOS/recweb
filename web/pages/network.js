// Network and the firewall. Brief 6.
//
// `network.read` says the links, the gateway and what the firewall lets in.
// Closing a port or a service asks first (REQ-14), and says what is lost when
// it is the port this page came in on.

import { ask, change } from "../api.js";
import { el } from "../kit/dom.js";
import { flash, readAgain } from "../kit/frame.js";
import { button, panel } from "../kit/panel.js";
import { before } from "../kit/before.js";

function stack(...children) {
  return el(
    "div",
    { style: "display:flex;flex-direction:column;gap:14px;width:100%;min-width:0" },
    ...children,
  );
}

function head(title, detail) {
  const left = el("div", null, el("h1", null, title));
  if (detail) left.append(el("p", null, detail));
  return el("div", { class: "hd" }, left);
}

function entryName(entry) {
  if (entry.kind === "service") return entry.name;
  return entry.ports?.[0] || entry.name;
}

function linkState(link) {
  const state = String(link.state || "").toUpperCase();
  if (state === "UP") return el("span", null, "Connected");
  if (state === "DOWN") return el("span", { class: "dim" }, "No cable");
  return el("span", { class: "dim" }, link.state || "Unknown");
}

function linkDetail(link) {
  const addresses = Array.isArray(link.addresses) ? link.addresses : [];
  if (addresses.length > 0) return addresses.join(", ");
  return link.mac || "No address";
}

export const page = {
  path: "/network",

  async read() {
    const answer = await ask("network.read", {});
    return { answer };
  },

  draw(data) {
    const { answer } = data;
    const links = Array.isArray(answer?.links) ? answer.links : [];
    const firewall = answer?.firewall || { available: false };
    const zone = firewall.zone || "public";
    const view = stack();
    view.append(head("Network"));

    view.append(el("h2", null, "Connections"));
    if (links.length === 0) {
      view.append(panel("No connections were read", {}, el("p", null, "ip reported no links.")));
    } else {
      const rows = el("section", { class: "panel rows" });
      for (const link of links) {
        rows.append(
          el(
            "div",
            { class: "r need" },
            el(
              "div",
              null,
              el("strong", null, link.name),
              el("small", null, linkDetail(link)),
            ),
            el("span", { class: "end" }, linkState(link)),
          ),
        );
      }
      view.append(rows);
    }

    const heading = el("div", { class: "row" }, el("h2", null, "Firewall"));
    const editorSlot = el("div");
    if (firewall.available) {
      heading.append(
        el("span", { class: "dim" }, `firewalld is on, zone ${zone}. Anything not listed is refused.`),
        el("span", { class: "sp" }),
        button("Open a port…", {
          onPress: () => {
            showEditor(editorSlot, zone, () => readAgain());
          },
        }),
      );
    }
    view.append(heading, editorSlot);

    if (!firewall.available) {
      view.append(
        panel(
          "The firewall is not available",
          {},
          el("p", null, firewall.why || "firewall-cmd could not be read."),
        ),
      );
      return view;
    }

    const open = Array.isArray(firewall.open) ? firewall.open : [];
    const rows = el("section", { class: "panel rows" });
    if (open.length === 0) {
      rows.append(
        el("div", { class: "r need" }, el("div", null, el("span", { class: "dim" }, "Nothing is open: every port is refused."))),
      );
    }
    for (const entry of open) {
      const small = [];
      if (entry.kind === "service" && Array.isArray(entry.ports) && entry.ports.length > 0) {
        small.push(entry.ports.join(", "));
      }
      small.push(zone);
      let detail = small.join(", ");
      if (entry.carries_page) detail += ". You are using this now.";
      rows.append(
        el(
          "div",
          { class: "r need" },
          el("div", null, el("strong", null, entryName(entry)), el("small", null, detail)),
          el(
            "span",
            { class: "end" },
            button("Close…", { onPress: () => askClose(entry) }),
          ),
        ),
      );
    }
    view.append(rows);

    async function closeEntry(entry) {
      const name = entryName(entry);
      try {
        if (entry.kind === "service") {
          await change("network.service", { open: false, zone, name: entry.name });
        } else {
          await change("network.port", { open: false, zone, port: name });
        }
        flash(`${name} is closed.`);
      } catch (error) {
        flash(error?.text || `${name} could not be closed.`);
      }
      readAgain();
    }

    function askClose(entry) {
      const name = entryName(entry);
      const happens = [];
      if (entry.carries_page) {
        happens.push(
          `${name} is how this console is reached. Once it is closed, this page stops answering there, and you will need another way in, such as SSH on the local network.`,
        );
      } else {
        happens.push(`Anything that uses ${name} can no longer reach this server.`);
      }
      happens.push("The rule is removed now and again for the next boot.");
      const command =
        entry.kind === "service"
          ? `firewall-cmd --zone=${zone} --remove-service=${entry.name}`
          : `firewall-cmd --zone=${zone} --remove-port=${name}`;
      view.replaceChildren(
        before({
          title: `Close ${name}?`,
          lead: "Nothing has changed yet. This is what will happen if you go on.",
          happens,
          command,
          go: "Close it",
          onGo: () => closeEntry(entry),
          onCancel: () => readAgain(),
        }),
      );
    }

    return view;
  },

  leave() {},
};

function showEditor(slot, zone, done) {
  const port = el("input", {
    class: "f",
    type: "text",
    "aria-label": "Port",
    placeholder: "8443/tcp",
    style: "flex:1 1 200px",
  });
  const note = el("p", { class: "dim" }, `It is opened in zone ${zone}, now and for the next boot.`);
  const problem = el("p", { class: "bad" });
  problem.style.display = "none";
  const panelNode = el(
    "section",
    { class: "panel open" },
    el("h2", null, "Open a port"),
    el("div", { class: "row" }, port, note),
    problem,
    el(
      "div",
      { class: "row", style: "justify-content:flex-end" },
      button("Cancel", { onPress: () => slot.replaceChildren() }),
      button("Open it", {
        main: true,
        onPress: async () => {
          const value = port.value.trim();
          if (!/^\d{1,5}(-\d{1,5})?\/(tcp|udp)$/.test(value)) {
            problem.textContent = "Write the port as 8443/tcp, 53/udp or 8000-8100/tcp.";
            problem.style.display = "";
            port.focus();
            return;
          }
          problem.style.display = "none";
          try {
            await change("network.port", { open: true, zone, port: value });
            flash(`${value} is open.`);
            done();
          } catch (error) {
            problem.textContent = error?.text || "The port could not be opened.";
            problem.style.display = "";
          }
        },
      }),
    ),
  );
  slot.replaceChildren(panelNode);
  port.focus();
}
