# Building recweb: plan and briefs

For the agents that build recweb. The session that wrote this plans, reviews
and commits; it does not write the code.

Read in this order: this file to the end of section 4, your own brief in
section 5, and the files your brief names. Nothing else is needed.

- **What it must do:** [`REQUIREMENTS.md`](REQUIREMENTS.md).
- **What it looks like:** [`design/`](design), 42 screens as plain HTML with one
  stylesheet. Open `design/Main.html` in a browser; the links work.
- **How the desktop apps say it:** `tools/gui`, above all the READMEs of
  `gui/recipe`, `gui/recab` and `gui/updater`.

When two of these disagree: the requirements win over the design, the design
wins on layout, the apps win on wording and on which command runs. Names,
versions and command output in the design are examples. Show what the command
really said.

## 1. Rules for every agent

1. Write only the files your brief owns. Others are working in the same checkout.
2. **Write all of your code, then check once.** The only checks are the seconds-long
   ones your brief names. No image, kernel or VM builds, no CI runs.
3. No unit tests, doctests, mocks or snapshots. `AGENTS.md` at the top of the
   superproject explains why.
4. Do not commit, push, stage, or make a branch. Leave the work in the tree and
   report: files changed, what you ran and what it printed, what you did not check.
5. No AI features. "Copy for agent" copies text and does nothing else.
6. No compatibility code. recweb has no users; replace what is wrong.
7. recweb decides nothing about software, roots or releases. If a command cannot
   answer a question, report that. Do not work it out in recweb.
8. Never put a password in an argument list, a log line, an error or a file.

## 2. What is settled, and why

### Who runs as what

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

The part that faces the network can do nothing by itself. It passes named
operations from a fixed list (section 3.2) down to a helper, which builds the
command line. No argument list ever crosses that line.

### Signing in goes through `su`, not through PAM directly

recweb ships as a static musl program like every other tool here, and PAM loads
its modules at run time, so recweb cannot link it. `su` is already there, asks
PAM, and starts the session as the person in one step. It must be run by the
unprivileged account: run by root, `su` accepts anything.

These were run on Rocky Linux 10.3 (EmberOS's base) with made-up accounts:

| Case | Result |
| --- | --- |
| Right password on standard input | `su` prints `Password: ` on stderr, then the helper runs as that person, and the rest of standard input reaches it |
| Wrong password | exit 1, `su: Authentication failure` |
| Unknown account | exit 1, `su: user nosuch does not exist …` |
| Expired password | exit 1, `You are required to change your password …` |
| Account whose shell is `nologin` | refused, even with `-s /bin/sh`: `su: using restricted shell …` |
| **Account with no password set** | **let in, with no prompt** |
| **`su` run by root, any password (today's code)** | **let in, with no prompt** |
| `su` under no-new-privileges | refused, even with the right password |
| `sudo -k -S` in that session, right password, the system's own sudo rules | root, and the rest of standard input reaches the helper |
| `sudo`, wrong password | `Sorry, try again.`, then it reads the next line as another password |
| `sudo`, account not allowed | `NAME is not in the sudoers file.`, after the password |
| sudo-rs, its question | `[sudo: ` + the text of `-p` + `] Password: ` |
| sudo-rs, wrong password | `Authentication failed, try again.`, then it asks again |
| sudo-rs, account not allowed | `I'm sorry NAME. I'm afraid I can't do that.`, at once and without a question |

Seven rules follow, and they are not optional:

- **The name is never an option.** `su -s /bin/sh -c 'exec /usr/bin/recweb
  session' -- NAME`, with NAME matching `[A-Za-z0-9_][A-Za-z0-9_.-]{0,63}`.
  Without the `--`, the name `-l` makes `su` ask for root's
  password. After the hello, end the helper and refuse if its `uid` is 0 or its
  `user` is not NAME.
- **No prompt, no sign-in.** Send the password only after `Password: ` was seen.
  If the helper's hello arrives first, the account needs no password: end it and
  refuse. This one check closes both bold rows.
- **Nothing after a password until the hello.** Otherwise `sudo` takes the next
  protocol line for a second attempt. When it asks a second time the password was
  wrong: close its input.
- **The service must not set `NoNewPrivileges`, or anything that implies it**:
  no `DynamicUser`, no `SystemCallFilter`, `Protect*`, `Private*` or
  `Restrict*`. The helpers would inherit those too, and Recipe would break.
- Run both with `LC_ALL=C`, so the words above are the words that come.
- **The listening socket stays with recweb.** systemd hands it over without
  close-on-exec, so set that at once and remove `LISTEN_FDS`, `LISTEN_PID` and
  `LISTEN_FDNAMES`. Otherwise a signed-in person's helper holds port 9090 and
  can answer other people's sign-ins. (Seen happening on 2026-12-13.)
- **No other program may reach into a helper.** The person's helper holds the
  pipe to root's helper, and Linux lets every program of the same account open
  it through `/proc`: what was written there ran as root (seen on 2026-12-14,
  from the page's own terminal). So the server and the helpers make themselves
  non-dumpable before anything else. This does not stop a program that was
  already tracing the helper when it started.

An account of LDAP or SSSD signs in when the system's PAM rules for `su` let it.
Its name, home and shell come from `getent`, because a static program reads only
`/etc/passwd`.

Not possible this way: changing an expired password, or a second factor. Say so
in the message; the person can use SSH.

### Runs outlive recweb

A change runs in its own process, in its own session (`setsid`), writing to a
folder. The service has `KillMode=process`, so stopping recweb leaves runs
alone. This works the same on systemd and OpenRC. Whoever opens recweb next
reads the folder.

### What recweb does not do for itself

Checked against the real `recipe` on 2026-12-13: `--system` takes only
`install`, `update`, `remove`, `installed` and `state`. So for software for
everyone Recipe cannot say what an update newly asks for, cannot list what was
done, and cannot update several at once. **Recipe learns these (brief 7).** Until
then the pages show what they get, and say what is not known.

## 3. The contracts

Written down so that everyone can work at the same time. If one turns out wrong,
say so in your report; do not quietly change it.

### 3.1 Between the processes

One JSON object per line, over the helper's standard input and output. The
types live in `src/wire.rs`, used by both ends.

```
helper, first line   {"hello":1,"user":"mira","uid":1000,"root":false}
ask                  {"id":7,"op":"recipe.installed","args":{"place":"everyone"}}
answer               {"id":7,"ok":{…}}
answer, failed       {"id":7,"error":{"kind":"refused","text":"…","command":"recab copy …","code":21}}
pushed               {"watch":12,"lines":[…]}
```

Besides the operations of 3.2 the helper takes these. The server sends them; no
request from a browser names them.

| Ask | Answer, then what is pushed |
| --- | --- |
| `admin.on` `{password}`, `admin.off` | `{}` |
| `runs.list` | the `run.json` of each, with `end` when there is one and `running` true while its lock is held |
| `run.follow` `{id,from,watch}`, `run.unfollow` `{watch}` | `{}`, then `{"watch":N,"lines":[…]}` and at last `{"watch":N,"end":{…}}`. `watch` is a number the server picks for each stream: two streams that follow one run each get it from their own `from` |
| `run.stop` `{id}` | `{}` |
| `term.open` `{cols,rows}` | `{"term":3}` before anything else about it, then `{"term":3,"data":…}`, `{"term":3,"busy":true}` when another program than the shell has the terminal, `{"term":3,"end":CODE}` |
| `term.write` `{term,data}`, `term.size` `{term,cols,rows}`, `term.close` `{term}` | `{}` |
| `term.ack` `{term,bytes}` | `{}`. So many bytes went to the page. The helper stops reading the shell while more than 256 KiB are on the way, so endless output fills nobody's memory and Ctrl+C is felt |

`kind` is one of `bad-password`, `not-allowed`, `needs-admin` (also recab's class
`permission`, exit 13), `refused` (exit 21), `failed`, `bad-request`, `gone`. `text` is the command's own words
whenever it has any.

The person's helper starts root's helper and passes on what needs root. The web
server only ever talks to the person's helper. When a helper's standard input
ends, it ends, its terminals end, and its runs go on.

### 3.2 The operations

`src/ops.rs` holds this table: name, arguments, who runs it, how it answers.
Arguments are checked there: a recipe name matches `[a-z0-9._-]{1,128}` with an
optional `SOURCE:` before it, and nothing that starts with `-` is accepted as a
name, unit, path or address.

*Person* = the person's helper. *Root* = root's helper, else `needs-admin`.
*Best* = root's helper if administrator access is on, else the person's.

In the command column, `[x]` is optional and `NAME` stands for the argument of
that name.

| Operation | Command | Who | Answer |
| --- | --- | --- | --- |
| `recipe.list` | `recipe list --json --package-root /var/lib/recipe` | Person | JSON |
| `recipe.installed` me / everyone | `recipe installed --json` / `recipe --system installed --json` | Person / Best | JSON |
| `recipe.updates` me / everyone | `recipe updates --json` / `recipe --system updates --json` (brief 7) | Person / Best | JSON |
| `recipe.upstream` `[names]` | `recipe updates --upstream --json [NAME…]` | Person | JSON |
| `recipe.state` | `recipe state NAME --json` | Person | JSON |
| `recipe.storage` | `recipe storage --json` | Person | JSON |
| `recipe.history` me / everyone | `recipe history --json` / `recipe --system history --json` (brief 7) | Person / Best | JSON |
| `recipe.read` | `recipe info NAME --package-root /var/lib/recipe`, then the file its `Recipe:` line names | Person | text |
| `recipe.install` `place name [keep] [without_copy]` | `recipe [--system] install NAME --machine-events [--keep\|--no-keep] [--without-copy] --stop-on-stdin-close` | Person / Root | run, events on stderr |
| `recipe.download` `name` | `recipe download NAME --machine-events --stop-on-stdin-close` | Person | run, stderr |
| `recipe.build` `name [keep]` | `recipe build NAME --machine-events [--keep\|--no-keep] --stop-on-stdin-close` | Person | run, stderr |
| `recipe.update` `place names [keep] [without_copy]` | `recipe [--system] update NAME… --machine-events [--keep\|--no-keep] [--without-copy] --stop-on-stdin-close` | Person / Root | run, stderr |
| `recipe.remove` `place name [only_program] [without_copy]` | `recipe [--system] remove NAME --machine-events [--keep] [--without-copy] --stop-on-stdin-close` | Person / Root | run, stderr |
| `recipe.cleanup` `[name] [what]` | `recipe cleanup [NAME] --machine-events [--downloads\|--build] --stop-on-stdin-close` | Person | run, stderr |
| `recipe.cleanup-logs`, `recipe.remove-image` | `recipe cleanup --logs`, `recipe runtime remove` | Person | run |
| `recipe.refresh` `[source]` | `recipe refresh [NAME] --package-root /var/lib/recipe` | Person | run |
| `recipe.source-add` | `recipe source add ADDRESS --package-root /var/lib/recipe` (a folder: `--path FOLDER`) | Root | run |
| `recipe.source-remove` | `recipe source remove NAME --package-root /var/lib/recipe` | Root | run |
| `recab.status` | `recab status --json` | Best | JSON |
| `recab.changes` | `recab changes --json` (compares the files; may take minutes) | Root | JSON |
| `recab.combine-plan` | `recab combine --dry-run --json` | Root | JSON |
| `recab.combine` `[take_a] [take_b]` | `recab combine [--take A ID]… [--take B ID]… --machine-events --stop-on-stdin-close` | Root | run, stderr |
| `recab.copy-when` `[days]` | `recab copy-when before-change\|days N --json` | Root | JSON |
| `recab.copy` `[discard]` | `recab copy [--discard-changes] --machine-events --stop-on-stdin-close` | Root | run, stderr |
| `recab.update` `[reinstall] [discard]` | `recab update [--reinstall] [--discard-changes] --stop-on-stdin-close --json` | Root | run, events on **stdout** |
| `recab.boot-other` `[cancel\|unchecked\|older]` | `recab boot-other [--cancel\|--unchecked\|--older] --json` | Root | JSON |
| `recab.keep` | `recab keep --json` | Root | JSON |
| `recab.settings-reset`, `.settings-restore` | `recab settings reset PATH`, `recab settings restore NAME --yes` | Root | JSON or text |
| `release.check` | `recupdate check --json` | Person | JSON |
| `release.known` | `/var/lib/recupdate/available.json` and `/usr/lib/levitate/release.json`, combined as `ReleaseCheck::useFiles` in `gui/kit/release.cpp` does | Person | JSON |
| `release.apply` | `recupdate apply --json` | Root | run, events on **stdout**, cannot be stopped |
| `system.about` | host name, `/etc/os-release`, one root or two, uptime, memory, load, failed services | Person | JSON |
| `system.who` | every terminal session of the machine, from the utmp file | Person | JSON |
| `system.restart` | `/sbin/reboot` | Root | JSON |
| `services.list` | `systemctl list-units --type=service --all --output=json` joined with `list-unit-files` | Person | JSON |
| `services.do` start, stop, restart, enable, disable | `systemctl ACTION -- UNIT` | Root | JSON |
| `logs.read` `[unit] [priority] [since] [text] [before\|after]` | `journalctl --output=json --no-pager -n 200 …` | Best | JSON |
| `disks.read` | `lsblk --json`, `df` | Person | JSON |
| `network.read` | `ip -j addr`, `ip -j route`, `firewall-cmd` zone, services and ports | Best | JSON |
| `network.port` `open zone port` | `firewall-cmd --zone=ZONE --add-port=PORT` or `--remove-port=PORT`, then the same with `--permanent` | Root | JSON |
| `network.service` `open zone name` | the same with `--add-service=NAME` or `--remove-service=NAME`: what was opened as a service cannot be closed as a port | Root | JSON |

The types of the arguments: `place` is `"me"` or `"everyone"`. `names` is a list;
`name`, `source`, `unit`, `zone`, `path` are strings; `port` is `"8443/tcp"`.
`keep` is true, false or absent, and only for `me`: Recipe refuses it with
`--system`. `only_program`, `discard`, `reinstall`, `cancel`, `unchecked` and
`open` are true or absent (`open` also false). `recipe.cleanup` takes `what` =
`"downloads"` or `"build"`. `recipe.source-add` takes `address` or `folder`.
`services.do` takes `action` and `unit`. `logs.read`: `priority` 0 to 7, `since`
in journalctl's own form or `"boot"` for this start-up, `before` or `after` a cursor, for older or newer lines.

Answers that are a command's JSON pass through unchanged. These are recweb's own:

```
system.about    {"host":"basalt","os":{"id":"emberos","name":"EmberOS","version":"1.0"},"roots":2,"kernel":"…",
                 "uptime_secs":0,"load":[0,0,0],"cpus":4,"memory":{"total":0,"available":0},
                 "swap":{"total":0,"free":0},"failed":["smartd.service"]}
system.who      {"others":[{"user":"mira","line":"pts/1","from":"10.0.0.4","since":0}]}
services.list   {"available":true,"services":[{"unit":"sshd.service","description":"…","active":"active","sub":"running",
                 "enabled":"enabled","carries_page":false}]}
logs.read       {"available":true,"partial":false,"lines":[{"cursor":"…","at":0,"priority":6,"unit":"sshd.service","text":"…"}]}
disks.read      {"disks":[…lsblk's tree…],"mounts":[{"source":"…","type":"ext4","target":"/var","size":0,"used":0,"free":0}]}
network.read    {"links":[{"name":"enp1s0","state":"UP","mac":"…","addresses":["10.0.0.2/24"]}],"gateway":"10.0.0.1",
                 "firewall":{"available":true,"zone":"public","open":[{"kind":"service","name":"ssh","ports":["22/tcp"],
                 "carries_page":false}],"zones":[{"zone":"public","default":true,"interfaces":["enp1s0"],"open":[…]}]}}
release.known   {"installed":{…the release file…},"check":{…available.json as `recupdate check --json` writes it…}}
```

`release.known` answers the two files as they are: `installed` is
`/usr/lib/levitate/release.json` (empty when it cannot be read), and `check` is
`/var/lib/recupdate/available.json` (absent when no check has written one). It
merges nothing; the pages read the check's own `available`, `installed`,
`automatic` and `channel` fields, as `ReleaseCheck::useFiles` does. An
`available` with the installed serial and names in `unfinished` is the installed
release, only partly installed: the pages offer "Finish the update".

`system.who` also lists the asking person's own consoles and SSH sessions; a
sign-in to recweb is not in it. `firewall.zone` and `open` are the active zone
of the default route, `zones` are all active ones. `disks.read` and
`network.read` carry `why` and `links_why` when `lsblk` or `ip` failed.

Every JSON a command prints carries its form: Recipe's and recab's as
`schema_version`, recupdate's and the release files' as `schema`. Each read
expects one number, and another one, or none, is an error that names what came.

Sizes are bytes, times are Unix seconds. `logs.read` lists oldest first. The
server adds `port_used`, from the request's `Host`, to the arguments of
`services.list` and `network.read`, so that the helper can set `carries_page`.

Two roots or one: two when `/usr/lib/recab/immutable` or
`/var/lib/recab/installation.json` exists, as `releaseInstaller()` in
`gui/kit/release.cpp` decides. Not by whether `recab` is installed: every base
carries it.

### 3.3 A run

`recweb run` gets its task as one JSON line on standard input (title, argument
list, where the events come, whether it can be stopped) from the helper that
starts it. It makes the folder, detaches, and the helper answers
`{"ok":{"run":"r-<time>-<random>"}}`, or the reason as `{"error":"…"}` when
the folder or its files cannot be made. The command starts in `/`: in a folder
that holds a file called like a program, Recipe would take that file.

| | Root's runs | A person's runs |
| --- | --- | --- |
| Folder | `/var/lib/recmcp-runs/<id>/`, owned by root, 0755, files 0644, `control` 0600 | `~/.local/state/recmcp/runs/<id>/`, the person only |

| File | Holds |
| --- | --- |
| `run.json` | `id`, `op`, `args`, `title`, `command` (for showing), `user`, `started`, `stoppable`. Locked (`flock`) while the run lives |
| `output.jsonl` | one line per line of the command: `{"n":12,"at":…,"event":{…}}` for a JSON event, `{"n":13,"at":…,"text":"…"}` for anything else. At most 16 MiB; then one line says it was cut |
| `end.json` | `code` or `signal`, `ended`, and `answer`: the result the command printed. A command that could not be started ends with code 127 |
| `control` | a socket. `stop` closes the command's standard input; for a person's own run it also sends SIGTERM |

Not under `/run`, which a restart empties, and not under `/var/lib/recweb`, which
belongs to the account that faces the network.

No `end.json` and no lock means the run was cut off, for example by a power
failure. Say that, and do not guess how it ended. Keep the newest 50.

What the events mean: `gui/kit/run.h` and `run.cpp`. The parts people get wrong:
`{"event":"stoppable","value":false,"part":…,"seconds":N}` switches Stop off for
a while; a run that finished although Stop was pressed shows its real result; a
stopped run is not a failed run. Recipe sends `stoppable`; recab does not (seen
with the real one, 2026-12-13), so for `recab.update` the page knows it from
the step: from step 4 on there is no Stop.

### 3.4 Between browser and server

Everything needs the session cookie except `/`, the assets, `/api/hello` and
`/api/sign-in`.

| Request | |
| --- | --- |
| `GET /api/hello` | host name, system name and version, which of the three looks, `roots` 1 or 2, whether signed in, as whom, administrator access on or off |
| `POST /api/sign-in` `{user,password}`, `/api/sign-out` | |
| `POST /api/admin` `{password}`, `/api/admin/off` | |
| `GET /api/op/NAME?args=<JSON>` | the operations that answer JSON or text and change nothing |
| `POST /api/op/NAME` `{…}` | the others. A run answers `{"run":ID}` |
| `GET /api/runs` | every run the person may see, newest first |
| `GET /api/runs/ID/follow?from=N` | server-sent events: `line`, then `end` |
| `POST /api/runs/ID/stop` | a run of root's needs administrator access, like starting one |
| `GET /api/terminal` | WebSocket: binary both ways is the terminal itself; as text, `{"cols","rows"}` to the server and `{"busy":…}`, `{"end":…}` to the page |

`/api/hello` answers `{"host":"basalt","os":{"id":"emberos","name":"EmberOS","version":"1.0"},
"look":"emberos","roots":2,"signed_in":true,"user":"mira","admin":false}`. `look` is
one of `emberos`, `levitateos`, `acornos`.

An answer is the value itself, or `{"error":{…}}` as in 3.1 with 400, 401, 403
(`needs-admin`, `not-allowed`), 409 (`refused`), 410 or 500.

Required on the way in: the cookie is `HttpOnly; Secure; SameSite=Strict`; each
request is answered only with the method of the table above (a `GET` that signs
out or turns something off would escape the `Origin` check); every
`POST` and the WebSocket must carry an `Origin` equal to the host asked for;
a request line has at most 8 KiB, the headers 16 KiB, the body 128 KiB, and they
arrive within 15 seconds (30 with the body); at most 256 connections are open, and 64 from one address (for IPv6, from one /64).
A request without a `Host` is refused. A request the page makes
by itself (reading again after a run, on coming back to the tab) carries
`X-Recweb-Auto: 1` and does not count as use of administrator access. On loopback
without TLS the cookie has no `Secure`, and only the hosts `localhost`,
`127.0.0.1` and `[::1]` are answered, on any port, so that an SSH tunnel works
and another site's name pointed at this machine does not. On the way out:
`Content-Security-Policy: default-src 'none'; script-src 'self'; style-src
'self' 'unsafe-inline'; font-src 'self'; img-src 'self' data:; connect-src 'self';
frame-ancestors 'none'; base-uri 'none'; form-action 'none'`, `nosniff`,
`no-referrer`, and `no-store` on `/api`. Inline styles are allowed because
xterm.js writes its own; scripts never are.

### 3.5 In the page

Plain ES modules, no framework, no build step, nothing fetched from elsewhere.

```
web/index.html            an empty frame
web/style.css             design/recweb.css, plus what only a live page needs
web/app.js                the frame, the router (#/installed), signing in, administrator access
web/api.js                ask(op,args)  change(op,args)  follow(run,onLine)  stop(run)
web/kit/                  dom.js frame.js panel.js table.js steps.js before.js run.js release.js roots.js words.js
web/pages/                browse installed program sources storage run · roots updater · overview services logs disks network terminal
web/vendor/               xterm.js and its fit add-on, with their licences
web/fonts/                Noto Sans and Noto Sans Mono, with their licence
```

A page is one module:

```js
export const page = {
  path: "/installed",
  async read(params) {},          // returns data; a thrown error becomes the problem panel with "Try again"
  draw(data, params) {},          // returns one element
  leave() {},                     // optional: end timers, sockets
  async canLeave() {},            // optional: false keeps the person here (a program runs in the terminal)
  holds() {},                     // optional: true while a question is open, so the page is not read again by itself
  forget() {},                    // optional: another person signed in; drop what was remembered
};
```

The frame asks `canLeave()` before it leaves for another address, by a link,
Back, a typed address, `go()` or Sign out. When the answer is no it steps the
history back, so that Back still works afterwards, and nothing is ended before
the answer.

What the kit and `api.js` export. Brief 0 writes the empty functions, brief 3
fills them, briefs 4 to 6 use them as given here.

| File | Exports |
| --- | --- |
| `api.js` | `ask(op, args)`, `askAsAdmin(op, args)` (a read that needs the password), `change(op, args)` → the answer or `{run}`, `follow(id, from, onLine, signal)` → a promise of `end`, `stop(id)`, `runs()`, `openTerminal()` → the WebSocket. Failures throw `Refusal` with `kind`, `text`, `command`, `code` |
| `kit/dom.js` | `el(tag, attributes, ...children)`; `on…` attributes are listeners, strings become text |
| `kit/frame.js` | `go(path)`, `setStatus(text)`, `flash(text)`, `setBadge(path, number)`, `readAgain()` |
| `kit/panel.js` | `panel(title, {tone}, ...children)` with tone `plain`, `on`, `open`, `ready`, `wrong`; `facts([[name, value]])`; `button(text, {main, off, onPress})`; `problem(error, again)`; `copyForAgent(textOf)` |
| `kit/table.js` | `table(columns, rows, {label, chosen, onChoose})` |
| `kit/steps.js` | `mark(state, number)` with state `wait`, `run`, `done`, `skip`, `fail`; `plan(programs)`; `sequence(steps)`; `bar(part)` |
| `kit/before.js` | `before({title, lead, happens, command, go, onGo, onCancel})` |
| `kit/run.js` | `runView(ids, {onEnd})`: plan, progress, Stop, output, result; `leave()` ends its follows |
| `kit/release.js` | `releaseCard(known, {go, onGo, onCheck, off})`, `writeRun(id, record)`, `askRestart(options, {onGo, onCancel})`, `restartNow(show, again)` |
| `kit/roots.js` | what recab's status says, in the Recab app's words: `readStatus(answer)`, `changesOf(status, letter)`, `bands(status)`, `changeRow(change, …)`, `missingWords(status, starts)` |
| `kit/words.js` | `bytes(n)`, `when(seconds)`, `since(seconds)`, `list(names)`, and what the Recipe pages share: `readPlaces()`, `placesOf()`, `marksOf()`, `qualified()`, `programPath()` |

- **`kit/dom.js` makes elements with text nodes. `innerHTML` is not used
  anywhere.** Recipe text, log lines and command output come from outside.
- `change()` and `stop()` meet `needs-admin` by opening the password question, then goes on
  with what was pressed. Pages do not handle it.
- `kit/before.js` is the page before a change: title, what happens, the command,
  Cancel and the go button. `kit/run.js` draws any run from its events. Both have
  the shape of their namesakes in `gui/kit`.
- A page is read when opened, on "Read again", when the browser tab comes back
  after 20 seconds or more, and after a run ends; never while a question is open
  or text is being typed.

## 4. Order

| | Briefs | Model |
| --- | --- | --- |
| First, alone | 0 Skeleton | Sonnet |
| Then at the same time | 1 Access and runs | Opus |
| | 2 Operations | Sonnet |
| | 3 Frame and kit | Sonnet |
| | 4 Recipe pages | Sonnet |
| | 5 Roots and Updater pages | Sonnet |
| | 6 Server pages and terminal | Sonnet |
| | 7 Recipe: several, updates and history for everyone | Opus |
| | 8 Desktop apps: Update all, and one wrong sentence | Sonnet |
| When all of those are in | 9 Make it work together | Opus |
| After the owner's answers (section 6) | 10 Ship it on EmberOS | Sonnet |
| Last | 11 AcornOS | Sonnet |

Briefs 1 to 6 may use `cargo check -p recweb`; cargo makes them queue by itself.
Start every agent under a time limit and do not poll it.

## 5. The briefs

### Brief 0. Skeleton

**Owns:** everything in `tools/recweb` except `design/`, `PLAN.md`,
`REQUIREMENTS.md` and the licences; `Cargo.lock`.

Set up the files of sections 3 and 5 so that the others never touch a shared one.

- `Cargo.toml`: drop `sha1` only if the WebSocket handshake gets it elsewhere
  (it does not: `src/server/sockets.rs` computes the accept key with it, so it
  stays). Add `rustls` (0.23, no default features; `ring`, `std`, `tls12`) and
  `rcgen` (no default features; `ring`, `pem`). `ring` is already in the
  workspace and builds for musl; `aws-lc-rs` must not come in.
- `src/main.rs`: the commands `recweb` (serve: `--bind`, `--idle-exit-secs`,
  `--dev`), `recweb session [--root] [--dev]`, `recweb run`. Declares every
  module, and nothing else.
- `src/wire.rs`: the types of 3.1 and 3.3, complete. `src/ops.rs`: the table's
  type and an empty table, and the six answers of recweb's own.
- Empty modules: `src/server/{mod,http,tls,assets,signin,api,sockets}.rs`,
  `src/session.rs`, `src/admin.rs`, `src/run.rs`, `src/ops/{recipe,recab,system}.rs`.
- `src/server/assets.rs`, complete: one `include_bytes!` row per file of 3.5,
  with its content type.
- All files of 3.5, each exporting what 3.5 says with an empty body.
  `web/style.css` is a copy of `design/recweb.css`.
- `web/fonts`: the Latin, Greek and Cyrillic part of Noto Sans (variable weight)
  and Noto Sans Mono as woff2, at most 400 KiB together, with `OFL.txt`.
  `web/vendor`: the current release of `@xterm/xterm` and `@xterm/addon-fit`,
  their ES module files and licences, with the version and SHA-256 in
  `web/vendor/README.md`.
- Delete the old `src/*.rs` and `web/*` that this replaces.

**Done when** `cargo check -p recweb` passes, and the licences of every crate it
newly brings into `Cargo.lock` are in the `allow` list of `deny.toml` (compare by
reading; `cargo-deny` is not installed here).

### Brief 1. Access and runs

**Owns:** `src/server/*` except `assets.rs`, `src/session.rs`, `src/admin.rs`,
`src/run.rs`, `data/`.

The part that must not be wrong. Section 2 is the specification, 3.1, 3.3 and
3.4 the interface.

- **Server.** Systemd socket or `--bind`. HTTPS with `rustls` on every address
  except loopback. The certificate is `/var/lib/recweb/server.{crt,key}`; without
  one, make one for the host name and its addresses, valid for two years, made
  again at the next start when it has expired or has less than a week left (see
  `README.md`). One that recweb did not make is
  used and never replaced, expired or not. Plain HTTP on the TLS port answers with a redirect.
- **Signing in.** As in section 2. Refuse `root` ("Sign in as yourself, then
  turn on administrator access"). Refuse to serve at all when recweb itself runs as root. From one address
  (for IPv6, one /64) an account is tried once at a time and four accounts at
  once; 32 in all. Another address does not count against an account, or whoever
  keeps guessing a name would keep its owner out. Every refusal is told after
  four seconds: PAM waits up to three after a wrong password and not at all for
  an unknown account. An account without a password gets the words of a wrong
  one; the log has the reason. Signing in again ends the session that the
  browser's cookie named. Log account,
  address and result. Log a name that is no account as "unknown account": people
  type their password into the wrong field.
- **Sessions.** In memory. Ended by signing out, after 12 hours, or when the
  helper ends. The cookie is 32 random bytes.
- **Administrator access.** `sudo -k -S -p 'recweb-asks:' -- /usr/bin/recweb
  session --root`. If no prompt comes, sudo's rules ask for none; that is
  allowed. `bad-password` when it asks a second time, or says that the one try
  was wrong; otherwise `not-allowed`, with a sentence of recweb's own when the
  rules refuse the account or its password must be changed, else with sudo's last
  line. Off by request, at sign-out, and after 15 minutes without a
  request the person made (following a run does not count). One password at a
  time per session.
- **Runs.** 3.3 as written. Following a run reads the folder, so it works for a
  run that an earlier recweb started.
- **Idle exit.** Ends after `--idle-exit-secs` with nobody signed in and no open
  connection. Runs do not keep it alive; they do not need it.
- **`--dev`.** Loopback and plain HTTP only. Starts `recweb session --dev`
  directly, as whoever runs it, with no sign-in. Administrator access starts
  `$RECWEB_ADMIN_HELPER PATH-OF-RECWEB session --root --dev`, which need not be root. It
  prints an address with a random token once, and that address sets the session
  cookie; without it nothing is answered. Pass `--dev` on to `src/ops.rs`, which
  reads the variables (brief 2), and keep root's runs in `$RECWEB_RUNS`.
- **Terminal.** `portable-pty` in the person's helper: the login shell of the
  account (not `$SHELL`, which `su -s` has set), as a login shell in the home
  folder, `TERM=xterm-256color`, without the helper's `LC_ALL`.
- **`data/`.** `recweb.service` (`User=recweb`, `StateDirectory=recweb`,
  `RuntimeDirectory` not used, `KillMode=process`, a comment with the rule
  about `NoNewPrivileges`), `recweb.socket`, `recweb.sysusers`, `recweb.firewalld.xml`
  (service `recweb`, 9090/tcp).

**Check:** `cargo check -p recweb`, then start it with `--dev` and use `curl` to read `/api/hello`, start a run, stop recweb, start
it again, and read the run to its end.

### Brief 2. Operations

**Owns:** `src/ops.rs`, `src/ops/*`.

The table of 3.2, complete: arguments, checks, command line, and how the answer
is read. Take the exact argument order from `gui/recipe/src/client.cpp`,
`gui/recab/src/client.cpp` and `gui/updater/src/client.cpp`; they are right where
this table is not.

- With `--dev`, and only then, these name other programs and facts, read in one
  function: `RECWEB_RECIPE`, `RECWEB_RECAB`, `RECWEB_RECUPDATE`, `RECWEB_REBOOT`,
  `RECWEB_AB` (`1` or `0`), `RECWEB_RECUPDATE_STATE` and `RECWEB_RELEASE_FILE`
  (what `RECUPDATE_STATE_DIR` and `RECUPDATE_RELEASE_FILE` are to the apps),
  and `RECWEB_RECIPE_STORE` (what `RECIPE_GUI_PACKAGE_ROOT` is to the Recipe
  app: the `--package-root` of the reads).
- Reads end after 60 seconds, `recipe.upstream` after 300, with the sentence
  `RecipeClient::query` uses. JSON with an unknown `schema_version` is an error
  that names it.
- `recipe.read` opens only a file that `recipe info` named.
- `services.list` and `network.read` mark what carries this page: `sshd`,
  `recweb`, the firewall, and the port asked for.
- `logs.read` as a person may show less than root sees; say so in the answer
  (`"partial":true`).
- Anything missing on the system (no `firewall-cmd`, no systemd) is an answer,
  not an error: `{"available":false,"why":"…"}`.

**Check:** `cargo check -p recweb`.

### Brief 3. Frame and kit

**Owns:** `web/index.html`, `web/style.css`, `web/app.js`, `web/api.js`, and
`web/kit/*` except `release.js`, which is brief 5's.

Screens: `SignIn`, `Limited`, `TurnOn`, `TurnOff`, the top bar and menu of all of
them, `PhoneInstalled`, `PhoneRoots`, `LookEmberLight`, `LookLevitate`, `LookAcorn`,
`BeforeCopy` and `Running` for the kit. Read `gui/kit/README.md` and the headers
in `gui/kit` for the names and shapes of the parts.

- The frame comes from `/api/hello`: Recab's group shows "A and B" or, on
  one root, "Updater". The number on Installed is the number of updates.
- A run in progress is always one press away, from any page, also after signing
  in again.
- When the server goes away: say so, keep asking, and after a restart show the
  sign-in page by itself.
- The look follows the system; dark unless the person chose light, remembered in
  the browser.
- Every control is a real `button`, `a` or `input` with a visible focus. A
  question traps the focus and gives it back. New status is announced. Nothing
  moves when the person asked for less motion.
- On a phone the menu is the "Pages" button of the design, and tables scroll
  inside their frame.

**Check:** `node --check` on every file.

### Brief 4. Recipe pages

**Owns:** `web/pages/{browse,installed,program,sources,storage,run}.js`.

Screens: `Main`, `Browse`, `Program`, `Remove`, `Running`, `Failed`, `Sources`,
`Keeps`. Read all of `gui/recipe/README.md`; it is the specification of these
pages. The words are in `gui/recipe/src/{pages,storage,sources,sourceview}.cpp`.

- Install and Update start at once. An update that newly asks for something opens
  the program's page instead, and Update there starts it. Remove asks first.
- Where recipes of kind `system` may go, and what is shown for a recipe that does
  not run here, is in the README under "Where software goes" and "Install and
  Update start at once".
- **Update all** starts one run for everyone and one for the person, and
  `run.js` shows them on one page (`#/run/ID,ID`). It leaves out, by name, the
  programs that newly ask for something. The result names each program.
  Programs whose changes Recipe does not know are included, as in the app, and
  named as such beside the button. The run for everyone is asked for first; if
  the person cancels the password, nothing starts.
  Both runs go at the same time. The app runs them one after the other, but
  there the window that starts the second one stays open; here it would be lost
  with the browser tab (REQ-12). Stop on their page stops both, as in the app.
- `pages/run.js` is the page of every run. When the run's `op` is `recab.copy`,
  `recab.combine`, `recab.update` or `release.apply` it draws `writeRun` from
  `kit/release.js` (brief 5), otherwise `runView`.
- If `recipe.updates` or `recipe.history` for everyone answers that Recipe does
  not support it, show the rest of the page and say what is missing. Do not
  compare versions here.
- Sources leaves out the app's lesson about pointing an agent at a folder.

**Check:** `node --check`.

### Brief 5. Roots and Updater pages

**Owns:** `web/pages/{roots,updater}.js`, `web/kit/{release,roots}.js`.

Screens: `Roots` (changes to try), `Same`, `Older`, `Fork`, `Unfinished`,
`HeldBack`, `Settings`, `CopyWhen`, `Warning`, `Combine`, `BeforeCopy`,
`BeforeRelease`, `BeforeRestart`, `CopyRun`, `CombineRun`, `CombineFailed`,
`ReleaseRun`, `ReleaseDone`, `SingleRoot`. Specifications: `gui/recab/README.md`,
`gui/updater/README.md`. Words: `gui/recab/src/{pages,window,status}.cpp`,
`gui/kit/release.cpp`, `gui/updater/src`.

- Every state in the list at the top of `gui/recab/fixtures/recab` must have a
  right page. That file is your list of cases.
- Refusals are exit 21 and are told apart by recab's text, as at the end of
  `gui/recab/src/client.cpp`. Each has its button and its page before it.
- Steps 4 and 5 of a release cannot be stopped; recab says so by event.
- The page before a restart names who else is signed in.
- What a copy overwrites: recab refuses (exit 21) while the other root has changes
  of its own, and `discard` is sent only from the page that lists them.
- `recab.changes` compares the files and may take minutes. recab does one thing at
  a time, so a change the person asks for waits for it.
- `recab.combine` sends its notes as text, not as events.

**Check:** `node --check`.

**Seen with the real programs on 2026-12-13** (roots A and B on a disk of its
own, in a container with real systemd): status, copy, update to a newer signed
release, the new root started and kept, settings reset and restore, and
programs installed and removed, all through recweb. What differs from what the
stand-ins said: `recab keep --json` answers JSON; a failed copy says why in
`message`. Not possible there, for want of UEFI firmware: starting the other
root once, cancelling that, and the whole of `recupdate apply` (it asks for the
firmware's boot variables before it does anything). Those need a machine or a
VM.

### Brief 6. Server pages and terminal

**Owns:** `web/pages/{overview,services,logs,disks,network,terminal}.js`.

Screens: `Overview`, `Services`, `Logs`, `Disks`, `Network`, `Terminal`. No app
has these, so the design is the specification.

- Overview puts what needs a person first, and leaves that part out when nothing
  does. It never invents a warning: each comes from a failed service, a full
  disk, recab or recupdate.
- Stopping or disabling what carries this page, or closing its port, opens a page
  that says what would be lost and asks.
- Logs load older lines on request and can follow new ones.
- The terminal is xterm.js over the socket. It says it is the person's own shell
  and that administrator access does not reach it. Leaving the page ends the shell,
  and the page says so before that happens if a program is running in it.

**Check:** `node --check`.

### Brief 7. Recipe

**Owns:** `tools/recipe`.

Three additions to the command, with its manual pages, `docs/recipe-format.md`
and README. Read `docs/product-handoff.md` sections 2.2 and 2.3 first.

1. **`recipe update NAME…`**, for one's own store and with `--system`. With
   `--system` it works like `install` with several names
   (`more_recipes` in `src/bin/recipe/system_route.rs`). One failure does not
   undo or stop the others. The `plan` event lists all of them, each failure is
   a `step` with `failed`, and the JSON result names every recipe with its
   outcome. The exit code is not zero when one failed.
2. **`recipe --system updates --json`**, the shape of `recipe updates --json`,
   for the root that system changes go to. To tell what a newer recipe newly asks
   for, Recipe must know what the installed one asked for. The receipt does not
   hold that, and older Recipes refuse a receipt they do not know, so keep it
   beside Recipe's own records in `/var/lib/recipe`, by `recipe_digest`. For
   software installed before this, say that the changes are not known; do not
   say there are none.
3. **`recipe --system history --json`**, the shape of `recipe history --json`.
   Write an entry for each system change that succeeded, in `/var/lib/recipe`,
   readable by everyone, with the root it went into.

**Check:** `cargo check -p levitate-recipe`, then against an empty folder with
`--system --root DIR` where the command takes it. No system root of this machine
may be written.

### Brief 8. Desktop apps

**Owns:** `tools/gui`.

1. **Update all** on the Recipe app's Installed page, as in brief 4, and the
   updates and history for everyone from brief 7 in place of the app's own
   version comparison (`RecipeClient::load`). Teach `fixtures/recipe` the same
   commands.
2. **One wrong sentence, four places:** `recab/src/window.cpp` near lines 289
   and 608, `recab/README.md` near line 104, and the story's expectation in
   `recab/src/shots.cpp` near line 198 say that software Recipe
   installed in the other root is lost. Recipe keeps a record of it
   (`/var/lib/recipe/other-root.json`) and writes it again at the next system
   change. New words: "Root %1 is overwritten with a fresh copy of root %2.
   Changes made there by hand are lost. Programs waiting only in root %1 are
   written into it again at the next system change."

**Check:** the README's build from a checkout, and the Recipe and Recab apps'
stories against the stand-ins. Both picture modes were seen failing on
2026-12-13 before any of this (Recipe ends with exit 139, Recab with 1); say
what they did before and after.

### Brief 9. Make it work together

**Owns:** `tools/recweb`, and a stand-in for `recupdate` in
`tools/gui/updater/fixtures`, after briefs 0 to 8 are in. Reports faults in other
repositories instead of fixing them.

1. **Against the stand-ins.** Run `recweb --dev` with
   `gui/recipe/fixtures/recipe`, `gui/recab/fixtures/recab`, their `reboot`, and
   `root-helper` as the administrator helper, `RECWEB_AB=1` and then `0`. There is
   no stand-in for `recupdate`; write a small one for `check --json` and
   `apply --json`, beside the others. Go through every screen of
   `design/` in a browser at 1440 and 390 pixels, in both looks, and every recab
   scenario. Compare with the design side by side. A Chromium is in
   `~/.cache/ms-playwright`. Take all pictures first, look at them together once,
   fix, and take one more round.
2. **Against the real programs**, as a person, in an empty home folder: install,
   update and remove a small program, stop one halfway, close the browser during
   one and come back, stop recweb during one and come back.
3. **The sign-in**, with the script in section 7: every row of the table in
   section 2, and turning administrator access on with a right password, a wrong
   one, and an account sudo refuses.
4. **The keyboard alone**: sign in, turn on administrator access, update a
   program, sign out.
5. Try to get past it: an operation that is not in the table, names starting with
   `-`, a `POST` and a WebSocket from another origin, the cookie after signing
   out, root's operations without administrator access, a recipe name and a log
   line that contain HTML.
6. Rewrite `README.md` to what is there.

Fix what this shows. **Done when** all six are done, with a list of what still
differs from the design and why.

### Brief 10. Ship it on EmberOS

**Owns:** `distro/builder`, `recipes/web-console.rhai`, the EmberOS part of
`recipes/firewall.rhai`, `distro/variants/ember`, the wording in the superproject
`README.md`.

Following `recipes/login-screen.rhai` and `distro/builder/src/login_screen.rs`:
a group recipe `web-console` that installs the program, the unit, the socket, the
account and the firewall service from a prebuilt archive, so that a person can
remove it like anything else (`docs/product-handoff.md` 2.4). The socket is
enabled, the service is not. recweb joins the static musl tools of
`distro/builder/src/recipe/tools.rs`. The fonts and xterm.js go into the licence
notice. EmberOS's default set in `distro.toml` gets `web-console`.

EmberOS's firewall today lets in ssh, DHCPv6 and mDNS only, so port 9090 is
closed; question 1 in section 6 says it opens.

Publishing the archive and building an image each need the owner's yes. Until
then this is written and unbuilt, and the report says so.

**Tried on 2026-12-13** in a container with real systemd over this machine's
files: the socket starts the service, `pam_systemd` moves the helpers and the
runs into the person's own session scope, stopping the service leaves the runs
going to their end, and the next connection starts recweb again and finds them.
Not tried: the same on a built EmberOS image.

The static build needs `CC_x86_64_unknown_linux_musl=gcc` (for `ring`), which
`distro/builder/src/recipe/ginux.rs` already sets for Ginux.

### Brief 11. AcornOS

**Owns:** what differs in `tools/recweb` and `recipes/web-console.rhai`.

Known: AcornOS has `doas`, OpenRC and busybox's `su` (package `busybox-suid`),
and no systemd. Not known, find out first in a root of the system: whether that
`su` takes a password on standard input and prints a prompt to wait for, and how
its refusals read. `doas` asks on the terminal, so it needs a pseudo-terminal;
`portable-pty` is already used. Services and logs need OpenRC's commands
(`rc-status`, `rc-service`, `rc-update`) and `/var/log/messages`. There is no
socket waiting, so recweb runs all the time.

## 6. The owner's answers

Given on 2026-12-14; `REQUIREMENTS.md` section 9 has them in full.

1. **Is port 9090 open on a fresh EmberOS?** Yes. Brief 10 opens it in the
   EmberOS part of `recipes/firewall.rhai`.
2. **Does administrator access end after 15 minutes without use?** Yes, as
   drawn and built.
3. **Automatic updates**: recab, after EmberOS 1.0. Not in this plan; when recab
   has the setting, recweb shows and changes it.
4. **Base tool or group recipe?** The group recipe `web-console`, as brief 10
   says. recweb leaves the base image.

## 7. Trying the sign-in without touching this machine's accounts

This ran on the development machine as `sudo unshare -m --propagation private
bash try.sh /path/to/recweb` (with a stand-in binary, there being no recweb
yet). It puts made-up accounts over copies of the account
files, which only the script sees. The password is `right-pw`.

```bash
set -e
bin=$(realpath "$1")
mount -t tmpfs tmpfs /mnt                       # working copies
cp /etc/passwd /etc/group /etc/shadow /etc/gshadow "$bin" /mnt/
hash=$(openssl passwd -6 right-pw)
echo 'recweb:x:990:990::/:/usr/sbin/nologin' >> /mnt/passwd
echo 'recweb:x:990:' >> /mnt/group
echo 'recweb:!:20000::::::' >> /mnt/shadow
add() { echo "$1:x:$2:$2::/tmp:$3" >> /mnt/passwd; echo "$1:x:$2:" >> /mnt/group
        echo "$1:$4:$5:0:99999:7:::" >> /mnt/shadow; }
add tadmin   5001 /bin/bash         "$hash" 20000   # in wheel
add tplain   5002 /bin/bash         "$hash" 20000   # sudo refuses
add texpired 5003 /bin/bash         "$hash" 0       # must change the password
add tnolog   5004 /usr/sbin/nologin "$hash" 20000
add tempty   5005 /bin/bash         ""      20000   # no password set
sed -i -E 's/^(wheel:[^:]*:[0-9]+:).*/\1tadmin/' /mnt/group
for f in passwd group shadow gshadow; do
  chmod --reference=/etc/$f /mnt/$f
  chcon --reference=/etc/$f /mnt/$f 2>/dev/null || true
  mount --bind /mnt/$f /etc/$f
done
mkdir /mnt/up /mnt/work /mnt/up2 /mnt/work2     # recweb in /usr/bin, seen only here
mount -t overlay overlay -o lowerdir=/usr/bin,upperdir=/mnt/up,workdir=/mnt/work /usr/bin
install -m755 "/mnt/$(basename "$bin")" /usr/bin/recweb
mount -t tmpfs tmpfs /tmp; chmod 1777 /tmp
mount -t tmpfs tmpfs /run; mkdir -p /run/sudo /run/faillock
mount -t overlay overlay2 -o lowerdir=/var/lib,upperdir=/mnt/up2,workdir=/mnt/work2 /var/lib
mkdir -p /var/lib/recweb
chown 990:990 /var/lib/recweb
# Here start recweb the way the service does. Without it, one case by hand:
setpriv --reuid=990 --regid=990 --clear-groups env LC_ALL=C \
  su -s /bin/sh -c 'id; exec sudo -k -S -p recweb-asks: -- /usr/bin/recweb --version' -- tadmin
```
