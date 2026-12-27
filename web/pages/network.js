// Network.
//
// `network.read` says the links and the gateway. What may reach this computer
// is the Firewall page's.

import { ask } from "../api.js";
import { el } from "../kit/dom.js";
import { head, panel, stack } from "../kit/panel.js";

function linkState(link) {
  const state = String(link.state || "").toUpperCase();
  if (link.name === "lo") return el("span", { class: "dim" }, "Inside this computer");
  if (state === "UP") return el("span", null, "Connected");
  if (state === "DOWN") return el("span", { class: "dim" }, "Not connected");
  // Tunnels, WireGuard among them, say UNKNOWN while they work.
  if (state === "UNKNOWN" && link.addresses?.length) return el("span", null, "On");
  return el("span", { class: "dim" }, "Unknown");
}

function linkDetail(link) {
  const addresses = Array.isArray(link.addresses) ? link.addresses : [];
  // fe80:: addresses are made up by every interface; they are named only when nothing else is.
  const routable = addresses.filter((one) => !/^fe80:/i.test(one));
  const shown = routable.length ? routable : addresses;
  if (shown.length > 2) return `${shown.slice(0, -1).join(", ")} and ${shown[shown.length - 1]}`;
  if (shown.length > 0) return shown.join(" and ");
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
    // The loopback link is last: it is no connection to anything else.
    const all = Array.isArray(answer?.links) ? answer.links : [];
    const links = all.filter((link) => link.name !== "lo").concat(all.filter((link) => link.name === "lo"));
    const view = stack();
    view.append(head("Network"));

    view.append(el("h2", null, "Connections"));
    if (links.length === 0) {
      view.append(
        panel("No connections were read", {}, el("p", null, answer?.links_why || "ip reported no links.")),
      );
    } else {
      const rows = el("section", { class: "panel rows" });
      for (const link of links) {
        rows.append(
          el(
            "div",
            { class: "r need" },
            el("div", null, el("strong", null, link.name), el("small", null, linkDetail(link))),
            el("span", { class: "end" }, linkState(link)),
          ),
        );
      }
      view.append(rows);
    }

    return view;
  },

  leave() {},
};
