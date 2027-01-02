# recweb

The web console of EmberOS: look after your server from a browser, on a computer or a phone. Install and update software, prepare the next version of the system and go back if it fails, and see services, logs, disks and the network. There is a terminal too.

recweb does its work through the system's own commands ([Recipe](https://github.com/LevitateOS/recipe), [recab](https://github.com/LevitateOS/recab), [recupdate](https://github.com/LevitateOS/recupdate) and, where it is installed, [recfirewall](https://github.com/LevitateOS/recfirewall), with `systemctl` and `journalctl` for services and logs), so the browser and the command line agree. It has no AI in it and loads nothing from other websites.

EmberOS installs it by default, as the package `web-console`. On LevitateOS and AcornOS you can build it (OpenRC init script: `data/recweb.openrc`), but no default desktop package is offered.

## Opening it on EmberOS

recweb waits on port 9090, which the firewall keeps closed. The safest way in is an SSH tunnel from your own computer:

```sh
ssh -L 9090:localhost:9090 you@your-server
```

Then open <https://localhost:9090> and sign in with your own account on the server (not root). recweb makes its own certificate, so the browser warns the first time.

## Get and build it

recweb is built inside the LevitateOS repository, with the crates it shares:

```sh
git clone --recurse-submodules https://github.com/LevitateOS/LevitateOS.git
cd LevitateOS
cargo build --release -p recweb
```

You need Rust 1.93 or newer and a C compiler. The program is `target/release/recweb`; the systemd and firewalld files are in `data/`. To look at the pages on your own computer without installing anything, see [`--dev`](#--dev). Which process has which rights, and what they say to each other, is in [docs/how-it-works.md](docs/how-it-works.md).

## What it does

- **Recipe** — browse the recipes in the added sources and read a recipe, install, update and remove
  software for yourself or for everyone, see the marks for updates and newer
  upstream versions, update everything at once, manage sources, and see what
  the store holds and what was done to it.
- **A and B** (`recab`) — the two root partitions: the one in use, which is
  locked, and the open one, which takes the changes. The page says how they
  differ since they were last the same, change by change, files changed by hand
  included, and offers what fits: restart into the other one to try its changes,
  copy the booted one into it, keep, put a release in, and the settings both use.
  **Copy** keeps what the other one has of its own and asks only about what both
  changed. Before a start of an older one it lists what would be missing.
- **Updater** (`recupdate`, one-root systems) — the installed release, the
  daily check's answer, checking, installing, finishing an interrupted or only
  partly installed release and restarting.
- **The server** — overview, services, logs, disks, network, and a terminal in
  the browser.
- **Firewall** (`recfirewall`) — what may reach this computer, from where and
  why; opening and closing a port, each shown before it is done; and why a
  device cannot connect.
- Every change is a run with its own folder: plan and progress, Stop, the
  output, and the result. Following a run reads that folder, so a run survives
  the browser being closed, recweb being stopped and the next start of recweb.

There is no AI agent built in. "Copy for agent" copies text; it does nothing
else.

## Signing in

recweb links no PAM, so it asks the system's own `su` from an account with no
rights: the password is written only after `Password: ` was seen, the session
starts as the person who typed it, and an account without a password or whose
password has expired is refused. Root may not sign in. What cannot be done
this way — changing an expired password, a second factor — is said in the
message; the person can use SSH. An account without a password is refused in
the words of a wrong password; the journal has the reason.

Every refusal takes four seconds, whatever the reason. From one address (for
IPv6, one /64) an account is tried once at a time, four accounts at once; 32 in
all. recweb itself locks no account, but the system does: after five wrong
passwords, also when they were typed at recweb, an account is locked for 15
minutes.

**Administrator access** is the second, one-time question in the top bar. It
starts root's helper through `sudo -k -S`, and from then on changes for the
whole system run as root without asking again, until it is turned off, the
person signs out, or 15 minutes pass without a request the person made.
Reading pages and changing your own software keep running as you. sudo decides
who may have it: an account sudo refuses can still sign in and is told why. It
works with sudo-rs (LevitateOS, EmberOS) and with the C sudo.

## Running

```sh
# Through systemd: the first connection starts it and it stops when idle.
systemctl enable --now recweb.socket

# Standalone
recweb --bind 0.0.0.0:9090

# A preview on loopback, no sign-in, naming stand-in programs (see below)
recweb --dev --bind 127.0.0.1:9090
```

It must not run as root, with or without `--dev`. HTTPS is used on every
address except loopback. The certificate is `/var/lib/recweb/server.crt` and
`server.key`; without one, recweb makes one for the host name and its
addresses, valid for two years. It looks at it when it starts: one it made
itself is made again when less than a week is left (if the new one cannot be
written, the old one stays in use) or when it cannot be read;
one that an administrator put there is never replaced, only reported. Plain
HTTP on the TLS port answers with a redirect.

`--idle-exit-secs N` ends it after N seconds with nobody signed in and no open
connection. Runs do not keep it alive: they do not need it. The installed
service uses 900.

### `--dev`

Loopback and plain HTTP only. It starts `recweb session --dev` as whoever runs
it, so there is no sign-in, and prints one address with a random token; that
address sets the cookie, and without it nothing is answered. Administrator
access starts `$RECWEB_ADMIN_HELPER recweb session --root --dev`, which need
not be root. These name the stand-in programs and facts; only with `--dev`:

| Variable | What it names |
| --- | --- |
| `RECWEB_RECIPE` | the `recipe` program |
| `RECWEB_RECAB` | the `recab` program |
| `RECWEB_RECUPDATE` | the `recupdate` program |
| `RECWEB_REBOOT` | the restart program |
| `RECWEB_RECFIREWALL` | the `recfirewall` program |
| `RECWEB_RECBOOT` | the `recboot` program |
| `RECWEB_ADMIN_HELPER` | what runs root's helper instead of `sudo` |
| `RECWEB_AB` | `1`: two roots, `0`: one, unset: decide from recab's markers |
| `RECWEB_RECIPE_STORE` | the store the `--package-root` reads use |
| `RECWEB_RECUPDATE_STATE` | where `available.json` is |
| `RECWEB_RELEASE_FILE` | the release file the system was built from |
| `RECWEB_RUNS` | where root's runs live in development |

To open it from a checkout, on a computer where recweb is not installed, with
the real Recipe and your own software (run it in the LevitateOS folder):

```sh
cargo build -p recweb -p levitate-recipe && RECWEB_RECIPE=$PWD/target/debug/recipe target/debug/recweb --dev --bind 127.0.0.1:9090
```

It prints the address to open. Without `RECWEB_ADMIN_HELPER`, turning on
administrator access there starts root's helper as you, so that nothing for
the whole system can be changed.

The stand-ins are `tools/gui/recipe/fixtures/recipe`, `tools/gui/recab/fixtures/recab`
(and its `reboot`; its first lines list every state it can play) and
`tools/gui/updater/fixtures/recupdate`. Leave `RECWEB_ADMIN_HELPER` unset with
them: root's helper then runs as you and starts the same stand-ins.

## Sessions and runs

A session is in memory and ends by signing out, after 12 hours, or when its
helper ends. The cookie is 32 random bytes, `HttpOnly; SameSite=Strict`, and
`Secure` except on loopback. Every `POST` and the terminal's WebSocket must
carry an `Origin` equal to the host asked for. On loopback only `localhost`,
`127.0.0.1` and `[::1]` are answered, on any port, so an SSH tunnel works and
another name pointed at the machine does not.

A run (`recweb run`) gets its task as one JSON line, makes its folder, detaches
into its own session and writes:

| File | Holds |
| --- | --- |
| `run.json` | what it is, the command as it is shown, who started it, and a lock while it lives |
| `output.jsonl` | one line per line of the command: its JSON events, and everything else as text |
| `end.json` | the exit code or signal and the command's answer |
| `control` | a socket for Stop |

Root's runs are in `/var/lib/recmcp-runs/`, a person's in
`~/.local/state/recmcp/runs/`. The newest 50 are kept. A run with no
`end.json` and no lock was cut off; the page says so rather than guessing how
it ended. Stopping closes the command's standard input (and sends it `TERM`
for a person's own run), so the command stops at its next safe point. The
systemd unit has `KillMode=process`, so stopping recweb leaves runs alone.

## The terminal

A pseudo-terminal in the person's helper: the login shell of the account, as a
login shell in the home folder, in xterm.js over a WebSocket. It is the
person's own shell; administrator access does not reach it, so `sudo` is typed
there as in any terminal. Leaving the page ends the shell.

## Files

| Path | What |
| --- | --- |
| `src/server/` | HTTP, TLS, assets, signing in, routing (`router.rs`), `/ui/ping`, and the `/terminal/ws` WebSocket |
| `src/html.rs` | XSS-safe HTML escaping, formatters, and reusable UI components |
| `src/ui/` | HTMX-native server-rendered pages and fragment handlers (Recipe, A/B, Updater, Overview, Services, Logs, Disks, Network, Firewall, Terminal, Runs) |
| `src/session.rs`, `src/admin.rs` | the person's helper and root's helper |
| `src/ops.rs` | the list of operations a server offers; the rows themselves are in `../recmcp/src/ops.rs` and `../recmcp/src/ops/` (Recipe's, and with the feature `system` recab's, releases, services, logs, disks, the network and the firewall) |
| `src/wire.rs` | the JSON lines between the processes; a run is `../recmcp/src/run.rs` |
| `web/` | minimal static assets (`server.css`, `recweb.js`, `terminal.js`); shared design tokens (`/style.css`) come from `../recmcp/web/` |
| `web/vendor/`, `web/fonts/` | HTMX, `htmx-ext-sse`, xterm.js with its fit add-on, Noto Sans and Noto Sans Mono, with their licences |
| `data/` | the systemd socket and service, the sysusers entry, and the firewalld service `recweb` |

## Licence

MIT or Apache-2.0, as you choose ([LICENSE-MIT](LICENSE-MIT), [LICENSE-APACHE](LICENSE-APACHE)). The fonts and xterm.js keep their own licences.
