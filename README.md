# recweb

The web console for **EmberOS**, **LevitateOS** and **AcornOS**: the desktop
apps' pages in a browser, plus the pages a server needs. It runs a fixed list
of `recipe`, `recab` and `recupdate` operations, shows their JSON, plays their
machine events and streams their output. It decides nothing about software,
roots or releases: what a page cannot get from a command, the command learns.

What it must do is in [`REQUIREMENTS.md`](REQUIREMENTS.md), how it is built is
in [`PLAN.md`](PLAN.md), and the screens are in [`design/`](design) (open
`design/Main.html`). The desktop apps in `tools/gui` are the specification of
the wording and of the commands; the requirements win where they disagree.

## What it does

- **Recipe** — browse the catalog and read a recipe, install, update and remove
  software for yourself or for everyone, see the marks for updates and newer
  upstream versions, update everything at once, manage sources, and see what
  the store holds and what was done to it.
- **A and B** (`recab`) — the two root partitions: the one in use, which is
  locked, and the open one, which takes the changes. The page says how they
  differ since they were last the same, change by change, files changed by hand
  included, and offers what fits: restart into the other one to try its changes,
  copy, undo, combine when each has changes of its own, choose when the older one
  is copied, keep, put a release in, and the settings both use. Before a start of
  an older one it lists what would be missing.
- **Updater** (`recupdate`, one-root systems) — the installed release, the
  daily check's answer, checking, installing, finishing an interrupted or only
  partly installed release and restarting.
- **The server** — overview, services, logs, disks, network and the firewall,
  and a terminal in the browser.
- Every change is a run with its own folder: plan and progress, Stop, the
  output, and the result. Following a run reads that folder, so a run survives
  the browser being closed, recweb being stopped and the next start of recweb.

Recipe copies the running root over the other one by itself before a change, when
the other one is only behind and recab is set to `before-change`. When the other
root lacks something and nothing copies it, Recipe pauses (`other_root_behind`,
exit 21): the run's page says that nothing was changed and what each root has that
the other lacks. The ways on are the ones Recipe's facts allow:

- **Copy first**, where the other root is only behind: `recab copy`, then the same
  change. What that root held is then gone. The change after the copy is started
  by the open page, not by the server: a copy that fails or is stopped, or a
  closed page, leaves it unmade.
- **Combine…**, where both have changes: the page before a combine. The person
  makes the change again after it.
- **Go on without the copy** runs the same change with `--without-copy`. That is
  the row argument `without_copy`, which recmcp's rows take only from a browser
  session of recweb, never from an agent.
- Where neither a copy nor a combine is safe, Recipe's own suggestions and the page
  A and B.

Before a copy, or going on without one, the page reads `recab status` again. When A
and B have changed since, it repeats the plain change, so that Recipe looks afresh;
when recab cannot be read, it starts nothing.

There is no embedded agent and no rule of its own. "Copy for agent" copies
text; it does nothing else.

## Signing in

recweb links no PAM, so it asks the system's own `su` from an account with no
rights: the password is written only after `Password: ` was seen, the session
starts as the person who typed it, and an account without a password or whose
password has expired is refused. Root may not sign in. What cannot be done
this way — changing an expired password, a second factor — is said in the
message; the person can use SSH. An account without a password is refused in
the words of a wrong password; the journal has the reason.

Every refusal takes four seconds, whatever the reason. From one address an
account is tried once at a time, four accounts at once; 32 in all. No account
is ever locked by recweb.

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
itself is made again when less than a week is left or when it cannot be read;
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
| `RECWEB_ADMIN_HELPER` | what runs root's helper instead of `sudo` |
| `RECWEB_AB` | `1`: two roots, `0`: one, unset: decide from recab's markers |
| `RECWEB_RECIPE_STORE` | the store the `--package-root` reads use |
| `RECWEB_RECUPDATE_STATE` | where `available.json` is |
| `RECWEB_RELEASE_FILE` | the release file the system was built from |
| `RECWEB_RUNS` | where root's runs live in development |

To open it from a checkout, on a computer where recweb is not installed, with
the real Recipe and your own software (this is the superproject's folder):

```sh
cargo build -p recweb -p levitate-recipe && RECWEB_RECIPE=$PWD/target/debug/recipe target/debug/recweb --dev --bind 127.0.0.1:9090
```

It prints the address to open. Without `RECWEB_ADMIN_HELPER`, turning on
administrator access there starts root's helper as you, so that nothing for
the whole system can be changed.

`RECIPE_STANDIN_BEHIND` (`behind`, `both` or `unknown`) makes the stand-in recipe
pause as described above. Going on from there needs a stand-in recab whose state
(`RECAB_STANDIN_STATE`) says the same of A and B.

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
| `src/server/` | HTTP, TLS, assets, signing in, the API and the terminals' sockets |
| `src/session.rs`, `src/admin.rs` | the person's helper and root's helper |
| `src/ops.rs` | the list of operations a server offers; the rows themselves are in `../recmcp/src/ops.rs` and `../recmcp/src/ops/` (Recipe's, and with the feature `system` recab's, releases, services, logs, disks and the network) |
| `src/wire.rs` | the JSON lines between the processes; a run is `../recmcp/src/run.rs` |
| `web/` | the page: plain ES modules, no framework and no build step; the kit and Recipe's pages are in `../recmcp/web/` |
| `web/vendor/`, `web/fonts/` | xterm.js with its fit add-on, Noto Sans and Noto Sans Mono, with their licences |
| `data/` | the systemd socket and service, the sysusers entry and the firewall service |

## Licence

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at
your option. The fonts and xterm.js keep their own licences.
