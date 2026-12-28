// Minimal xterm.js WebSocket bridge mounted only while the Terminal page is active.

import { Terminal } from "/vendor/xterm.mjs";
import { FitAddon } from "/vendor/addon-fit.mjs";

let socket = null;
let terminal = null;
let fit = null;
let observer = null;
let busy = false;
let ended = false;

function themeColors() {
  const root = document.getElementById("rw-root");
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

function setStatus(text) {
  const el = document.getElementById("status-said");
  if (el) el.textContent = text;
}

function showNote(text, tone) {
  const note = document.getElementById("term-note");
  if (!note) return;
  note.textContent = text;
  note.className = tone || "dim";
  note.hidden = !text;
}

function warnBeforeUnload(event) {
  if (!busy) return;
  event.preventDefault();
  event.returnValue = "";
}

function sendSize() {
  if (!socket || socket.readyState !== WebSocket.OPEN || !terminal) return;
  socket.send(JSON.stringify({ cols: terminal.cols, rows: terminal.rows }));
}

function setCloseDisabled(disabled) {
  const btn = document.querySelector("[data-term-close]");
  if (btn) btn.disabled = disabled;
}

function shellEnded(text) {
  ended = true;
  busy = false;
  setStatus("");
  showNote(text, "dim");
  setCloseDisabled(true);
  window.removeEventListener("beforeunload", warnBeforeUnload);
}

function onText(raw) {
  let msg = null;
  try {
    msg = JSON.parse(raw);
  } catch {
    return;
  }
  if (!msg || typeof msg !== "object") return;
  if (typeof msg.busy === "boolean") {
    busy = msg.busy;
    if (busy) {
      showNote("A program is running in this shell. Leaving this page ends it.", "warn");
      window.addEventListener("beforeunload", warnBeforeUnload);
    } else {
      window.removeEventListener("beforeunload", warnBeforeUnload);
      if (!ended) showNote("", "");
    }
    setStatus(busy ? "A program is running in this shell" : "A shell is open");
    return;
  }
  if (typeof msg.end === "number") {
    shellEnded(msg.text || `The shell ended with code ${msg.end}.`);
  }
}

export function isBusy() {
  return busy;
}

export function confirmLeave(onLeave) {
  const askSlot = document.getElementById("term-ask");
  if (!askSlot) {
    onLeave();
    return;
  }
  const panel = document.createElement("section");
  panel.className = "panel open";
  const h2 = document.createElement("h2");
  h2.textContent = "Leave the terminal?";
  const p = document.createElement("p");
  p.textContent = "A program is running in this shell. Leaving this page ends the shell, and the program with it.";
  const row = document.createElement("div");
  row.className = "row";
  const stay = document.createElement("button");
  stay.className = "b p";
  stay.type = "button";
  stay.textContent = "Stay here";
  stay.addEventListener("click", () => {
    askSlot.replaceChildren();
    if (terminal) terminal.focus();
  });
  const leave = document.createElement("button");
  leave.className = "b";
  leave.type = "button";
  leave.textContent = "Leave and end it";
  leave.addEventListener("click", () => {
    askSlot.replaceChildren();
    unmount();
    onLeave();
  });
  row.append(stay, leave);
  panel.append(h2, p, row);
  askSlot.replaceChildren(panel);
  stay.focus();
}

export function unmount() {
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
      // Already closed.
    }
  }
  if (terminal) {
    try {
      terminal.dispose();
    } catch {
      // Already disposed.
    }
    terminal = null;
  }
  fit = null;
  busy = false;
  ended = false;
  window.removeEventListener("beforeunload", warnBeforeUnload);
}

export function close() {
  if (ended) return;
  ended = true;
  busy = false;
  if (socket) {
    const closing = socket;
    socket = null;
    try {
      closing.close();
    } catch {
      // Already closed.
    }
  }
  window.removeEventListener("beforeunload", warnBeforeUnload);
  setStatus("");
  showNote("The shell was closed.", "dim");
  setCloseDisabled(true);
}

export function restart() {
  const host = document.getElementById("term-box");
  unmount();
  if (host) host.replaceChildren();
  mount();
}

export function mount() {
  const host = document.getElementById("term-box");
  if (!host || terminal) return;
  ended = false;
  busy = false;
  setCloseDisabled(false);
  showNote("", "");
  setStatus("A shell is open");

  terminal = new Terminal({
    fontFamily: '"Noto Sans Mono", ui-monospace, monospace',
    fontSize: 13,
    cursorBlink: true,
    theme: themeColors(),
  });
  fit = new FitAddon();
  terminal.loadAddon(fit);
  terminal.open(host);
  terminal.onData((data) => {
    if (!socket || socket.readyState !== WebSocket.OPEN) return;
    socket.send(new TextEncoder().encode(data));
  });

  const scheme = location.protocol === "https:" ? "wss:" : "ws:";
  const current = new WebSocket(`${scheme}//${location.host}/api/terminal`);
  socket = current;
  current.binaryType = "arraybuffer";
  const ready = () => {
    if (socket !== current || !fit || !terminal) return;
    try {
      fit.fit();
    } catch {
      // Container may not be laid out yet.
    }
    sendSize();
    terminal.focus();
  };
  current.onopen = ready;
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
      // Hidden page has no size.
    }
    sendSize();
  });
  observer.observe(host);
}
