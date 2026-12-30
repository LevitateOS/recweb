# How recweb works

For whoever changes recweb: which process has which rights, and what the processes, the browser and the pages say to each other.

The library recweb shares with [recmcp](https://github.com/LevitateOS/recmcp) holds the operations, the runs and the Recipe pages.

## 1. Who runs as what, and why

```
browser ──HTTPS──> recweb               account "recweb", no rights
                     │ su USER          (one per signed-in browser)
                     ▼
                   recweb session       the person
                     │ sudo             (only while administrator access is on)
                     ▼
                   recweb session --root    root
                     │
                     ▼
                   recweb run           one per change, outlives all of the above
                     └─ recipe / recab / recupdate / ...
```

The part that faces the network has no rights of its own. It passes named operations from a fixed list (section 2.2) down to a helper, which builds the command line. No argument list ever crosses that line. A run that a person's own helper starts runs as that person; one that root's helper starts runs as root.

### Signing in goes through `su`

recweb is built as a static program for the images, and PAM loads its modules at run time, so recweb does not link PAM. `su` asks PAM and starts the session as the person in one step. recweb runs it from the account `recweb`, which has no rights, and `sudo` asks for the password again for administrator access.

- The command is `su -s /bin/sh -c 'exec recweb session' -- NAME`, so the name is never read as an option. NAME matches `[A-Za-z0-9_][A-Za-z0-9_.-]{0,63}`, and `root` is refused.
- The password is written only after `su` printed `Password: `. A helper that says hello before that is ended, and the sign-in is refused: an account without a password cannot sign in.
- The hello must name NAME and a uid other than 0.
- Nothing follows a password until the hello. When `sudo` or `su` asks a second time, the password was wrong, and its input is closed.
- Both run with `LC_ALL=C`, so their messages are the ones recweb reads.
- An account with an expired password, or one whose shell does not let it sign in, is refused with a message. Changing an expired password and a second factor are not possible here; the person can use SSH.

An account of LDAP or SSSD signs in when the system's PAM rules for `su` let it. Its name, home and shell come from `getent`, because a static program reads only `/etc/passwd`.

### What the service must keep

- **The unit must not set `NoNewPrivileges`, or anything that implies it**: no `DynamicUser`, `SystemCallFilter`, `ProtectSystem`, `ProtectHome`, `PrivateTmp`, `PrivateDevices` or `Restrict*`. The helpers would inherit it, and `su`, `sudo` and Recipe would stop working.
- **The listening socket stays with the server.** systemd hands it over without close-on-exec, so recweb sets that at once and removes `LISTEN_FDS`, `LISTEN_PID` and `LISTEN_FDNAMES`.
- **The server, the helpers and runs make themselves non-dumpable** before anything else, so other programs of the same account cannot open their pipes, trace them or read their memory.

### Runs outlive recweb

A change runs in its own process and session (`setsid`), writing to a folder. The service has `KillMode=process`, so stopping recweb leaves runs alone. Whoever opens recweb next reads the folder.

## 2. The protocols

### 2.1 Between the processes

One JSON object per line, over the helper's standard input and output. The types are in `src/wire.rs`, used by both ends.

```
helper, first line   {"hello":1,"user":"mira","uid":1000,"root":false}
ask                  {"id":7,"op":"recipe.installed","args":{"place":"everyone"}}
answer               {"id":7,"ok":{…}}
answer, failed       {"id":7,"error":{"kind":"refused","text":"…","command":"recab copy …","code":21}}
pushed               {"watch":12,"lines":[…]}
```

Besides the operations of 2.2 the helper takes these internal protocol messages from the web server.

| Ask | Answer, then what is pushed |
| --- | --- |
| `admin.on` `{password}`, `admin.off` | `{}` |
| `runs.list` | the `run.json` of each, with `end` when there is one and `running` true while its lock is held. Of `end.answer` only `{"stopped":true}` is listed; `run.follow` carries the whole answer |
| `run.follow` `{id,from,watch}`, `run.unfollow` `{watch}` | `{}`, then `{"watch":N,"lines":[…]}` and at last `{"watch":N,"end":{…}}`. The server picks `watch` for each stream, so two streams that follow one run each get it from their own `from` |
| `run.stop` `{id}` | `{}` |
| `term.open` `{cols,rows}` | `{"term":3}` before anything else about it, then `{"term":3,"data":…}` (base64), `{"term":3,"busy":true}` when another program than the shell has the terminal, `{"term":3,"end":CODE}` |
| `term.write` `{term,data}`, `term.size` `{term,cols,rows}`, `term.close` `{term}` | `{}` |
| `term.ack` `{term,bytes}` | `{}`. So many bytes went to the page. The helper stops reading the shell while more than 256 KiB are on the way, so endless output does not fill memory and Ctrl+C is felt |

`kind` is one of `bad-password`, `not-allowed`, `needs-admin` (also a command's exit 13), `refused` (exit 21), `failed`, `bad-request`, `gone`, and `ask-agent`, which only recmcp uses. `text` is the command's own words whenever it has any.

The person's helper starts root's helper and passes on what needs root. The web server only ever talks to the person's helper. When a helper's standard input ends, it ends, its terminals end, and its runs go on.

### 2.2 The operations

The rows are in recmcp (`src/ops/`); `src/ops.rs` here names the sets recweb offers. Arguments are checked there: a recipe name matches `[a-z0-9._-]{1,128}` with an optional `SOURCE:` before it, and nothing that starts with `-` is accepted as a name, unit, path or address.

*Person* = the person's helper. *Root* = root's helper, else `needs-admin`.
*Best* = root's helper if administrator access is on, else the person's.
*Me / Root* = the person's for `place` `me`, root's for `everyone`. *Me / Best* = the person's for `me`, *Best* for `everyone`.

In the command column, `[x]` is optional and `NAME` stands for the argument of that name. `--system` and `--state-dir` are there for `everyone`.

| Operation | Command | Who | Answer |
| --- | --- | --- | --- |
| `recipe.list` `[place]` | `recipe list --json --package-root /var/lib/recipe` | Person | JSON |
| `recipe.installed` `place` | `recipe [--system] installed --json` | Me / Best | JSON |
| `recipe.updates` `place` | `recipe [--system] updates --json` | Me / Best | JSON |
| `recipe.upstream` `[names]` | `recipe updates --upstream --json [NAME…]` | Person | JSON |
| `recipe.state` `name` | `recipe state NAME --json` | Person | JSON |
| `recipe.storage` | `recipe storage --json` | Person | JSON |
| `recipe.history` `place` | `recipe [--system] history --json` | Me / Best | JSON |
| `recipe.info` `name [place]` | `recipe info NAME --json --package-root …` | Person | JSON |
| `recipe.read` `name [place]` | `recipe info NAME --json …`, then the recipe file it names | Person | text |
| `recipe.install` `place name [keep]` | `recipe [--system] install NAME --machine-events [--keep\|--no-keep] --stop-on-stdin-close` | Me / Root | run |
| `recipe.install-many` `names [keep]` | `recipe install NAME… --machine-events --json [--keep\|--no-keep] --stop-on-stdin-close` | Person | run |
| `recipe.update` `place names [keep]` | `recipe [--system] update NAME… --machine-events [--json] [--keep\|--no-keep] --stop-on-stdin-close` | Me / Root | run |
| `recipe.remove` `place name [only_program]` | `recipe [--system] remove NAME --machine-events [--keep] --stop-on-stdin-close` | Me / Root | run |
| `recipe.remove-many` `names [only_program]` | `recipe remove NAME… --machine-events --json [--keep] --stop-on-stdin-close` | Person | run |
| `recipe.recover` | `recipe --system recover --machine-events` | Root | run, cannot be stopped |
| `recipe.download` `name` | `recipe download NAME --machine-events --stop-on-stdin-close` | Person | run |
| `recipe.build` `name [keep]` | `recipe build NAME --machine-events [--keep\|--no-keep] --stop-on-stdin-close` | Person | run |
| `recipe.cleanup` `[place name what]` | `recipe cleanup [NAME] --machine-events [--downloads\|--build] [--state-dir /var/lib/recipe/system-producer/state] --stop-on-stdin-close` | Me / Root | run |
| `recipe.cleanup-logs` `[place]` | `recipe cleanup --logs [--state-dir /var/lib/recipe/system-producer/state]` | Me / Root | run, cannot be stopped |
| `recipe.remove-image` | `recipe runtime remove` | Person | run, cannot be stopped |
| `recipe.refresh` `[place source]` | `recipe refresh [NAME] --package-root /var/lib/recipe` | Me / Root | run, cannot be stopped |
| `recipe.source-add` `address [branch]` or `folder` | `recipe source add ADDRESS [--branch BRANCH]` or `--path FOLDER`, with `--package-root /var/lib/recipe` | Root | run, cannot be stopped |
| `recipe.source-remove` `name` | `recipe source remove NAME --package-root /var/lib/recipe` | Root | run, cannot be stopped |
| `recab.status` | `recab status --json` | Best | JSON |
| `recab.changes` | `recab changes --json` (compares the files; may take minutes) | Root | JSON |
| `recab.copy-loss` | `recab copy --dry-run --json` | Root | JSON |
| `recab.merge-plan` | `recab merge --dry-run --json` | Root | JSON |
| `recab.compare` | `recab compare --json` (reads both roots; may take minutes) | Root | JSON |
| `recab.copy` `[yes fresh]` | `recab copy [--yes] [--fresh] --machine-events --stop-on-stdin-close` | Root | run |
| `recab.merge` `[take_a take_b]` | `recab merge [--take A ID]… [--take B ID]… --machine-events --stop-on-stdin-close` | Root | run |
| `recab.update` `[reinstall take_a take_b fresh allow_no_unlock]` | `recab update [--reinstall] [--take …]… [--fresh] [--allow-initramfs-without-unlock] --stop-on-stdin-close --json` | Root | run |
| `recab.boot-other` `[cancel\|unchecked\|older]` | `recab boot-other [--cancel\|--unchecked\|--older] --json` | Root | JSON |
| `recab.keep` | `recab keep --json` | Root | JSON |
| `recab.settings-reset` `path` | `recab settings reset PATH` | Root | JSON or text |
| `recab.settings-restore` `name` | `recab settings restore NAME --yes` | Root | JSON or text |
| `recboot.status` | `recboot status --json` | Best | JSON |
| `release.check` | `recupdate check --json` | Person | JSON |
| `release.known` | reads `/var/lib/recupdate/available.json` and `/usr/lib/levitate/release.json` | Person | JSON |
| `release.apply` `[reinstall allow_no_unlock]` | `recupdate apply --json [--reinstall] [--allow-initramfs-without-unlock]` | Root | run, cannot be stopped |
| `system.about` | host name, `/etc/os-release`, one root or two, uptime, memory, load, failed services | Person | JSON |
| `system.who` | every terminal session of the machine, from the login records | Person | JSON |
| `system.restart` | `reboot` | Root | JSON |
| `services.list` | `systemctl list-units` joined with `list-unit-files` | Person | JSON |
| `services.do` `action unit` | `systemctl ACTION -- UNIT`, where `action` is start, stop, restart, enable or disable | Root | JSON |
| `logs.read` `[unit priority since text before after]` | `journalctl --output=json --no-pager …` | Best | JSON |
| `disks.read` | `lsblk --json`, `df` | Person | JSON |
| `network.read` | `ip -j addr`, `ip -j route` | Person | JSON |
| `firewall.read` | `recfirewall state --json` | Best | JSON |
| `firewall.check` `[port from]` | `recfirewall check PORT [--from=ADDRESS] --json` | Best | JSON |
| `firewall.preview` `[action port from why]` | `recfirewall change … --preview --by=person --json` | Person | JSON |
| `firewall.change` `[action port from why preview]` | `recfirewall change … --by=person --json` | Root | JSON |

The types of the arguments: `place` is `"me"` or `"everyone"`. `names` is a list; `name`, `source`, `unit`, `path` are strings; `port` is `"8443/tcp"`; `from` is `"private"`, `"anywhere"`, `"multicast"`, an address or a list of addresses (recfirewall judges it, and says what is missing). `keep` is true, false or absent, and only for `me`: Recipe refuses it with `--system`. `only_program`, `reinstall`, `fresh`, `allow_no_unlock`, `cancel`, `unchecked`, `older` and `preview` are true or absent. `what` is `"downloads"` or `"build"`, and `recipe.cleanup` for everyone takes no `name`. `logs.read`: `priority` is 0 to 7, `since` is in journalctl's own form or `"boot"` for this start-up, `before` or `after` is a cursor, for older or newer lines.

Answers that are a command's JSON pass through unchanged. These are recweb's own:

```
system.about    {"host":"basalt","os":{"id":"emberos","name":"EmberOS","version":"1.0"},"roots":2,"kernel":"…",
                 "uptime_secs":0,"load":[0,0,0],"cpus":4,"memory":{"total":0,"available":0},
                 "swap":{"total":0,"free":0},"failed":["smartd.service"]}
system.who      {"others":[{"user":"mira","line":"pts/1","from":"10.0.0.4","since":0}]}
services.list   {"available":true,"services":[{"unit":"sshd.service","description":"…","active":"active","sub":"running",
                 "enabled":"enabled","carries_page":false}]}
logs.read       {"available":true,"partial":false,"lines":[{"cursor":"…","at":0,"priority":6,"unit":"sshd.service","text":"…"}],"read_to":"…"}
disks.read      {"disks":[…lsblk's tree…],"mounts":[{"source":"…","type":"ext4","target":"/var","size":0,"used":0,"free":0}]}
network.read    {"links":[{"name":"enp1s0","state":"UP","mac":"…","addresses":["10.0.0.2/24"]}],"gateway":"10.0.0.1"}
release.known   {"installed":{…the release file…},"check":{…available.json as `recupdate check --json` writes it…}}
```

`release.known` answers the two files as they are and merges nothing: `installed` is empty when the release file cannot be read, and `check` is absent when no check has written one. The pages read the check's own `available`, `installed`, `automatic` and `channel` fields. An `available` with the installed serial and names in `unfinished` is the installed release, only partly installed: the pages offer "Finish the update".

`system.who` also lists the asking person's own consoles and SSH sessions; a sign-in to recweb is not in it. The firewall's answers and errors are [recfirewall](https://github.com/LevitateOS/recfirewall)'s own. `disks.read` carries `why`, and `network.read` carries `links_why`, when a command failed; a mount's `used` and `free` are left out when `df` could not say.

A command's JSON carries the number of its form, as `schema_version` or `schema`. Each read expects one number, and another one, or none, is an error that names what came.

Sizes are bytes, times are Unix seconds. `logs.read` lists oldest first; `read_to` is the cursor up to which the journal was read, to give as `after` next, also when no line matched (absent for older lines and on AcornOS). The server adds `port_used`, from the request's `Host`, to the arguments of `services.list`, so that the helper can set `carries_page`.

Two roots or one: two when `/usr/lib/recab/immutable` or `/var/lib/recab/installation.json` exists, not by whether `recab` is installed.

### 2.3 A run

`recweb run` gets its task as one JSON line on standard input (title, command, where the events come, whether it can be stopped) from the helper that starts it. It makes the folder, detaches, and prints `{"run":"r-<time>-<random>"}`, or `{"error":"…"}` when the folder or its files cannot be made. The command starts in `/`.

| | Root's runs | A person's runs |
| --- | --- | --- |
| Folder | `/var/lib/recmcp-runs/<id>/`, owned by root, 0755, files 0644, `control` 0600 | `~/.local/state/recmcp/runs/<id>/`, the person only |

| File | Holds |
| --- | --- |
| `run.json` | `id`, `op`, `args`, `title`, `command` (for showing), `user`, `started`, `stoppable`, `by`. Locked (`flock`) while the run lives |
| `output.jsonl` | one line per line of the command: `{"n":12,"at":…,"event":{…}}` for a JSON event, `{"n":13,"at":…,"text":"…"}` for anything else. At most 16 MiB; the stream that goes over it stops there and a line says so. The other stream may write 256 KiB more, and when lines followed, the last line says again that part is missing |
| `end.json` | `code` or `signal`, `ended`, and `answer`: the result the command printed. A command that could not be started ends with code 127 |
| `control` | a socket. `stop` closes the command's standard input; for a person's own run it also sends SIGTERM |

Not under `/run`, which a restart empties, and not under `/var/lib/recweb`, which belongs to the account that faces the network.

No `end.json` and no lock means the run was cut off, for example by a power failure. The pages say that, and do not guess how it ended. The newest 50 are kept.

A run that finished although Stop was pressed shows its real result, and a stopped run is not a failed run. What the events mean is interpreted on the server in `src/ui/runs.rs` and `src/ui/release.rs`.

### 2.4 Between browser and server

Everything needs the session cookie except the static assets and `/sign-in`. Every page and fragment route speaks HTML directly to HTMX; there are no separate JSON API endpoints.

| Route | What |
| --- | --- |
| `GET /sign-in`, `POST /sign-in`, `POST /sign-out` | session sign-in page, form submit, and sign-out |
| `GET /ui/ping` | `200` when signed in, `401` otherwise (used by the offline reconnect check) |
| `GET /ui/poll` | periodic chrome refresh (`X-Recweb-Auto: 1`: running button, access button, update badge) |
| `GET /ui/admin-ask`, `GET /ui/admin-off`, `POST /admin`, `POST /admin/off` | administrator-access modal and replay of the gated action |
| `GET /`, `/installed`, `/browse`, `/browse/list`, `/program/<name>`, `/sources`, `/storage` | Recipe pages and live search/filter fragments |
| `POST /recipe/*`, `POST /sources/*`, `GET /recipe/*-ask`, `GET /sources/remove-ask` | Recipe actions and confirmation pages |
| `GET /roots`, `GET /roots/*`, `POST /roots/*` | A and B (`recab`) status, copy plan, clash picks, settings reset/restore |
| `GET /updater`, `POST /updater/check`, `GET /updater/*-ask`, `POST /updater/apply` | single-root release updates (`recupdate`) |
| `GET /overview`, `/services`, `/services/rows`, `/logs`, `/logs/*`, `/disks`, `/network`, `/firewall`, `/firewall/*`, `/terminal` | server management pages and live fragments |
| `POST /services/do`, `POST /firewall/preview`, `POST /firewall/change`, `POST /system/restart` | server actions |
| `GET /run/<ids>`, `GET /runs/<id>/block`, `GET /runs/<id>/events`, `POST /runs/<ids>/stop` | persistent run views, SSE HTML streaming, fallback polling, and Stop |
| `GET /terminal/ws` | WebSocket: binary both ways is the terminal itself; as text, `{"cols","rows"}` to the server and `{"busy":…}`, `{"end":…}` to the page |

Error responses use 400 (`bad-request`), 401 (not signed in, or a wrong password at sign-in), 403 (`bad-password`, `not-allowed`, `needs-admin`), 404 (unknown route), 405 (wrong method; `Allow` names the right one), 409 (`refused`), 410 (`gone`), or 500, rendered as HTML panels (or the administrator-access modal for `needs-admin`).

Required on the way in: the cookie is `HttpOnly; Secure; SameSite=Strict`, named `recweb_session_PORT` after the port in `Host` (`recweb_session` without one), so that two servers reached on one host name keep their own; each request is answered only with the method of the table above; every `POST` and the WebSocket must carry an `Origin` equal to the host asked for; a request line has at most 8 KiB, the headers 16 KiB, the body 128 KiB, and they arrive within 15 seconds (30 with the body); at most 256 connections are open, and 64 from one address (for IPv6, from one /64). A request without a `Host` is refused. A request the page makes by itself (background polling, live run updates) carries `X-Recweb-Auto: 1` and does not count as use of administrator access. On loopback without TLS the cookie has no `Secure`, and only the hosts `localhost`, `127.0.0.1` and `[::1]` are answered, on any port, so that an SSH tunnel works and another name pointed at the machine does not. On the way out: `Content-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; font-src 'self'; img-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'`, `nosniff`, `no-referrer`, and `Cache-Control: no-store` on dynamic HTML and SSE responses. Inline styles are allowed because xterm.js writes its own; scripts never are.

### 2.5 In the page (HTMX-native server-rendered HTML)

recweb renders all HTML pages and fragments on the Rust server (`src/html.rs` and `src/ui/`). Every dynamic string passes through HTML escaping (`html::esc`), external links allow only `http://` and `https://`, and the browser receives strict CSP (`script-src 'self'`, no inline scripts, no `eval`). HTMX (`web/vendor/htmx.min.js`) and its SSE extension (`web/vendor/sse.min.js`) are vendored locally — nothing is fetched from CDNs.

```
src/server/router.rs      loopback/origin/cookie guard, static assets, /ui/ping, /terminal/ws
src/html.rs               Html wrapper, esc(), formatters, panel/facts/bar/before components
src/ui/layout.rs          full HTML shell (hx-boost="true"), top bar, rails, sign-in, admin modals
src/ui/recipe.rs          /browse, /installed, /program/<name>, /sources, /storage
src/ui/roots.rs           /roots (A/B status, bands, copy plan, clash picks, settings)
src/ui/updater.rs         /updater (one-root release checks, interrupted updates, apply)
src/ui/server_pages.rs    /overview, /services, /logs, /disks, /network, /firewall, /terminal
src/ui/runs.rs            /run/<ids> and /runs/<id>/events (SSE HTML streaming)
web/server.css            server-specific layout rules (reuses /style.css from recmcp)
web/recweb.js             minimal helper: look toggle, clipboard copy, logs download, modal Escape/focus, lazy terminal mount, offline retry
web/terminal.js           xterm.mjs + addon-fit.mjs WebSocket bridge to /terminal/ws
web/vendor/               htmx.min.js, sse.min.js, xterm.mjs, addon-fit.mjs, licences
web/fonts/                Noto Sans and Noto Sans Mono, with their licence
```

- The shell `#rw-root` uses `hx-boost="true" hx-target="#slot" hx-swap="innerHTML"`, so ordinary `<a href="...">` links navigate via HTMX and push history while still working as full links. Actions that must not inherit `#slot` (`Sign out`, `Stop` buttons, and fallback run polling) set explicit `hx-target` / `hx-swap` attributes.
- HTMX requests (`HX-Request: true`) swap into `#slot` with `HX-Push-Url` and update chrome (rails, badge, running button, access button, limited notice, `<title>`, status line) via `hx-swap-oob="outerHTML"`.
- Full browser `GET` loads return the complete `<!doctype html>` document.
- When a user action hits `needs-admin`, the server returns the admin password modal (`403`, `HX-Retarget: #veil`, `HX-Reswap: innerHTML`) with the pending request encoded in hidden fields; `POST /admin` unlocks `sudo -k -S` and replays the action server-side.
- Live runs stream server-rendered HTML fragments over SSE (`/runs/<id>/events` via `htmx-ext-sse`, with `sse-close="done"`). Finished runs render directly without opening SSE.
- `recmcp::web::SHARED` stays untouched; `recweb` reuses only `/style.css` from it so `recmcp`'s in-chat MCP apps continue working unchanged.
