// Network and the firewall. Brief 6.
//
// `network.read` says the links, the gateway and what the firewall lets in.
// Closing a port or a service asks first (REQ-14), and says what is lost when
// it is the port this page came in on.

import { ask, change } from "../api.js";
import { el } from "../kit/dom.js";
import { flash, readAgain } from "../kit/frame.js";
import { button, head, panel, select, stack } from "../kit/panel.js";
import { refusalText } from "../kit/words.js";
import { before } from "../kit/before.js";

function entryName(entry) {
  if (entry.kind === "service") return entry.name;
  return entry.ports?.[0] || entry.name;
}

function linkState(link) {
  const state = String(link.state || "").toUpperCase();
  if (link.name === "lo") return el("span", { class: "dim" }, "Inside this computer");
  if (state === "UP") return el("span", null, "Connected");
  if (state === "DOWN") return el("span", { class: "dim" }, "No cable");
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
    const firewall = answer?.firewall || { available: false };
    // Every active zone, the one with the default route first; older answers
    // name only one.
    const zones =
      Array.isArray(firewall.zones) && firewall.zones.length > 0
        ? firewall.zones
        : [{ zone: firewall.zone || "public", open: firewall.open || [], interfaces: [] }];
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

    const heading = el("div", { class: "row" }, el("h2", null, "Firewall"));
    const editorSlot = el("div");
    if (firewall.available) {
      heading.append(
        el("span", { class: "dim" }, "firewalld is on. Anything not listed is refused."),
        el("span", { class: "sp" }),
        button("Open…", {
          onPress: () => showEditor(editorSlot, zones, () => readAgain()),
        }),
      );
    }
    view.append(heading, editorSlot);

    if (!firewall.available) {
      view.append(
        panel("The firewall is not available", {}, el("p", null, firewall.why || "firewall-cmd could not be read.")),
      );
      return view;
    }

    for (const one of zones) {
      const zone = one.zone;
      const interfaces = Array.isArray(one.interfaces) && one.interfaces.length ? `, for ${one.interfaces.join(", ")}` : "";
      view.append(el("h2", null, `Zone ${zone}${one.default ? " (the default)" : ""}${interfaces}`));
      const open = Array.isArray(one.open) ? one.open : [];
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
            el("span", { class: "end" }, button("Close…", { onPress: () => askClose(entry, zone) })),
          ),
        );
      }
      view.append(rows);
    }

    async function closeEntry(entry, zone) {
      const name = entryName(entry);
      try {
        if (entry.kind === "service") {
          await change("network.service", { open: false, zone, name: entry.name });
        } else {
          await change("network.port", { open: false, zone, port: name });
        }
        flash(`${name} is closed in zone ${zone}.`);
      } catch (error) {
        flash(refusalText(error) || `${name} could not be closed.`);
      }
      readAgain();
    }

    function askClose(entry, zone) {
      const name = entryName(entry);
      const happens = [];
      if (entry.carries_page) {
        happens.push(
          `${name} is how this console is reached. Once it is closed, this page stops answering there, and you will need another way in, such as SSH on the local network.`,
        );
      } else {
        happens.push(`Anything that uses ${name} can no longer reach this server through zone ${zone}.`);
      }
      happens.push("The rule is removed now and again for the next boot.");
      const command =
        entry.kind === "service"
          ? `firewall-cmd --zone=${zone} --remove-service=${entry.name}`
          : `firewall-cmd --zone=${zone} --remove-port=${name}`;
      view.replaceChildren(
        before({
          title: `Close ${name} in zone ${zone}?`,
          happens,
          command,
          go: "Close it",
          onGo: () => closeEntry(entry, zone),
          onCancel: () => readAgain(),
        }),
      );
    }

    return view;
  },

  leave() {},
};

// 8443/tcp, 53/udp or 8000-8100/tcp, each number from 1 to 65535.
function goodPort(value) {
  const match = /^(\d{1,5})(?:-(\d{1,5}))?\/(tcp|udp)$/.exec(value);
  if (!match) return false;
  const first = Number(match[1]);
  const last = match[2] === undefined ? first : Number(match[2]);
  return first >= 1 && last <= 65535 && first <= last;
}

// A service name as firewalld spells it: ssh, http, dhcpv6-client.
function goodService(value) {
  return /^[a-z0-9][a-z0-9_-]*$/.test(value);
}

function showEditor(slot, zones, done) {
  const kind = select(
    [
      ["port", "A port"],
      ["service", "A service"],
    ],
    "port",
    (value) => {
      port.placeholder = value === "port" ? "8443/tcp" : "http";
      port.setAttribute("aria-label", value === "port" ? "Port" : "Service");
    },
    "What to open",
  );
  const port = el("input", {
    class: "f",
    type: "text",
    "aria-label": "Port",
    placeholder: "8443/tcp",
    style: "flex:1 1 200px",
  });
  const zone = el(
    "select",
    { class: "f", "aria-label": "Zone" },
    ...zones.map((one) => el("option", { value: one.zone }, one.default ? `${one.zone} (the default)` : one.zone)),
  );
  zone.value = zones[0].zone;
  const note = el("p", { class: "dim" }, "It is opened in the zone you choose, now and for the next boot.");
  const problem = el("p", { class: "bad" });
  problem.style.display = "none";
  const panelNode = el(
    "section",
    { class: "panel open" },
    el("h2", null, "Open something in the firewall"),
    el("div", { class: "row" }, kind, zone, port, note),
    problem,
    el(
      "div",
      { class: "row foot" },
      button("Cancel", { onPress: () => slot.replaceChildren() }),
      button("Open it", {
        main: true,
        onPress: async () => {
          const value = port.value.trim();
          const service = kind.value === "service";
          if (service ? !goodService(value) : !goodPort(value)) {
            problem.textContent = service
              ? "Write the service as firewalld names it, such as http or dhcpv6-client."
              : "Write the port as 8443/tcp, 53/udp or 8000-8100/tcp, with numbers from 1 to 65535.";
            problem.style.display = "";
            port.focus();
            return;
          }
          problem.style.display = "none";
          try {
            if (service) await change("network.service", { open: true, zone: zone.value, name: value });
            else await change("network.port", { open: true, zone: zone.value, port: value });
            flash(`${value} is open in zone ${zone.value}.`);
            done();
          } catch (error) {
            problem.textContent = refusalText(error) || `${value} could not be opened.`;
            problem.style.display = "";
          }
        },
      }),
    ),
  );
  slot.replaceChildren(panelNode);
  port.focus();
}
