// The person's own shell, xterm.js over the socket. Brief 6.
//
// The shell runs as the person who signed in. Administrator access does not
// reach it: `sudo` there asks for the password again. Leaving the page ends the
// shell, so the page says so while a program is running in it.

import { Terminal } from "/vendor/xterm.mjs";
import { FitAddon } from "/vendor/addon-fit.mjs";
import { openTerminal } from "../api.js";
import { el } from "../kit/dom.js";
import { setStatus } from "../kit/frame.js";
import { button } from "../kit/panel.js";

let socket = null;
let terminal = null;
let fit = null;
let observer = null;
let host = null;
let note = null;
let closeButton = null;
let busy = false;
let ended = false;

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

function look() {
  const root = document.querySelector(".rw");
  const style = root ? getComputedStyle(root) : null;
  const read = (name, fallback) => {
    const value = style ? style.getPropertyValue(name).trim() : "";
    return value || fallback;
  };
  return {
    background: read("--sunken", "#140C0D"),
    foreground: read("--text", "#F2EEE4"),
    cursor: read("--accent", "#E4C0BE"),
    selectionBackground: read("--rule", "#4F383B"),
  };
}

function warnLeaving(event) {
  if (!busy) return;
  event.preventDefault();
  event.returnValue = "";
}

function showNote(text, tone) {
  if (!note) return;
  note.textContent = text;
  note.className = tone || "dim";
  note.style.display = text ? "" : "none";
}

function stopShell() {
  if (observer) {
    observer.disconnect();
    observer = null;
  }
  if (socket) {
    const closing = socket;
    socket = null;
    try {
      closing.close();
    } catch {
      // It was already gone.
    }
  }
  if (terminal) {
    try {
      terminal.dispose();
    } catch {
      // It was already disposed.
    }
    terminal = null;
  }
  fit = null;
  busy = false;
  ended = false;
  window.removeEventListener("beforeunload", warnLeaving);
  setStatus("");
}

function sendSize() {
  if (!socket || socket.readyState !== WebSocket.OPEN || !terminal) return;
  socket.send(JSON.stringify({ cols: terminal.cols, rows: terminal.rows }));
}

function shellEnded(text) {
  ended = true;
  busy = false;
  setStatus("");
  showNote(text, "dim");
  if (closeButton) closeButton.disabled = true;
  window.removeEventListener("beforeunload", warnLeaving);
}

function onText(raw) {
  let message = null;
  try {
    message = JSON.parse(raw);
  } catch {
    return;
  }
  if (!message || typeof message !== "object") return;
  if (typeof message.busy === "boolean") {
    busy = message.busy === true;
    if (busy) {
      showNote("A program is running in this shell. Leaving this page ends it.", "warn");
      window.addEventListener("beforeunload", warnLeaving);
    } else {
      window.removeEventListener("beforeunload", warnLeaving);
      if (!ended) showNote("", "");
    }
    setStatus(busy ? "A program is running in this shell" : "A shell is open");
    return;
  }
  if (typeof message.end === "number") {
    shellEnded(`The shell ended with code ${message.end}.`);
  }
}

function startShell() {
  if (!host) return;
  ended = false;
  busy = false;
  if (closeButton) closeButton.disabled = false;
  showNote("", "");
  setStatus("A shell is open");

  terminal = new Terminal({
    fontFamily: '"Noto Sans Mono", ui-monospace, monospace',
    fontSize: 13,
    cursorBlink: true,
    theme: look(),
  });
  fit = new FitAddon();
  terminal.loadAddon(fit);
  terminal.open(host);
  terminal.onData((data) => {
    if (!socket || socket.readyState !== WebSocket.OPEN) return;
    socket.send(new TextEncoder().encode(data));
  });

  const current = openTerminal();
  socket = current;
  current.binaryType = "arraybuffer";
  const ready = () => {
    if (socket !== current || !fit || !terminal) return;
    try {
      fit.fit();
    } catch {
      // The box may not have been laid out yet; the observer below fits again.
    }
    sendSize();
    terminal.focus();
  };
  current.onopen = ready;
  if (current.readyState === WebSocket.OPEN) ready();
  current.onmessage = (event) => {
    if (socket !== current || !terminal) return;
    if (typeof event.data === "string") {
      onText(event.data);
      return;
    }
    if (event.data instanceof ArrayBuffer) {
      terminal.write(new Uint8Array(event.data));
      return;
    }
    if (event.data && typeof event.data.arrayBuffer === "function") {
      event.data.arrayBuffer().then((buffer) => {
        if (terminal) terminal.write(new Uint8Array(buffer));
      });
    }
  };
  current.onclose = () => {
    if (socket !== current) return;
    socket = null;
    if (!ended) shellEnded("The connection to the shell ended.");
  };
  current.onerror = () => {};

  observer = new ResizeObserver(() => {
    if (!fit) return;
    try {
      fit.fit();
    } catch {
      // A hidden page has no size; the next change fits again.
    }
    sendSize();
  });
  observer.observe(host);

  window.addEventListener("beforeunload", warnLeaving);
  requestAnimationFrame(() => {
    if (!fit || !terminal) return;
    try {
      fit.fit();
    } catch {
      // As above.
    }
    sendSize();
    terminal.focus();
  });
}

function closeShell() {
  if (ended) return;
  ended = true;
  busy = false;
  if (socket) {
    const closing = socket;
    socket = null;
    try {
      closing.close();
    } catch {
      // It was already gone.
    }
  }
  window.removeEventListener("beforeunload", warnLeaving);
  setStatus("");
  showNote("The shell was closed.", "dim");
  if (closeButton) closeButton.disabled = true;
}

export const page = {
  path: "/terminal",

  async read() {
    return {};
  },

  draw() {
    stopShell();
    const view = stack();
    const openButton = button("New shell", {
      onPress: () => {
        if (host) host.replaceChildren();
        stopShell();
        if (host) {
          try {
            startShell();
          } catch (error) {
            showNote(error?.text || "The shell could not be opened.", "bad");
          }
        }
      },
    });
    closeButton = button("Close", { onPress: () => closeShell() });
    view.append(
      head(
        "Terminal",
        "This is your own shell, as you signed in. Administrator access does not reach it: use sudo here.",
        [openButton, closeButton],
      ),
    );
    note = el("p", null, "");
    note.style.display = "none";
    host = el("div", {
      class: "terminal",
      style:
        "height:min(70vh,560px);min-height:320px;padding:6px;border:1px solid var(--hair);border-radius:4px;background:var(--sunken);overflow:hidden",
    });
    view.append(note, host);
    try {
      startShell();
    } catch (error) {
      showNote(error?.text || "The shell could not be opened.", "bad");
    }
    return view;
  },

  leave() {
    stopShell();
    host = null;
    note = null;
    closeButton = null;
  },
};
