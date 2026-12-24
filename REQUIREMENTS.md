# recweb Requirements

**Version:** 0.4.0 (draft)

**Last Updated:** 2026-12-23

recweb is the desktop apps in a browser, plus the pages a server needs. It runs
on EmberOS, LevitateOS and AcornOS. A Fedora or RHEL administrator who manages
updates and software with Cockpit and dnf should be able to do the same job
here, and should find the A/B update safer than what they had.

The screens are in [`design/`](design), and how it gets built is in
[`PLAN.md`](PLAN.md). Where either disagrees with this document, this document
wins.

"Today" under a requirement says what the first commit does. "Needs" names work
outside recweb. "Verified" means seen working on 2026-12-14 on Rocky Linux 10.3,
EmberOS's base, as PLAN Brief 9 asks: sign-in and attacks with made-up accounts
in a private mount namespace (PLAN section 7), where `recab`, `recupdate`,
`systemctl`, `firewall-cmd` and, unless said otherwise, `recipe` were stand-ins.
Nothing here has been seen on an installed EmberOS yet.

## 1. What it is

**REQ-1. A front end, nothing more.** Like the apps in `tools/gui`, recweb runs
`recipe`, `recab` and `recupdate`, reads their JSON and shows it. It holds no
rule of its own about software, roots or releases. If a page needs something a
command cannot do, the command learns it, and the apps get it too.

**REQ-2. The same pages, parts and words as the apps.** The Recipe pages follow
the Recipe app, A and B follow the Recab app, and a system with one root
gets the Updater's page. The parts of `tools/gui/kit` exist in HTML under the
same names: frame, panel, card, step mark, the page before a change, the page
of a run. A change of wording or behaviour in an app is made here too.

The code is not shared: the apps are C++ with Qt Widgets. Qt in the browser
would mean Qt for WebAssembly, whose licence is GPLv3 or commercial, and a
desktop window inside a tab that does not work on a phone.

**REQ-3. The same commands.** A change runs with the arguments the app's
`client.cpp` uses, including `--machine-events` and `--stop-on-stdin-close`, so
progress, "Stop" and refusals behave the same.
*Status:* implemented in source (`src/ops/` sends machine events, stop,
`recab keep`, settings reset/restore, and `--discard-changes` when asked).
*Verified:* every operation against the stand-ins, with one root and with two
(`--dev`, curl). With the workspace's real `recipe` in an empty home: install,
update, remove and Stop in the middle of a download and of an install, with the
real programs fetched.
*Still pending:* recipes that build inside Ginux (this computer has none of
Recipe's installed runtime: `/usr/libexec/recipe`, `/usr/libexec/ginux` and a
runtime image are missing), and the real `recab`, `recupdate` and
`recipe --system`, which need an installed EmberOS.

## 2. What it must match, and what it must beat

| Cockpit with dnf | recweb |
| --- | --- |
| Password once, then administrator access | The same (REQ-4) |
| Updates with versions | Marks on Installed; the release on the page A and B |
| Install all updates | Update all (REQ-8) |
| Security updates only | **Not offered.** Recipes carry no severity data, and recweb does not guess |
| Automatic updates | Not yet (section 8) |
| Restart after updating | Restart into B, and back to A by itself if B does not start |
| Update history | "What was done", under Storage |
| Applications | Browse, read the recipe, install, remove |
| Repositories | Sources |
| Overview, services, logs, storage, network, terminal | The same (REQ-13) |

It beats dnf in three ways, and the screens show each one: the running root is
not changed, an update says what its recipe newly asks for, and a release that
starts badly undoes itself.

## 3. Who may do what

**REQ-4. The password once, in the top bar.** A person signs in with their own
account and starts with **Limited access**: they can read every page and change
their own software. The button in the bar asks for their password once and
turns on **Administrator access**. From then on changes to the server run as
root without asking again, until they turn it off, sign out, or the session
ends. This takes the place of the password question the apps get from polkit.

- A button that needs root stays visible with limited access. Pressing it asks
  for the password, then goes on with what was pressed.
- sudo decides who may have administrator access. An account that sudo refuses
  can still sign in, and is told so in a plain sentence.
- Root's part is a helper started through sudo for that session. The web server
  itself does not run as root.
- The terminal is the person's own shell. Administrator access does not reach
  it.
- Turning it off or signing out does not stop a run that has started.

*Status:* implemented in source: helpers run as the person/root via
`su`/`sudo`, personal software runs as the person.
*Verified* with the real `su` and `sudo`: on with the right password, refused
with a wrong one and for an account sudo refuses (then in sudo's words, now in a
sentence of recweb's own, and still signed in), off again, and off by itself
after 15 minutes in which only the page asked. Root's operations are refused before, after and without it; a started
run goes on. The check found that any program of the person could write to root's
helper while it was on; the helpers are closed to other programs since then
(PLAN section 2). A program that already traces the person's programs when the
helper starts is not stopped by that.

**REQ-5. The password is checked.** Signing in succeeds only with that
account's own password, asked by the system's own `su`, which recweb runs from an
account without rights. An account that has no password cannot sign in. Wrong
attempts are slowed down and logged.
*Status:* implemented in source per PLAN §2 (prompt-gated `su` from an
unprivileged account, no-password/expiry/nologin refused).
*Verified:* every row of the table in PLAN section 2 that concerns recweb, with
names and passwords made to slip through. Every refusal takes four seconds, says
the same for an unknown account, a wrong password and an account without one,
and is logged. Somebody guessing from another address does not keep a person
out.
*Still pending:* an account with a second factor, and EmberOS's own PAM files.

**REQ-6. The connection is encrypted.** Passwords never travel in plain text.
Without a certificate, recweb makes its own and answers only HTTPS, except on
the loopback address.
*Status:* implemented in source (HTTPS-first, self-made certificate with
renewal, loopback-only plain HTTP, redirect on the TLS port).
*Verified:* it makes its certificate at the first start, answers plain HTTP on
the same port only with a redirect, and uses plain HTTP only on loopback. The
person cannot read its key.
*Still pending:* the renewal of a certificate that is about to expire.

> **Sign-in was broken at draft time.** The draft's `src/auth.rs` checked a
> password with `su -s /bin/sh USER -c true` run as root, where `su` asks root
> for nothing, so any password opened any account and the terminal page then
> gave a root shell. The current source follows PLAN §2 instead (unprivileged
> `su`, prompt-gated password, no-password refused, helpers checked), and REQ-4
> to REQ-6 were verified by running it on 2026-12-14. No image ships recweb yet.

## 4. Recipe

**REQ-7. Install and Update start at once; Remove asks first.** This is the
apps' settled rule. The one exception is an update whose newer recipe asks for
more than the installed one: its button opens the program's page, which says
what is new, and Update starts from there.

**REQ-8. Update all.** One button on Installed updates every program that asks
for nothing new, and names the ones it leaves out. One failure does not stop
the rest, and the result reports each program.
*Needs:* `recipe update` to take several programs, and `recipe --system updates`
to say what an update for everyone newly asks for; implemented in `tools/recipe`
source.
*Verified:* the button, with the stand-in `recipe`: one run for me and one for
everyone, and the program that asks for more is left out and named.
*Still pending:* the same with the real `recipe --system`, which needs an
installed EmberOS. The Recipe app has no such button yet; it should get the same
one.

**REQ-9. Installed, in the app's groups.** For me; for everyone in the running
root; in the other root. The base system is one row with no Update or Remove.
"Update" and "Newer upstream" stay two separate marks.

Browse, a program's page, Sources and Storage follow the app without additions.
"What it may use" is about the recipe while it runs; recweb never suggests that
it limits the program afterwards.

"What was done" covers software for everyone as well.
*Needs:* `recipe --system history`; implemented in `tools/recipe` source.
*Verified:* the groups, marks and history with the stand-in; the history for me
with the real `recipe`.
*Still pending:* the real `recipe --system history`, which needs an installed
EmberOS.

**The catalog is the weak point.** 25 of its recipes run on EmberOS, and none
is a server such as a web server or a database. No screen makes up for that.
*Needs:* recipes.

## 5. A and B, and releases

**REQ-10. A page before anything that overwrites or restarts.** Making a copy,
combining, installing a release, restarting, keeping, discarding changes and
restoring settings first say what will happen and which command runs, as the app does. On a server
the page before a restart also says who else is signed in.

**REQ-11. Every refusal has a way on.** The other root has changes of its own, a
root held back, a copy or a combine cut short, a program that cannot be put back,
a root whose checks failed, settings that hide a file of the release: each has a
plain sentence and the button the app offers for it. Where recab's own text names
a command it is shown under Output, never left out. Recipe's pause before a change
into a root that lacks something of the booted one shows what each root has that
the other lacks. It offers "Copy first" where the other root is only behind,
"Combine" where both have changes, and "Go on without the copy". The person at the
page chooses; an agent has no way to give that answer.

**REQ-11a. The difference is always shown.** An agent changes the open root, the
person restarts into it, and later it is copied over the older one. So the page
always says how A and B relate (the same, one ahead, one behind, both changed, or
not known) and lists every change since they were last the same, programs,
releases and files changed by hand. Where the files were not compared the page
says so and does not call the roots the same. With administrator access on it
compares them by itself; without, it asks first, because that needs the password.

**REQ-11b. Nothing is lost without being named.** Before a start of a root that
lacks changes, and before a copy or a release over a root with changes of its own,
the page lists them, and only Cancel works until the comparison is complete. recab
refuses to overwrite such changes unless told to discard them; recweb tells it so
only from that list. "Combine" keeps the changes of both: the page shows what goes
where first, and asks which one to keep for what was changed in both.

**REQ-11c. When the older root is copied.** Right before the next change, or after
7 days. The page asks once after a new root started well, and can be asked again.

*Status:* implemented in source, for recab's status schema 13 only.
*Verified:* on 2026-12-23 every state of the Recab app's stand-in, in a browser at
1440 and 390 pixels, dark and light.
On 2026-12-24 also Recipe's pause: each way on, a copy that is refused or stopped, and
A and B changed or unreadable since.
*Still pending:* the same with the real `recab` on an installed EmberOS.

## 6. Running work

**REQ-12. Work outlives the page.** Closing the browser, losing the network, or
recweb stopping when idle does not stop an update. Opening recweb again shows
the run. After a restart the page waits for the server and asks to sign in.
*Status:* implemented in source (runs live in folders with `KillMode=process`,
follow reads the folder).
*Verified* with the real `recipe`: the connection was dropped during an install
and followed again without a gap; recweb was stopped during one, and after its
next start the run was there from its first line to its end.
*Still pending:* a run going on when systemd stops the service, and the wait
for a server that restarts; both need an installed system.

A failure says what stopped, what is unchanged, and what to do next. **Copy for
agent** copies those facts as text. recweb never starts or contacts an agent.

## 7. Server pages and form

**REQ-13. The daily tasks.** Overview lists first what needs a person. Services:
start, stop, restart, enable. Logs: filter by service, level, time and text.
Disks: what is full. Network: addresses, and opening and closing a port.
Terminal: a shell. No desktop app has these pages; they use the same parts.

**REQ-14. No way to lock yourself out by accident.** Stopping sshd, closing the
port that carries this page, or taking down the connection in use says so and
asks first.

**REQ-15. One binary, no requests elsewhere.** The page, its styles and its
fonts come out of the recweb binary. It wakes on port 9090 and stops when idle,
unless work runs.
*Status:* implemented in source (`--idle-exit-secs`, service uses 900).
*Verified:* the page asks no other address for anything; recweb stays while
somebody is signed in and ends by itself after the last one signed out (seen
with 8 seconds in place of 900). It took its socket the way systemd hands it
over.
*Still pending:* being started by systemd itself, from `recweb.socket`.

**REQ-16. The system's own look.** Colours come from the installed system's
identity, dark by default, light on request.

**REQ-17. Usable by everyone, anywhere.** Every task works at 390 pixels wide,
with the keyboard alone and with a screen reader. No state is told by colour
alone.

## 8. Not in recweb

- Nothing the apps' commands cannot do from a shell.
- No AI of any kind, beyond copying text.
- No other package manager and no containers.
- No management of several servers from one page.
- No unattended updates of its own. If Recipe or recab learns them, recweb shows
  and changes the setting.

## 9. Decisions

Answered by the owner on 2026-12-14.

1. **Administrator access ends after 15 minutes without use.** As the design and
   the code have it. The person stays signed in; only the password for
   administrator access is asked again.
2. **Port 9090 is open on a fresh EmberOS.** The firewall group's public zone
   lets it in beside ssh, DHCPv6 and mDNS, so the console can be reached from
   the first start. This makes the runtime verification of REQ-4 to REQ-6 a
   condition of the first release that ships recweb.
3. **recab builds unattended updates, after EmberOS 1.0.** It prepares the
   update on the other root, so a bad one is left behind by booting back. 1.0
   has the daily check only, and one-root systems stay manual. Until recab has
   it, this is the largest gap left against Cockpit.
4. **recweb ships as the group recipe `web-console`,** in EmberOS's default set
   and removable through Recipe like the other groups
   (`docs/product-handoff.md` 2.4 in the superproject), not in the base image.
