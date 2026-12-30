# blue2th architecture

How the system is built and why. This is the design record: what each part
owns, the decisions that shaped it and the reasons behind them. What is done or
still to do lives in the [issue tracker](https://github.com/tsbdtr/blue2th/issues)
and its milestones; how a release is made is in [`RELEASING.md`](RELEASING.md).

## The problem, and the shape of the answer

The goal is to play the same music on **two classic Bluetooth speakers at
once**, controlled from a phone. Android does not allow it: a third-party app
cannot route A2DP audio to two sinks, because the Bluetooth stack and the A2DP
source role belong to the OS, and dual-A2DP is an OEM feature (Samsung's, for
instance), not a platform one.

So the audio engine lives on a **Linux PC**, where BlueZ and PipeWire give full
user-space control of both the radio and the audio graph, and the phone is a
**remote**. Spotify follows the same logic: the phone cannot forward Spotify's
audio (DRM), so the PC becomes a **Spotify Connect** endpoint through
`librespot`, the phone drives playback through the Spotify Web API, and the
audio goes from Spotify's servers to the PC and from there to both speakers.
The phone never carries audio.

```
 blue2th-frontend (Dioxus / Android)        Spotify Web API
   remote UI, Spotify OAuth   ─────────────▶  play / transfer / volume
        │  HTTPS + SSE                             │
        ▼                                          ▼
 blue2th-server (Rust / Axum, Linux PC)      Spotify servers
   - bluer     → BlueZ (pair, connect A2DP)        │ direct stream
   - librespot → Spotify Connect endpoint  ◀───────┘
   - PipeWire combined sink → fan-out
        ├──────────────┐
        ▼              ▼
   🔊 Speaker 1    🔊 Speaker 2
```

The speakers pair with the **PC**, not the phone. The PC owns the audio source,
`librespot` or a local test tone; the phone owns nothing but the user's
intent.

## Three layers, one workspace

| Crate | Runs on | Owns |
|---|---|---|
| `blue2th-frontend` | the phone (Dioxus 0.7, Android) | The remote UI, the list of known backends and their tokens, backend discovery, the Spotify sign-in redirect. No Bluetooth of its own. |
| `blue2th-server` | the PC (Axum / Tokio) | Everything with a side effect: BlueZ through `bluer`, the PipeWire graph, the `librespot` child process, the Spotify tokens, the persisted state. |
| `blue2th-proto` | both | The serde types both sides speak, the protocol version, and — behind the non-default `pake` feature — the pairing exchange both sides compute (#197). Target-agnostic by rule: it is compiled into an Android app and a Linux binary. |

A single cargo workspace holds the three, with one version for the product:
the app, the backend and the contract are built from one tag and released
together, so a server-only fix still moves the app's version. The number
designates the release, not the crate that changed.

Decisions taken at the start and still standing:

- **REST for control, SSE for what streams**: the Bluetooth scan and the
  now-playing feed. No WebSocket; nothing needed one.
- **OAuth Authorization Code with PKCE** for Spotify. No client secret exists
  anywhere; the phone signs in, the PC holds the tokens.
- **Amazon Music is out of scope**: it has no public playback API.
- **`librespot` stays a subprocess, never a crate.** It is GPL-3.0; the process
  boundary is what lets blue2th be `MIT OR Apache-2.0`. The rule and its
  consequences are in `CLAUDE.md`.

### The phone owns no Bluetooth

The first blue2th was an on-phone app with its own Bluetooth stack: scan, pair
and multi-profile connect through JNI and reflection on hidden A2DP and HFP
APIs. It was kept through the transition to the backend, behind a flag, in case
it became the base of an on-phone LE Audio feature, then deleted once the
backend path was proven on hardware: 2579 lines that compiled on every build
and that nobody was going to revive. Android still exposes no third-party LE
Audio; should it ever, that would be a new stack against a new API, not this
one. What remains of JNI on the phone is two small seams: a multicast lock for
mDNS, and the lifecycle hooks that report presence.

## The control API

The backend listens on the PC's LAN address, port 4000, and serves the routes
below. `--bind <host:port>` overrides the address in every build; `BLUE2TH_BIND`
does too, below `--bind`, in debug builds only; with neither, the first routable
LAN address, and `0.0.0.0:4000` when there is none.

Every route sits under the `/api` prefix (`blue2th_proto::API_PREFIX`, #166)
except `GET /health`, which stays at the root: it carries the version
handshake, so it must answer whatever contract the caller speaks. An unknown
path under `/api` answers 404, without a token, whether or not the browser
frontend is served (below).

| Area | Routes |
|---|---|
| Liveness and pairing | `GET /health`, `POST /api/pair`, `POST /api/pair/start` and `/finish` |
| Bluetooth | `GET /api/adapters`, `GET /api/devices`, `GET /api/scan` (SSE), `POST /api/devices/{addr}/connect` and `/disconnect` |
| Playback targets | `POST /api/devices/{addr}/select` and `/deselect`, `POST /api/devices/{addr}/offset`, `GET /api/targets` |
| Local transport | `POST /api/play`, `/api/pause`, `/api/stop`, `/api/volume`; `GET /api/playback` |
| Spotify | `/api/spotify/start`, `/stop`, `/status`; `/api/spotify/auth/url`, `/auth/callback`, `/auth/status`; `/api/spotify/play`, `/pause`, `/next`, `/previous`, `/volume`; `GET /api/spotify/now-playing` (SSE) |
| Client | `POST /api/client/presence`, `GET` and `POST /api/config` |

The API is served over TLS (#195), on that same address and port. There is one
listener, and each connection is dispatched on its first byte: a TLS handshake
record goes to the full router, anything else to a small plain-HTTP router. One
port rather than a second listener, because the callers that still speak plain
HTTP must get an answer that tells them what to do, not a refused connection:
an app paired before TLS, and a browser on a typed `http://` address. The plain
side therefore answers three things and runs nothing else:

- `GET /health`, reduced to the protocol range and a placeholder version, so
  that an app too old to speak TLS reads the backend as *update the app* rather
  than *unreachable*, and the release version stays off the clear side;
- a permanent redirect to the same path over `https://` for any other `GET`
  outside `/api`, which is what a browser needs;
- `426 Upgrade Required` under `/api` and for every other method, answered
  without reading the token: the plain router holds no API handler, so a
  command sent in clear is never run, whatever it carries.

### The browser frontend

With `--web-ui`, the backend also serves the browser build of
`blue2th-frontend` at `/` (#161, `web_ui.rs`), on the same listener and
certificate. The page and the API then share an origin, so there is no CORS
layer to open. The files are read from disk — `web/` beside the executable, as
the release tarball ships it, or the directory given — rather than embedded in
the binary, so building the server needs neither `dx` nor the wasm target. A
directory that cannot be served is a warning, not a refused start: the phone
does not need the page.

The page is mounted beside `ROUTES`, as the router's outer fallback, and is not
in that table: it is a set of files, with no method and no guard to declare. It
is **public**: a browser has no token before the page has loaded, and the page
holds no secret. Every API route keeps its guard.

What answers a path no route matches, in order:

- `/api` and anything below it: 404, never the page, so that a client calling a
  route this version lacks reads an error rather than HTML. The nested API
  router does this on its own except for `/api/` and a doubled leading slash,
  which the page's handler refuses itself — by path segment, since `/apiary` is
  not the API;
- any method but `GET` and `HEAD`: 405;
- a file of the directory: that file, or its precompressed `.br` when the
  browser accepts one, with the type of the original;
- under `/assets/`: 404. A script an older page asks for is gone, and HTML in
  its place would only hide that;
- a last segment without a dot: `index.html`. It is a route of the page itself,
  such as `/settings`, which only the page's router knows, and a reload there
  must find its way back;
- anything else: 404.

A file found under `/assets/` is cached for a year, as `immutable`: `dx` puts a
hash of the content in its name, so a changed file has another name. Everything
else, every 404 included, is `no-cache`: `index.html` names the current assets
under a fixed name, so it is revalidated on each load, and a reload is enough to
follow a backend moved to another version, in either direction. A remembered
404 could hide a file the next version brings.

Every answer of the page carries `Content-Security-Policy: frame-ancestors
'none'`: no other site may show the page in a frame, where a click meant for
that site would land on the speakers' controls. The API's answers carry neither
header.

The plain-HTTP side serves none of this: it redirects to `https://`, as above.

### TLS: a self-signed certificate on a persistent key

Of the options surveyed in #193, one fits a backend on a home LAN:

- a public certificate for a private address needs a domain, and the
  infrastructure to prove it owns it;
- a private CA has to be installed on every device, and an Android app ignores
  a user-installed CA unless it opts in;
- encryption at the application layer cannot protect a browser, whose page and
  script arrive in clear, and costs every request and every stream;
- TLS with a pre-shared key has no browser support;
- a **self-signed certificate, pinned by the app**, needs nothing from anyone.

The app's pin (#196) is the SHA-256 of the certificate's public key, not of the
certificate: a certificate is reissued whenever it stops describing the
backend, and a reissue keeps the key, so the pin still matches and no phone has
to pair again. The key is an ECDSA P-256 key in the state directory, generated
once.

The certificate is kept on disk and reissued **at start only**. A browser ties
the exception its user accepted to the certificate, so a certificate that
changed on every start would warn on every start; and the listener is bound
once, so there is no running server to hand a new one to. A start reissues it,
on the same key, when it is missing or unreadable, when it certifies another
key, when its IP address or its `.local` name is not the backend's any more,
when it is close to expiry, and when it is not valid yet (the clock moved
back). Each reissue logs its reason, and that a browser will warn again.

A key file that exists but cannot be read or parsed **refuses the start**
instead of being replaced: it may be recoverable, and an overwritten one is
not. The refusal says how to start over: delete it, after which every client
must pair again. A key generated next to an existing `auth.json` also mints a
new token, since that token predates TLS and travelled in clear.

A browser holds no pin. It warns once per certificate, and the fingerprint the
backend logs at every start is the only check its user can make before
accepting. That line is printed whether or not a code is armed, since a browser
can meet a new certificate on any start.

**Plain HTTP for development.** `BLUE2TH_PLAIN_HTTP=1` serves the whole router
in plain HTTP, as before TLS, with no key, no certificate and no token rotation.
It exists because the `dx serve` proxy of dx 0.7.10 speaks no TLS, so the
browser development loop of #160 needs a plain backend. It is read by debug
builds only, and binds a loopback IP address only: the token travels in clear
in this mode, and loopback keeps it on the machine. Any other value, or the
variable in a release build, is ignored with a warning, and TLS is served.

### Authentication and pairing

Every route requires `Authorization: Bearer <token>`, with two exceptions that
exist for a reason each. `GET /health` is open so that a phone holding a wrong
or missing token reads the backend as *not paired* rather than *offline* — the
two states are fixed differently, and an open probe is what tells them apart.
The pairing routes — `POST /api/pair`, `/pair/start` and `/pair/finish` — are
open because they are how a client gets a token in the first place.

Pairing is therefore the one door, and everything rests on the code behind it
being short-lived, one-shot and rate-limited: a six-character code with
unlimited attempts is not a secret. The code is armed on a first run, whenever
the token store is missing or unreadable (a fresh token has just invalidated
every phone, so someone must be able to pair again), when a new TLS key replaced
a token that travelled in clear (the same reason), and otherwise only on
`--pair`. With `--pair <n>` the codes are active one at a time, each for five
minutes from its activation; a code works once, and three failed attempts,
counted once across every code and every pairing route, cancel them all. Every
refusal reads the same, so the routes cannot be used to enumerate. The
code reaches the phone typed by hand, or as a QR carrying a `blue2th://pair`
deep link with the address, the name and the code in one scan.

The token, the code and the commands they authorise travel inside TLS: the
plain side of the listener never reads a token. The token is persisted `0600`
on the PC and per backend on the phone. A `401`
surfaces in the app as *not paired*, distinct from a backend that cannot be
reached at all.

### The app's side of TLS: a pinned key

The app trusts a backend by its key, never by an authority (#196). Each backend
entry holds, next to its token, a **pin**: the SHA-256 of the whole DER of the
certificate's `SubjectPublicKeyInfo`, stored as 64 lower-case hex characters.
Anything else stored there — empty, another length, upper case — is no pin,
and leaves the entry not paired.

The `/health` check that opens a pairing accepts any key and records the one
its handshake presented; the pairing calls that follow are pinned to it. That
first handshake is not trusted on its own (#197): the native app pairs through
SPAKE2 on the code (`blue2th_proto::pake`, `spake2` on `Ed25519Group`, the app
as side A, the backend as side B), `POST /api/pair/start` then
`/api/pair/finish`. Each side proves it derived the same key with an HMAC over
the **binding** — the SHA-256 of the SPKI the app pinned, which the backend
computes from the key it serves — under a label of its own. A relay holding
the code still computes its proof over its own key, and the backend refuses
it as a counted failure. The code never travels, and the app keeps the token
only once the backend's own proof checks out. In the plain-HTTP debug mode
both sides bind to the fixed label `blue2th-plain-http`, which a TLS backend
never accepts. `start` is limited to five requests per source address in a
sliding ten seconds, and the backend holds one session at a time, for thirty
seconds. The browser keeps `POST /api/pair`, inside its own TLS.

The verifier is a custom `rustls` `ServerCertVerifier`, on the `ring` provider,
handed to `reqwest` through `use_preconfigured_tls`. It **ignores** the server
name, the IP, the validity dates and any intermediate: the certificate is
self-signed, its IP follows the DHCP lease, and a phone with a wrong clock must
not refuse a known key. It **checks** that the end-entity certificate's SPKI
hashes to the pin, and still verifies the TLS 1.2 and 1.3 handshake signatures
with the provider's algorithms, so a peer replaying the pinned certificate
without its private key is refused.

There is no global verifier state. Every call builds its client from the entry
it targets — the URL and that entry's pin, through `tls::client_for`: the
active backend's calls and its now-playing feed, the probe, the config push
and read, the pause and release sent to a backend being left or removed, the
settings page's *Test*.

**The token never travels on a connection its entry's pin did not verify.** On
the phone an entry is paired only with a valid pin, a token and an `https://`
address; a debug build also pairs an `http://` address with a token, for a
`BLUE2TH_PLAIN_HTTP` backend. Any other entry fails fast as *not paired*,
before a request is built. The probe of an `https://` entry without a pin runs
unpinned, and carries no `Authorization`. So an entry paired before TLS — an
`http://` address, a token, no pin — reads as *not paired* in a release build
until it is paired again, which pairs over `https://` and rewrites the address.

A refused key is **identity changed**, a state of its own: a typed
`PinMismatch` inside the `rustls` error, recognised by type along the error's
source chain, never by its message. It is not *unreachable*: a handshake
happened, and the backend answered with another key — a regenerated
`tls-key.pem`, or another machine at the address. It outranks every other
status, counts as a failed probe, blocks every action, and parks the
now-playing feed until the entry's pin or address changes or another entry
becomes active. Pairing again is the fix.

The pin is not the fingerprint the backend logs for browsers: that line hashes
the whole certificate, which a reissue changes while the key, and so the pin,
stays. The two values never match, and are not meant to be compared.

The browser build holds no pin: its `fetch` does the TLS, and its user's
certificate exception stands in for it.

### Identity and discovery

A backend is identified by a stable id it mints once (`identity.json`), not by
its address: a new DHCP lease used to break every call and re-pairing created a
second entry for the same machine. The id and the backend's name are published
over mDNS as `_blue2th._tcp.local`. The phone browses for it, in pure Rust
(`mdns-sd`), holding a Wi-Fi multicast lock through JNI because the Wi-Fi driver
otherwise filters multicast frames to save power. A known backend found at a new
address is repaired in place, token and local name kept; an unknown one is
offered for the normal pairing flow. Discovery announces, it never
authenticates.

The announced host name is `blue2th-<hash of the id>.local` (#195), and it is
the name the certificate carries. It is derived from the id because the id is
base64url, whose `_` and upper case a host label cannot carry, and because the
machine's own name is already claimed on the LAN by avahi. Two backends that
announce the same host name hold the same id — a copied state directory, most
likely — so `mdns-sd`'s conflict rename of that name is logged as a warning
that says so. The certificate is not reissued for it: the derived name is still
the backend's. A rename of the instance name, `blue2th` on every backend, says
nothing of the kind and is not logged.

### Protocol version

`blue2th-proto` carries a protocol version, compiled into both sides and
compared on every contact, since the phone and the PC are updated by hand at
different times and a gap between them is the normal state. The app names the
side to update; the comparison never trusts what a payload says about itself. In
the browser the message says to reload the page instead: the page comes from
the backend it talks to, so only a tab left open across an update can differ.

## The audio path

### Speakers, selection, and the combined sink

The backend scans, pairs, trusts and connects speakers through `bluer`; a
connected A2DP speaker appears in PipeWire as a sink. Playing to two of them is
a **combined sink**: a shared null sink that the source plays into, and one
**delay branch** per selected speaker from that null sink to the speaker's sink.
The server builds it natively, from a `pw_main_loop` thread of its own
(`graph_pw.rs`): the null sink is an `adapter` node its connection owns, and
each branch is a `libpipewire-module-filter-chain` holding one builtin `delay`
node, loaded into the server process (#81). A branch appears as two nodes:

- `blue2th_delay.<n>.in`, the capture side, with `node.autoconnect = false`:
  nothing links it on its own. The server links the combined sink's
  `monitor_FL`/`monitor_FR` ports into its `input_FL`/`input_FR` through
  `link-factory`, pairing ports by `audio.channel`. Those links belong to the
  server's connection and die with it.
- `blue2th_delay.<n>.out`, the playback side, with `target.object` set to the
  speaker's node and `node.dont-reconnect = true`, so a speaker that goes away
  never has its branch moved onto the PC's own speakers (#67).

A branch is live only when both its monitor links and its links into the
speaker are present; a dead one is unloaded and reloaded alone on the next
pass. The operator view is `pw-link -l`, which shows the monitor → delay and
delay → speaker links, and `pw-dump`, which shows `"delay:Delay (s)"` in each
`.in` node's `Props`; `pw-top` shows what is running. Every non-empty selection
goes through the combined sink, one speaker included; a separate
single-speaker path once existed and was dropped because two paths meant two
sets of defects.

The server **never writes the PC's default sink** (#66): the sources are pinned
to the combined sink rather than routed to it through the default. `librespot`
gets the combined sink as its `--device`; the test tone is a PipeWire stream the
server generates itself (`tone.rs`), a 440 Hz sine named `blue2th_tone` with
`target.object` set to the combined sink, `node.dont-reconnect = true` and
`node.dont-fallback = true`, so a combined sink torn down mid-tone, or missing
when the tone starts, never has it sent to the PC's own speakers. The
rest of the desktop's sound stays on whatever default the user chose. The only
default the server ever touches is a `default.configured.audio.sink` naming the
combined sink exactly, which earlier versions left behind: the first build
deletes it.

Classic A2DP gives two speakers no shared clock, so they drift apart by a fixed
amount that depends on the speaker. Each branch carries a **latency offset**
the user tunes from the phone, 0 to 750 ms, applied as the delay of that
branch's `delay` node, with nothing added (the 50 ms base of the
`module-loopback` branches of #79 was dropped in #81). The delay node is loaded
with a `max-delay` of 1 s, and an offset change is set on it live, as a `Props`
parameter, without unloading anything: the other speakers are not touched.
Each speaker is reconciled alone: a missing branch is loaded alone, an
unwanted one unloaded alone. Every branch loaded is reloaded once more, alone,
on the first pass at least five seconds later: a branch can come up linked and
silent, and a second load that far after the first starts it (#75). Offsets are
remembered by speaker address and restored when that speaker is selected
again, across restarts.

The selection is capped at five speakers. It separates the **intent** — the
addresses the user asked to play on — from the live selection: losing a
speaker's radio prunes the latter and leaves the former alone, so a returning
speaker is re-selected without the user pressing anything, and only an explicit
deselect clears the intent. Routing is rebuilt only when the selection actually
moved, because the reconciliation runs on every `/api/devices` poll and tearing the
PipeWire graph down every couple of seconds would cut the audio.

### The router is the graph thread's actor

The routing logic (`AudioRouter`, `audio.rs`) is owned by the graph thread and
runs there, against the loop's own state, through the synchronous `Graph`
trait (#147). Nothing else holds it and nothing is locked. A handler sends one
message per operation through `RouterHandle` — route to this selection, read
these speakers' volumes, set them, retune this branch, repair — and awaits the
answer on a `oneshot`, so a request that waits costs a suspended task, not a
thread. One message is one uninterrupted read–decide–write sequence, and
messages run in the order they were sent (`router_actor.rs`).

The wait is bounded for a request and unbounded for a background task:

- A **request** carries the instant past which the thread no longer starts
  it, 300 ms after it was sent (#146): taken out of the queue later, it is not
  run. Every graph call of a started message shares one deadline, 1.6 s after
  its start, and the handler stops waiting after 2 s (#145). In both cases the
  request answers 503 "the audio graph is not answering" — `GET /api/playback`
  answers the commanded level and `audio_graph: unresponsive` — and nothing
  reaches the graph for it afterwards: a message whose caller left is skipped.
  A started message whose graph call the daemon leaves unanswered until that
  shared deadline answers the same 503 (#147); what it did before the stall
  stays done.
- A **background** message — the routing applier's, a repair pass's — carries
  no deadline and is never given up: a repair delayed is better than a repair
  dropped.

The queue coalesces only what is safe to. Identical volume reads waiting
together are answered by the one read that ran, and a volume set is superseded
by a later one naming every one of its sinks: it is not applied, and
`POST /api/volume` answers 200 with the current playback state. Routing messages
are never merged. A selection change is applied by a single background
applier, which stamps the selection it read with a routing generation; a
message whose stamp is outdated when it starts is not run, so the graph only
receives the latest selection.

`librespot` is never spawned from the graph thread: the routing message
answers the node name to point it at, and the spawn stays on a tokio worker,
because the child is bound to the life of the thread that forked it (#122). A
graph thread that dies is replaced on the next message, with a new router: the
branches the previous one owed a confirming reload were modules of its own
connection, and died with it.

### Repair

A repair pass reconciles the combined sink against the selection, and runs
only while something plays. Its graph work is one message, whose answer says
whether it routed, whether it changed the graph and whether the re-target
failed. Four things wake one (#80):

- **Registry events.** The graph thread already receives every registry
  `global` and `global_remove` to keep its mirror; for an `Audio/Sink` named
  `bluez_output.<address>` it also emits `SinkAppeared` or `SinkVanished`. The
  server wakes a pass only for a sink a *selected* speaker names, so a speaker
  left out of the selection, or the PC's own output, changes nothing. A
  returning speaker's branch is loaded from its sink's own event rather than
  from a poll that could come before the bluez5 module had created the sink
  (#75). Events queued together are drained together and run one pass.
- **The confirmation timer.** It sleeps until the earliest confirming reload
  falls due, five seconds after the load, and runs one pass for it. The graph
  thread publishes that instant after every message, so the timer asks for
  nothing. A pass
  that cannot take the reload (nothing plays, the graph cannot be read) leaves
  it armed, and the timer tries again one gap later or at the next load,
  whichever comes first. The next routing takes it too.
- **The safety net.** Every 30 s, for what no event reports: the combined sink
  destroyed by hand, or a branch ruled dead.
- **A reconnection.** When the connection to the daemon is lost, the graph
  thread reconnects on its own after 1 s, 2 s, 5 s and 10 s, then every 30 s;
  once back, it re-reads the registry and emits one `Reconnected`. Messages
  run during the outage fail.

A pass that changed the graph logs what woke it; one that changed nothing stays
silent.

### Auto-reconnect

The backend also dials remembered speakers itself: the persisted intent is the
list, and a paired-but-disconnected address is re-dialled at startup, then on a
per-address backoff (15 s, 30 s, 60 s, 120 s, then three attempts at a
five-minute cap before it is given up on). The policy is pure and clock-free —
the time comes in as a parameter — which is what makes the retry ladder
testable; the BlueZ dial itself is not. It only *connects*: selection and
routing stay with the reconciliation above, so the graph is never rebuilt
twice. It never *pairs*: an address that lost its bond is refused rather than
bonded unattended. A disconnect from the app **dismisses** the address rather
than forgetting it — intent and offset are kept, and the backend stops dialling
until the user asks again. It must not fight the user.

### Spotify

`librespot` runs as a child process named after the backend, with its output
sent to the combined sink, in Spotify Connect mode. Two details are not
obvious:

- **`--system-cache` is required.** In plain zeroconf mode `librespot` only
  advertises itself and is never logged into the account, so it does not appear
  in the Web API's device list and playback cannot be transferred to it. The
  first run needs one manual pick of the device in a Spotify client to seed the
  credentials; the cache logs it in by itself from then on.
- **Autoplay is off explicitly.** Spotify refuses to hand `librespot` the
  autoplay context it asks for at the end of a queue, so the feature only logs
  errors; off, the behaviour is the same and the log says what happened.

The phone signs in with PKCE and hands the code to the backend through the
`blue2th://spotify-callback` deep link; the backend exchanges it, holds the
tokens, refreshes them silently before expiry, and persists the refresh token
so a restart does not send the user back through the browser. The refresh
token is dropped only when Spotify itself rejects it, never on a network
failure. Transport resolves the backend's device by name and transfers
playback to it rather than driving whichever device is active, which is also
what keeps transport working after the backend is renamed. Now-playing is
pushed to the phone over SSE.

The backend owns the Connect level too (#58). `librespot` applies that level
before PipeWire sees a sample, so it is a separate control from the local
`/api/volume`: the poll reads it from `/me/player` into now-playing's
`volume_percent`, and `POST /api/spotify/volume` writes it through the Web API,
targeting the backend's own device. Every `librespot` start is
`--initial-volume 100`, so a respawn — a re-routing, a rename, a fresh
`/api/spotify/start` — snaps the level back to full scale; the start marks the
respawn, and the policy in `spotify_volume.rs` writes the last chosen level
back at the next poll, keeping the mark until the write succeeds. Without a
mark, a level seen changing is a choice made in some client and is adopted, not
fought. The `spotify_volume_lock` setting pins the level to 100 instead:
`POST /api/spotify/volume` is refused with a 409 that names the lock, and the poll
re-asserts 100 whenever it sees anything else. The app's own bar for that level
is #120's.

Running the backend under the name the app gave it matters twice: it is the
Spotify Connect device name, and the name the Web API lookup matches on.

The child's lifetime is bound to the server's twice (#122): the child carries a
parent-death signal (`PR_SET_PDEATHSIG`, SIGTERM) so it dies with the server
however the server goes, and the server itself handles SIGTERM/SIGINT by
stopping the Spotify source cleanly and leaving the PipeWire graph in place.

### Presence and the watchdog

Playback deliberately keeps going while the app sits in the background, so the
backend needs some other way to notice that nobody is there: a swipe-away, a
crash or a dropped network would otherwise leave the PC streaming to nobody.
The app already holds the now-playing SSE stream open for as long as it runs,
so that connection is the heartbeat, with no extra traffic.

Losing it is ambiguous on its own, because Android freezes a backgrounded app,
which drops the connection while the user is deliberately listening. So the app
reports what it is doing through `POST /api/client/presence`, from the activity's
lifecycle hooks (`onStart`, `onStop`, and `onTaskRemoved` in a small service,
the only reliable signal for a swipe out of recents), and the grace period
follows: short in the foreground, where only a crash can cut the feed; long —
thirty minutes — in the background, where the freeze is expected; and a *gone*
report pauses at once. Any report other than *gone* also restarts the idle
clock, because it is positive evidence the app is alive: otherwise a *foreground*
report after a long background idle would apply the shorter grace to time
already spent under the longer one and pause at the next tick. A foreground
service with its permanent notification would stop the freeze outright; it is
the price to pay only if the compromise bites.

## The app

The app holds a list of **named backends**, one active at a time, persisted in
`SharedPreferences`, each with its address, its token, the pin of its key, its
pairing method and the backend's stable id. Every switch goes through one function, so the status
card and the settings page cannot drift apart. Unconfigured means unconfigured:
with no backend, calls fail fast instead of timing out against localhost.

Each entry's name is pushed to its backend, which adopts it. Three per-backend
settings travel over `/api/config`: whether a returning speaker is reintegrated
mid-playback (it can move the target sink and respawn `librespot`), whether the
backend dials remembered speakers, and the backend's name.

The design tokens live in `docs/design/tokens.css` and reach the app through
`blue2th-frontend/tailwind.css`, which `dx` regenerates into
`assets/tailwind.css`; `main.css` speaks only that vocabulary.

The native client's TLS runs on `rustls` with `ring`, whose build script
compiles C for the target: the Android lint (`scripts/clippy.sh`) needs the
NDK's compiler, although clippy links nothing.

The app is not a Bluetooth controller, and `cargo test` does not run its Dioxus
components: what the phone renders is specified in writing and checked on the
phone. The browser build is driven end to end instead (below).

## Testing philosophy

Pure logic is unit-tested; the hardware boundary — BlueZ, PipeWire, `librespot`,
a real speaker, the Android lifecycle — is validated by hand and kept out of CI.
The code is shaped for that: policies take the clock as a parameter, selection
models take the live state as a slice, the audio module hides PipeWire behind
one interface. A test whose name is the claim beats a comment that states a
fact, and an empty value is guarded explicitly wherever a prefix or a substring
is compared; both rules, and the defects that taught them, are in `CLAUDE.md`.

`scripts/e2e.sh` covers the browser frontend and the real server together (#49),
in a container without network. The fakes sit outside our code, where the
hardware is: `python-dbusmock` answers as BlueZ on a D-Bus of its own, a speaker
is a loopback sink named as PipeWire names a Bluetooth one, `librespot` is a stub
on `PATH`. PipeWire and WirePlumber are the real ones, so a scenario judges
playback by what each speaker receives. It does not cover the radio, codecs,
latency or volume, nor Spotify.

## Known limits

- **Synchronisation is tunable, not perfect.** Classic A2DP has no shared clock;
  the per-speaker offset compensates. Automatic calibration is a tracked idea,
  not a feature.
- **`librespot` is unofficial**, requires a Premium account, and can break when
  Spotify changes its protocol. The Spotify application must list the account
  on its Development-mode allowlist, or playback fails with no visible error.
- **The audio path runs in the server process.** The delay branches are
  loaded into `blue2th-server` itself (#79, #81), so a crashed server cuts the sound
  at once, where the `pactl`-era modules outlived it (#78).
- **Background listening on Android** rests on presence reports and a grace
  period rather than a foreground service.
- **The certificate is reissued at start only.** A backend running for more
  than a year serves an expired certificate until it restarts: a browser says
  so, the app does not care, since it checks the key. And a browser warns again
  after every reissue, a new LAN address included.
- **A host-name conflict is seen at start-up only.** `mdns-sd` 0.21.5 detects a
  conflict while it probes its own names, so it is the backend that starts
  second that renames, and logs the warning; one already announcing never
  does. A responder that does not defend its name against a probe triggers no
  conflict at all.
