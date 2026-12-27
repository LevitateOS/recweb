// What the page asks the server. Every failure is a Refusal.
//
// The exports the pages use are the ones of docs/how-it-works.md 2.5: ask, askAsAdmin,
// change, follow, stop, runs and openTerminal. The session calls (hello,
// signIn, signOut, adminOn, adminOff) belong to the frame; automatic(), onNeedsAdmin(),
// onOffline() and onSignedOut() are how the frame marks a read the page makes
// by itself, how a change meets "administrator access is needed", and how it
// hears that the server went away or the session ended.

export class Refusal extends Error {
  constructor(kind, text, command, code, status) {
    text = typeof text === "string" ? text.replace(/\u001b\[[0-9;]*[A-Za-z]/g, "") : text;
    super(text || kind || "That did not work");
    this.name = "Refusal";
    this.kind = kind;
    this.text = text;
    this.command = command;
    this.code = code;
    // The HTTP status, when the server answered at all.
    this.status = status;
  }
}

// The frame registers these. Both are optional: a page used without the frame
// (a check) still gets its Refusals.
let adminQuestion = null;
let goneNotice = null;
let signedOutNotice = null;

// The frame's password question. It resolves once administrator access is on
// and rejects with Refusal("cancelled") when the person turns it down.
export function onNeedsAdmin(question) {
  adminQuestion = question;
}

// The frame's "the server stopped answering" notice.
export function onOffline(notice) {
  goneNotice = notice;
}

// The frame's "your session ended": the server answered 401 to a request that
// is not a sign-in.
export function onSignedOut(notice) {
  signedOutNotice = notice;
}

let auto = 0;

// Run `work` with the reads it makes (ask, runs, hello) marked as the page's
// own (X-Recweb-Auto), so that they do not count as use of administrator
// access. A change or a stop is never marked, and ask(op, args, {auto}) says
// it outright for one request.
export async function automatic(work) {
  auto += 1;
  try {
    return await work();
  } finally {
    auto -= 1;
  }
}

function kindOf(status) {
  switch (status) {
    case 400:
      return "bad-request";
    case 401:
      return "bad-password";
    case 403:
      return "not-allowed";
    case 404:
    case 410:
      return "gone";
    case 409:
      return "refused";
    default:
      return "failed";
  }
}

function wordsOf(status) {
  switch (status) {
    case 400:
      return "The request was not understood.";
    case 401:
      return "You are not signed in.";
    case 403:
      return "That is not allowed.";
    case 404:
    case 410:
      return "It is no longer there.";
    case 409:
      return "It was refused.";
    default:
      return `The server answered ${status}.`;
  }
}

function failureOf(value, status) {
  const body = value && typeof value === "object" ? value : {};
  const error = body.error && typeof body.error === "object" ? body.error : body;
  const kind = typeof error.kind === "string" ? error.kind : kindOf(status);
  let text = typeof error.text === "string" ? error.text : "";
  // recfirewall's errors name their sentence `message`, and say what next.
  if (!text && typeof error.message === "string") text = error.message;
  if (!text && typeof body.error === "string") text = body.error;
  if (!text && typeof value === "string" && value.trim()) text = value.trim();
  if (!text) text = wordsOf(status);
  const refusal = new Refusal(
    kind,
    text,
    typeof error.command === "string" ? error.command : undefined,
    typeof error.code === "number" ? error.code : undefined,
    status,
  );
  if (Array.isArray(error.next)) refusal.next = error.next;
  return refusal;
}

// A 401 anywhere but the sign-in and the password of administrator access
// means the session is gone (the server was restarted, or it timed out).
function endedSession(status, path) {
  return status === 401 && path !== "/api/sign-in" && path !== "/api/admin";
}

function signedOut() {
  if (signedOutNotice) signedOutNotice();
  return new Refusal("signed-out", "Your session has ended. Sign in again.", undefined, undefined, 401);
}

// How many requests the person's own presses and reads have under way. A page
// is not read again by itself while there is one.
let inflight = 0;

export function pending() {
  return inflight;
}

async function request(method, path, body, marked = false) {
  const headers = { Accept: "application/json" };
  const init = {
    method,
    credentials: "same-origin",
    cache: "no-store",
    headers,
  };
  if (body !== undefined) {
    headers["Content-Type"] = "application/json";
    init.body = JSON.stringify(body);
  }
  if (marked) headers["X-Recweb-Auto"] = "1";

  if (!marked) inflight += 1;
  let response;
  let text = "";
  try {
    try {
      response = await fetch(path, init);
    } catch {
      if (goneNotice) goneNotice();
      throw new Refusal("gone", "The server did not answer.");
    }
    try {
      text = await response.text();
    } catch {
      text = "";
    }
  } finally {
    if (!marked) inflight -= 1;
  }
  let value = text;
  const type = response.headers.get("content-type") || "";
  if (text && (type.includes("json") || /^\s*[[{]/.test(text))) {
    try {
      value = JSON.parse(text);
    } catch {
      // The operation answered text; keep it as it came.
    }
  } else if (!text) {
    value = null;
  }

  if (endedSession(response.status, path)) throw signedOut();
  if (!response.ok) throw failureOf(value, response.status);
  if (value && typeof value === "object" && value.error) {
    throw failureOf(value, response.status);
  }
  return value;
}

async function withAdmin(work) {
  try {
    return await work();
  } catch (error) {
    if (!(error instanceof Refusal) || error.kind !== "needs-admin" || !adminQuestion) {
      throw error;
    }
    await adminQuestion();
    return await work();
  }
}

// An operation that changes nothing: its answer, or a Refusal.
export async function ask(op, args, options) {
  const query = encodeURIComponent(JSON.stringify(args || {}));
  const marked = options && options.auto !== undefined ? options.auto : auto > 0;
  return request("GET", `/api/op/${encodeURIComponent(op)}?args=${query}`, undefined, marked);
}

// The same for one only the administrator may ask: it asks for the password
// first where a change would. The person pressed for it, so it is not marked.
export async function askAsAdmin(op, args) {
  return withAdmin(() => ask(op, args, { auto: false }));
}

// An operation that changes something: its answer, or {run: id}, or a Refusal.
export async function change(op, args) {
  return withAdmin(() => request("POST", `/api/op/${encodeURIComponent(op)}`, args || {}));
}

// Follow a run from line `from`; onLine gets each line. Resolves with its end.
// `signal` is optional: it ends the read when the page that asked goes away.
// `onOpen` is optional: it is called when the server has answered.
export async function follow(id, from, onLine, signal, onOpen) {
  const url = `/api/runs/${encodeURIComponent(id)}/follow?from=${encodeURIComponent(from || 0)}`;
  let response;
  try {
    response = await fetch(url, {
      credentials: "same-origin",
      cache: "no-store",
      headers: { Accept: "text/event-stream" },
      signal,
    });
  } catch (error) {
    if (error && error.name === "AbortError") throw error;
    if (goneNotice) goneNotice();
    throw new Refusal("gone", "The server did not answer.");
  }
  if (!response.ok) {
    let value = "";
    try {
      value = await response.text();
    } catch {
      value = "";
    }
    if (endedSession(response.status, url)) throw signedOut();
    throw failureOf(parseJson(value) ?? value, response.status);
  }
  if (!response.body) {
    throw new Refusal("gone", "This browser cannot follow a run.");
  }

  if (onOpen) onOpen();
  const reader = response.body.getReader();
  // An abort ends the read at once, even where the fetch signal does not
  // reach the body's reader by itself.
  const onAbort = () => {
    try {
      reader.cancel();
    } catch {
      // The stream is going anyway.
    }
  };
  if (signal) {
    if (signal.aborted) onAbort();
    else signal.addEventListener("abort", onAbort, { once: true });
  }
  const decoder = new TextDecoder();
  let buffer = "";
  let carryReturn = false;
  let end = null;
  try {
    while (!end) {
      const { value, done } = await reader.read();
      if (done) break;
      let chunk = decoder.decode(value, { stream: true });
      if (carryReturn) {
        chunk = `\r${chunk}`;
        carryReturn = false;
      }
      // A \r at the very end of a chunk may be the first half of \r\n: hold it.
      if (chunk.endsWith("\r")) {
        chunk = chunk.slice(0, -1);
        carryReturn = true;
      }
      buffer += chunk.replace(/\r\n?/g, "\n");

      let cut = buffer.indexOf("\n\n");
      while (cut >= 0) {
        const block = buffer.slice(0, cut);
        buffer = buffer.slice(cut + 2);
        const message = parseEvent(block);
        if (message) {
          const value = parseJson(message.data);
          if (message.name === "line") {
            if (value && typeof value === "object") onLine(value);
          } else if (message.name === "end") {
            end = value && typeof value === "object" ? value : {};
            break;
          }
        }
        cut = buffer.indexOf("\n\n");
      }
    }
  } finally {
    if (signal) signal.removeEventListener("abort", onAbort);
    try {
      await reader.cancel();
    } catch {
      // The stream is going anyway.
    }
  }
  // A cancelled reader looks like an ordinary end; the page asked for this one.
  if (signal && signal.aborted) {
    throw signal.reason instanceof Error
      ? signal.reason
      : new DOMException("The follow was ended.", "AbortError");
  }
  if (end) return end;
  throw new Refusal("gone", "The run is no longer being followed.");
}

function parseEvent(block) {
  let name = "message";
  const data = [];
  for (const line of String(block).split("\n")) {
    if (!line || line.startsWith(":")) continue;
    const colon = line.indexOf(":");
    const field = colon < 0 ? line : line.slice(0, colon);
    let value = colon < 0 ? "" : line.slice(colon + 1);
    if (value.startsWith(" ")) value = value.slice(1);
    if (field === "event") name = value;
    else if (field === "data") data.push(value);
  }
  if (!data.length) return null;
  return { name, data: data.join("\n") };
}

function parseJson(text) {
  if (typeof text !== "string" || !text.trim()) return null;
  try {
    return JSON.parse(text);
  } catch {
    return null;
  }
}

// Ask a run to stop.
export async function stop(id) {
  return withAdmin(() => request("POST", `/api/runs/${encodeURIComponent(id)}/stop`));
}

// Every run this person may see, newest first.
export async function runs() {
  return request("GET", "/api/runs", undefined, auto > 0);
}

// The terminal's WebSocket. Binary both ways is the terminal itself; text is
// the control JSON of docs/how-it-works.md 2.4.
export function openTerminal() {
  const scheme = location.protocol === "https:" ? "wss:" : "ws:";
  const socket = new WebSocket(`${scheme}//${location.host}/api/terminal`);
  socket.binaryType = "arraybuffer";
  return socket;
}

// ---- The session, for the frame -------------------------------------------

export async function hello() {
  return request("GET", "/api/hello", undefined, auto > 0);
}

export async function signIn(user, password) {
  return request("POST", "/api/sign-in", { user, password });
}

export async function signOut() {
  return request("POST", "/api/sign-out");
}

export async function adminOn(password) {
  return request("POST", "/api/admin", { password });
}

export async function adminOff() {
  return request("POST", "/api/admin/off");
}
