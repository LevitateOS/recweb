// Services. Brief 6.
//
// What systemd says, with the actions REQ-13 asks for. Stopping, restarting or
// disabling a unit that carries this page asks first (REQ-14); so does the
// firewall, on the Network page.

import { ask, change } from "../api.js";
import { el } from "../kit/dom.js";
import { flash, go, readAgain } from "../kit/frame.js";
import { button, copyForAgent, panel } from "../kit/panel.js";
import { before } from "../kit/before.js";
import { showUnit } from "./logs.js";

// What the person chose in the filter row: kept while the page is read again.
const filter = { text: "", state: "all" };

function stack(...children) {
  return el(
    "div",
    { style: "display:flex;flex-direction:column;gap:14px;width:100%;min-width:0" },
    ...children,
  );
}

function head(title, detail, actions) {
  const left = el("div", null, el("h1", null, title));
  if (detail) left.append(el("p", null, detail));
  const node = el("div", { class: "hd" }, left);
  if (actions && actions.length) node.append(el("div", { class: "row" }, ...actions));
  return node;
}

function select(options, value, onPick, label) {
  const node = el(
    "select",
    { class: "f grow", "aria-label": label, onchange: () => onPick(node.value) },
    ...options.map(([key, words]) => el("option", { value: key }, words)),
  );
  node.value = value;
  return node;
}

function category(service) {
  if (service.active === "failed") return "failed";
  if (service.active === "active") return "running";
  return "stopped";
}

function stateWords(service) {
  if (service.active === "failed") return el("span", { class: "bad" }, "Failed");
  if (service.active === "active") {
    if (service.sub === "exited") return el("span", null, "Finished");
    return el("span", null, "Running");
  }
  if (service.active === "inactive") return el("span", { class: "dim" }, "Stopped");
  return el("span", { class: "dim" }, service.active ? `${service.active}` : "Unknown");
}

function enabledWords(service) {
  if (service.enabled === "enabled") return "At start-up";
  if (service.enabled === "disabled") return "Not at start-up";
  if (service.enabled === "static" || service.enabled === "indirect") return "Static";
  return "";
}

function verb(action) {
  return { start: "Start", stop: "Stop", restart: "Restart", enable: "Enable", disable: "Disable" }[action];
}

function refusalText(service, action) {
  switch (action) {
    case "stop":
      return [
        "The service stops now. Anything that uses it loses its connection.",
        "Changes that have already started are not stopped.",
      ];
    case "restart":
      return [
        "The service restarts at once. Anything that uses it loses its connection for a moment.",
      ];
    case "disable":
      return [
        "The service does not start at the next boot.",
        "It keeps running now until it is stopped or the server restarts.",
      ];
    default:
      return [];
  }
}

function carriesWords(service) {
  if (/recweb/.test(service.unit)) {
    return [
      "This console stops answering, including the page you are on. You would need a shell on the server, or SSH, to start it again.",
    ];
  }
  if (/sshd|ssh\.service/.test(service.unit)) {
    return [
      "You may lose the way you reach this server from another computer, including this console opened through an SSH tunnel.",
    ];
  }
  if (/firewalld/.test(service.unit)) {
    return [
      "The firewall stops. Every port it keeps closed is open until it is started again.",
    ];
  }
  return ["The page you are using now depends on it."];
}

function failureText(service) {
  const lines = [`${service.unit} failed`];
  if (service.description) lines.push(service.description);
  lines.push(`state: ${service.active}/${service.sub}`);
  if (service.enabled) lines.push(`enabled: ${service.enabled}`);
  lines.push("No end status was read: services.list names the state, not the exit code.");
  return lines.join("\n");
}

function failedPanel(service, act) {
  const left = el("div", { style: "flex:1 1 320px" }, el("h2", null, `${service.unit} failed`));
  left.append(
    el("p", null, service.description || "The service is not running."),
    el("p", { class: "dim" }, `State ${service.active}/${service.sub}.`),
  );
  return el(
    "section",
    { class: "panel wrong" },
    el(
      "div",
      { class: "row" },
      left,
      button("Open its log", {
        onPress: () => {
          showUnit(service.unit);
          go("/logs");
        },
      }),
      button("Start", { onPress: () => act("start", service) }),
      copyForAgent(() => failureText(service)),
    ),
  );
}

export const page = {
  path: "/services",

  async read() {
    const answer = await ask("services.list", {});
    return { answer };
  },

  draw(data) {
    const { answer } = data;
    const view = stack();
    if (!answer || answer.available === false) {
      view.append(head("Services", null));
      view.append(
        panel(
          "Services are not available",
          {},
          el("p", null, answer?.why || "The services of this system could not be read."),
        ),
      );
      return view;
    }

    const services = Array.isArray(answer.services) ? answer.services : [];
    const running = services.filter((service) => service.active === "active").length;
    const failed = services.filter((service) => service.active === "failed").length;
    const summary = failed > 0 ? `${running} running, ${failed} failed.` : `${running} running.`;
    view.append(head("Services", summary));

    const search = el("input", {
      class: "f",
      type: "search",
      style: "flex:1 1 300px",
      "aria-label": "Filter services",
      placeholder: "Filter by name or by what it does",
      oninput: () => {
        filter.text = search.value;
        render();
      },
    });
    search.value = filter.text;
    const stateSelect = select(
      [
        ["all", "All states"],
        ["running", "Running"],
        ["failed", "Failed"],
        ["stopped", "Stopped"],
      ],
      filter.state,
      (value) => {
        filter.state = value;
        render();
      },
      "State",
    );
    view.append(el("div", { class: "row" }, search, stateSelect));

    async function runService(action, service) {
      try {
        await change("services.do", { action, unit: service.unit });
        flash(`${verb(action)} sent for ${service.unit}.`);
      } catch (error) {
        flash(error?.text || `${verb(action)} did not work for ${service.unit}.`);
      }
      readAgain();
    }

    function askFirst(action, service) {
      const happens = [...refusalText(service, action), ...carriesWords(service)];
      view.replaceChildren(
        before({
          title: `${verb(action)} ${service.unit}?`,
          lead: "Nothing has changed yet. This is what will happen if you go on.",
          happens,
          command: `systemctl ${action} -- ${service.unit}`,
          go: `${verb(action)} it`,
          onGo: () => runService(action, service),
          onCancel: () => readAgain(),
        }),
      );
    }

    function act(action, service) {
      if (service.carries_page && (action === "stop" || action === "restart" || action === "disable")) {
        askFirst(action, service);
        return;
      }
      runService(action, service);
    }

    for (const service of services.filter((entry) => entry.active === "failed")) {
      view.append(failedPanel(service, act));
    }

    const rows = el("section", { class: "panel rows" });
    view.append(rows);

    function actionsFor(service) {
      const wrap = el("span", {
        class: "end",
        style: "display:flex;gap:6px;flex-wrap:wrap;justify-content:flex-end",
      });
      if (service.active === "active") {
        wrap.append(
          button("Restart", { onPress: () => act("restart", service) }),
          button("Stop", { onPress: () => act("stop", service) }),
        );
      } else {
        wrap.append(button("Start", { onPress: () => act("start", service) }));
      }
      if (service.enabled === "enabled") {
        wrap.append(button("Disable", { onPress: () => act("disable", service) }));
      } else if (service.enabled === "disabled") {
        wrap.append(button("Enable", { onPress: () => act("enable", service) }));
      }
      return wrap;
    }

    function render() {
      const wanted = filter.text.trim().toLowerCase();
      const shown = services.filter((service) => {
        if (service.active === "failed") return false;
        if (filter.state !== "all" && category(service) !== filter.state) return false;
        if (!wanted) return true;
        return (
          service.unit.toLowerCase().includes(wanted) ||
          (service.description || "").toLowerCase().includes(wanted)
        );
      });
      rows.replaceChildren();
      if (shown.length === 0) {
        const words =
          filter.state === "failed"
            ? "The failed services are in the panels above."
            : "Nothing matches these filters.";
        rows.append(
          el("div", { class: "r need" }, el("div", null, el("span", { class: "dim" }, words))),
        );
        return;
      }
      for (const service of shown) {
        const enabled = enabledWords(service);
        rows.append(
          el(
            "div",
            { class: "r sv" },
            el(
              "div",
              null,
              el("strong", null, service.unit),
              el("small", null, service.description || ""),
            ),
            stateWords(service),
            el("span", { class: "dim hp" }, enabled),
            actionsFor(service),
          ),
        );
      }
    }

    render();
    return view;
  },

  leave() {},
};
