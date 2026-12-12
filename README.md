# recweb

**recweb** is the bespoke server web console for **EmberOS** (and works on **LevitateOS** and **AcornOS** as well). Instead of wrapping upstream Cockpit (which assumes `dnf`, PackageKit, and `rpm-ostree`), `recweb` speaks natively to **Recipe**, **recab**, **recupdate**, and standard Linux server tooling.

## Features

- **Recipe** — browse the catalog, inspect read-only `.rhai` recipe source, view proprietary flags and Ginux `NEEDS` isolation declarations, install/update/remove software (personal or system scope) with live streaming output, manage recipe sources, and check history/storage.
- **System (`recab` / `recupdate`)** — adapts automatically to the installation mode:
  - **A/B (`recab`)**: view the locked booted root and the unlocked other root, run **Make the other root a copy of the booted root**, install system updates into the unlocked root, or boot the other root next.
  - **Mutable (`recupdate`)**: check and apply signed updates directly on single-root systems without any A/B UI.
- **Server ops** — Overview (CPU, memory, load, uptime, OS identity), systemd Services, Journal Logs, Storage (`lsblk` / `df`), Networking & Firewall (`ip`, `nmcli`, `firewall-cmd`), and an interactive Web Terminal (PTY over WebSocket).
- **Zero external runtime dependencies** — single Rust binary with the UI embedded, zero CDN requests, systemd socket-activated on port `9090` (0 RAM when idle), automatically styled from the OS identity (EmberOS satin red, LevitateOS forest green, AcornOS walnut brown).
- **No embedded AI agent** — includes a one-click **Copy for agent** clipboard button on command output and failures, never an embedded agent or picker.

## Running

```bash
# Socket-activated via systemd (production)
systemctl enable --now recweb.socket

# Standalone
recweb --bind 0.0.0.0:9090

# Local preview without login (localhost only)
recweb --bind 127.0.0.1:9090 --dev-no-auth
```

## Licence

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
