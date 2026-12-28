# Installing the backend

The backend is `blue2th-server`, a single binary that runs on a Linux PC, as the
user logged into the desktop session. It drives the PC's Bluetooth through BlueZ
and its audio through PipeWire, and it is what the phone talks to. This page
gets it running and reachable; [`PAIRING.md`](PAIRING.md) then connects the
phone to it.

## What the PC needs

- **PipeWire, with its PulseAudio compatibility layer.** The backend drives
  PipeWire natively, through `libpipewire-0.3.so`, and loads its loopback
  branches into its own process. `librespot` still plays through the PulseAudio
  layer, so `pipewire-pulse` must be running in your session too. Fedora:
  `pipewire pipewire-libs pipewire-pulseaudio`. Debian and Ubuntu: `pipewire
  libpipewire-0.3-0 pipewire-pulse`. To look at the graph the backend builds,
  `pw-dump`, `pw-link -l` and `pw-top` (Fedora: `pipewire-utils`; Debian and
  Ubuntu: `pipewire-bin`); `pw-dump > graph.json` is what a bug report needs.
- **BlueZ**, with `bluetoothd` running, and a Bluetooth adapter. Check with
  `bluetoothctl show`.
- **A desktop session.** PipeWire is a per-user service, so the backend runs as
  that user — not as root, not as a system service. A `systemd --user` unit is
  fine (example below).
- For Spotify, [`librespot`](https://github.com/librespot-org/librespot) on the
  `PATH`, built with its PulseAudio backend, and a Spotify **Premium** account:
  ```bash
  cargo install librespot --features pulseaudio-backend
  ```

The speakers do not need to be paired with the PC in advance: put a speaker in
pairing mode and tap it in the app; the backend pairs and connects it.

## Getting the binary

Each [release](https://github.com/tsbdtr/blue2th/releases) ships
`blue2th-server-<version>-x86_64-linux-gnu.tar.gz`: the binary, the two licence
texts, and `web/`, the page `--web-ui` serves to a browser. Built on Ubuntu
24.04, the binary runs on any distribution with glibc 2.39 or newer and the
shared libraries above (`libdbus`, `libpipewire-0.3`).

Extract it into a directory you keep, and link the binary into `~/.local/bin`:

```bash
mkdir -p ~/.local/opt ~/.local/bin
tar xzf blue2th-server-<version>-x86_64-linux-gnu.tar.gz -C ~/.local/opt
ln -sf ~/.local/opt/blue2th-server-<version>-x86_64-linux-gnu/blue2th-server ~/.local/bin/
```

A link rather than a copy: `--web-ui` looks for `web/` beside the real
executable, wherever the link that started it is. A binary copied alone runs,
but leaves `web/` behind.

[`RELEASING.md`](RELEASING.md) says how to verify what you downloaded.

To build it instead, install a stable Rust toolchain and the development
packages the build links against (`pkg-config`, `libdbus-1-dev`,
`libpipewire-0.3-dev`, `libclang-dev`, `clang` on Debian;
`dbus-devel`, `pipewire-devel`, `clang-devel` on Fedora —
clang because the PipeWire bindings are generated at build time), then:

```bash
cargo build --release -p blue2th-server
# → target/release/blue2th-server
```

The page is a separate build, needed for `--web-ui` only. It takes the wasm
target (`rustup target add wasm32-unknown-unknown`) and
[`dx`](https://dioxuslabs.com/learn/0.7/getting_started) 0.7.10:

```bash
rm -rf target/dx/blue2th-frontend/release/web
dx build --platform web --package blue2th-frontend --release --debug-symbols false
target/release/blue2th-server --web-ui target/dx/blue2th-frontend/release/web/public
```

`dx` can report success on a bundle it failed to optimise;
[`RELEASING.md`](RELEASING.md) says how the releases check theirs.

## First run

```bash
blue2th-server --pair
```

The backend binds the PC's LAN address on port 4000, announces itself on the
network (`_blue2th._tcp` over mDNS), and prints a **pairing banner**: a
six-character code and the same thing as a QR code, valid for five minutes and
usable once. Leave it running and go to [`PAIRING.md`](PAIRING.md).

On later starts, a backend that has already been paired arms no code and says
so. `--pair` arms a new one whenever you want to pair another phone.

### Options

| Option | Effect |
|---|---|
| `--pair [n]` | Arm `n` pairing codes, 1 to 10 (one when `n` is left out). They are active one at a time: only the active code is accepted, and its banner block, numbered `k/n`, is printed when it activates — the first at start, each next one when the previous is used or expires. Each code works once and for five minutes from its activation; three wrong attempts in total, across all of them, cancel every code. `--pair 2` pairs a phone and a browser from one start. Any other count refuses to start. |
| `--exit-if-unpaired` | With `--pair` only (refused alone): when the codes run out — the last one used, expired or cancelled — and no client paired, log `no client paired: exiting (--exit-if-unpaired)` and exit with status 1. One client paired keeps the backend running. |
| `--bind <host:port>` | Bind address. Overrides the automatic LAN choice — useful when the PC has several interfaces (the backend takes the first routable one) or to listen on `0.0.0.0:4000`. A missing or empty value refuses to start. |
| `--web-ui [dir]` | Serve the page a browser drives the backend with, at `/`, on the same address, port and certificate as the API, and log its address: `web interface: https://<lan address>:4000/`. The files come from `dir` — a relative one is resolved against the working directory — or, when it is left out, from the `web` directory beside the executable. An empty value refuses to start. A directory that cannot be served does not: the backend warns `web interface not served: <path>: <reason>` and runs without the page; fix the directory, then restart. Without the option, no page is served. Opening it: [`PAIRING.md`](PAIRING.md). |

`blue2th-server --help` lists these options and `--version` prints the version. An unknown option, or one given twice, refuses to start.

### Where it keeps its state

Under `$XDG_STATE_HOME/blue2th/` (`~/.local/state/blue2th/` by default):
`auth.json` (the token the phone holds), `offsets.json` (each speaker's latency
offset, by address), `name.json` (the name the app gave this backend),
`identity.json` (the stable id the phone recognises the backend by, whatever its
address). Spotify's refresh token lives in `spotify-token.json` next to them, and
`librespot`'s credential cache under `~/.cache/blue2th/librespot/`.

Deleting `auth.json` forgets every paired phone: the next start arms a pairing
code again.

### Environment

| Variable | Effect |
|---|---|
| `BLUE2TH_BIND` | Bind address, `host:port`, read by **debug builds only** (the dev loop). `--bind` wins over it. A release build ignores it and warns at start; use `--bind` there. |
| `BLUE2TH_SPOTIFY_CLIENT_ID` | The Spotify application's client id (below). Spotify features stay off without it, and the backend says which variable is missing. |
| `BLUE2TH_SPOTIFY_REDIRECT_URI` | The OAuth redirect URI. Defaults to `blue2th://spotify-callback`, which the app registers; leave it alone unless you rebuilt the app with another scheme. |

## Network

The phone must reach the PC on **TCP 4000**, and network search needs **mDNS**
(UDP 5353, multicast). Both devices on the same Wi-Fi network, with no client
isolation between them. On Fedora with firewalld:

```bash
sudo firewall-cmd --add-port=4000/tcp --add-service=mdns --permanent
sudo firewall-cmd --reload
```

From the PC itself, `curl -k https://<lan address>:4000/health` must answer a JSON
status. If it does and the phone still cannot reach it, the path between them
is the problem, not the backend — see the troubleshooting table in
[`PAIRING.md`](PAIRING.md).

## Spotify

The PC becomes a Spotify Connect device; the phone controls it through the
Spotify Web API. Three things to set up once.

**1. A Spotify application.** On the
[developer dashboard](https://developer.spotify.com/dashboard), create an app
with `blue2th://spotify-callback` as its redirect URI and *Web API* enabled. Give
its client id to the backend:

```bash
export BLUE2TH_SPOTIFY_CLIENT_ID=<client id>
```

There is no client secret anywhere: the app signs in with PKCE.

**2. The allowlist.** A new Spotify application is in *Development mode*, where
only the accounts listed under *User Management* may use it. Add the Spotify
account you will sign in with. **Skipping this is the one failure with no
visible error**: sign-in works, playback does not.

**3. Seed `librespot` once.** On the very first run, open any Spotify client,
pick the PC in the Connect device list and play something. That signs `librespot`
in and caches the credentials; from then on it signs in by itself when the
backend starts it. Without this step the device exists but stays invisible to
the Web API, and the app cannot transfer playback to it.

## Running it as a service

A `systemd --user` unit keeps the backend up across logins. Example, in
`~/.config/systemd/user/blue2th-server.service`:

```ini
[Unit]
Description=blue2th backend
After=pipewire-pulse.service

[Service]
ExecStart=%h/.local/bin/blue2th-server
Environment=BLUE2TH_SPOTIFY_CLIENT_ID=<client id>
Restart=on-failure

[Install]
WantedBy=default.target
```

```bash
systemctl --user daemon-reload
systemctl --user enable --now blue2th-server
journalctl --user -u blue2th-server -f
```

For the browser, add `--web-ui` to `ExecStart`.

Pair before enabling the unit, or run `blue2th-server --pair` from a terminal
once while the unit is stopped: the banner goes to the journal otherwise, where
`journalctl` shows it just as well.

## Updating

Extract the new release next to the old one, point the link at it (the same
commands as above), and restart; the old directory can then go. The state
directory is kept, so the phone stays paired and the offsets survive, unless a
section below says otherwise for the version you come from. The app
and the backend check each other's protocol version on every contact: an
*incompatible* status on the phone means one side is behind — the message says
which. In a browser, the message says to reload the page, which comes from the
backend and so matches it again.

### From v0.1.0

- **Update the app and the backend together.** Their protocols do not overlap:
  one side left at v0.1.0 shows as *incompatible*. Install the app over the
  old one, without uninstalling it.
- **Close the state directory**, which v0.1.0 created readable by other users.
  The backend now refuses to start on it, and prints this command:
  ```bash
  chmod 700 ~/.local/state/blue2th
  ```
- **Pair the phone again.** The API is served over HTTPS, and the phone has to
  learn the backend's key: start with `blue2th-server --pair`, then scan the
  code or type it. The offsets survive.
- **Replace `BLUE2TH_BIND` with `--bind <host:port>`**, in a service unit too. A
  release build no longer reads the variable.

v0.1.0 also made its combined sink the default one: the next section applies.

### From a version that made `blue2th_combined` the default sink

Earlier versions made their combined sink the PC's default sink, so every
application's sound — a browser, a notification — went to the Bluetooth
speakers. The backend no longer touches the default sink (#66): Spotify and the
test tone are pinned to the combined sink instead. The first time it builds the
combined sink, it deletes the preference those versions left
(`default.configured.audio.sink` naming `blue2th_combined`, and only that) and
logs a line saying so.

WirePlumber then picks the default itself, and it picks the sink with the
highest priority — often a Bluetooth speaker or headset rather than the PC's own
output. Choose the default once, by hand:

```bash
wpctl status                # find the id of the PC's own output under "Sinks"
wpctl set-default <id>
```

A preference naming any other sink is never touched, so this choice sticks.
