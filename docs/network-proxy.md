# Network proxy and DNS

DegenView follows a proxy for everything it sends over the internet: market data, live price feeds,
updates, link previews, webhooks, AI requests and chart sharing. It was added for users whose VPN or
network publishes a proxy (a Windows user running Karing in system-proxy mode, say) and who could
only start the app from a launcher that set `HTTPS_PROXY`. Host names can also be looked up through
DNS over HTTPS ([below](#dns-over-https)). Code: `src/service/net/` (`proxy/`, `dns/`, `current.rs`
for what is in force, `agent.rs` where agents are built); page: Settings ▸ Network
(`src/ui/settings/network/`).

## The setting

`ProxyConfig`, the local `net.proxy` setting (never synced: it names this Mac's own network;
classified in `sync::record::policy`).

| Mode | Behaviour |
| --- | --- |
| System (default) | The `ALL_PROXY` / `HTTPS_PROXY` / `HTTP_PROXY` variables (and lowercase), then the operating system's proxy. |
| Manual | The server typed on the page: HTTP (`CONNECT`) or SOCKS5, host, port, optional user name. |
| Off | Direct, whatever the system or environment says. |

The manual proxy's password is never in SQLite: `keychain::proxy_password::ProxyPasswordStore` (service
`es.nico.degenview.network`). It is read only when a user name is set, so nobody without one is
prompted. `DEGENVIEW_NO_KEYCHAIN` keeps it in memory. The page asks `is_saved` every frame, so
no call to the storage happens under a lock it takes (`keychain::cached_secret`: a short `state`
lock for the page, a separate `io` lock for the reads and writes).

The no-proxy list (`no_proxy`, comma/semicolon/space separated) adds to every mode but Off. A bare
domain also covers its subdomains (as `curl` reads `NO_PROXY`); `*.x`, `.x`, `10.1.*` and `*` work;
address ranges (`10.0.0.0/8`) are refused with a message, because the matcher is `ureq`'s.
Local hosts **always** connect directly, decided by what the host *is* (`bypass::is_local`):
loopback, `10/8`, `172.16/12`, `192.168/16`, `169.254/16`, IPv6 `::1`, `fe80::/10`, `fc00::/7`
(also as IPv4-mapped), `localhost`, `*.localhost` and `*.local`. A public name that merely starts
like an address, `10.example.com`, goes through the proxy. `ureq` can only match the spelling of a
host, so it cannot make this decision; the agents are picked per request instead (below).

`<local>` is a rule, not an expression: every name **without a dot** (`intranet`, `nas`) connects
directly. It comes from the typed list, the environment's `NO_PROXY`, Windows' `ProxyOverride` or
macOS's "Exclude simple hostnames"; `bypass::entries` keeps it out of `ureq`'s list and
`Resolved::skips` applies it.

What the page checks depends on what it shows: the port only for a manual proxy, the no-proxy list
unless the proxy is Off. A leftover typo in a hidden field never blocks switching mode.

`Spec.host` is the bare name or address: an IPv6 proxy has no brackets in it (`::1`, however it was
typed or read from a URL), so a socket can dial it as it is; `Spec::build` brackets it for the URL
`ureq` wants, and `describe` for the status line. Credentials need no escaping by us: `ureq`
percent-encodes them when it builds the proxy. A complete manual proxy that still cannot be built is
shown as a problem on the page (`Status::problem`); it is never dropped silently into direct
connections.

## DNS over HTTPS

`DohConfig`, the local `net.doh` setting (off by default, never synced), is separate from the proxy
setting and saved on its own, so an unfinished proxy never holds it up. With it on, host names are
looked up through an RFC 8484 server (`dns/`). A failure is a failed lookup: the app never falls
back to the system's DNS, which would tell it what was asked.

**Servers.** Cloudflare, Google, OpenDNS, or a typed `https://` URL (no credentials, query or
fragment). The three presets carry their addresses (`dns::config::PRESETS`), so reaching them asks
the system nothing; a typed name is looked up by the system, a typed address is not. A server must
answer over **HTTP/1.1**, the only version `ureq` speaks: Quad9 answers 505, so it is not offered,
and a typed one says why. The page tries the saved server (`dns::probe`, past every cache) when it
shows it, and on "Test again".

**What the system still looks up** (`dns::rule::SystemNames`, `dns::hosts`):

- this computer and the local network: `bypass::is_local`, names without a dot, `.lan`,
  `.internal`, `.home.arpa`, `.home`, `.corp`, `.intranet`, `.private`, `.localdomain`;
- names in the hosts file;
- hosts that skip the proxy (the typed list and the source's own), and the setting's own list
  ("Names your system looks up"), for split-horizon names such as a company's. A bare `*` is
  ignored here: it turns the proxy off for every host, not this setting;
- the proxy's own name and the DNS server's, which are needed before anything can be asked.

**Behind a proxy** the proxy looks the destination up, as without this setting. `ureq` asks the
agent's resolver for the proxy's own name, which is why that name is the system's.

**Lookups** (`dns::client`): A and AAAA are asked at once; one failing does not lose the other, and
once one has answered the other gets a second more. Only the addresses of the name the question's
own chain of aliases ends at are taken (`dns::wire`). Answers are kept for what is left of their
TTL (less the HTTP `Age`, RFC 8484 §5.1), at most 1 h and 30 s when a family is missing; one with
nothing left is not kept. Unknown names are kept 30 s, a failing server 3 s. Connections that want
one name share one question. A change of any network setting empties the cache. Addresses alternate
between the families, IPv4 first. The page's server check is such a lookup and needs an address.

Live trading follows it too: `proxy::BrokerNetwork` answers the crate's `Network::resolve` with
`dns::over_https_addresses` (REST requests), and its account stream dials with `dial` (which
resolves with `dns::resolve`). A server that fails fails the request; the system is never asked
after it. **Not covered:** CloudKit and anything else the operating system does itself.

## Where the OS proxy comes from

- **Windows**: `HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings` (`ProxyEnable`,
  `ProxyServer`, `ProxyOverride`) through `windows-sys` (`Win32_System_Registry`, no new crate).
  `ProxyServer` is either `host:port` or `http=…;https=…;socks=…` (HTTPS entry preferred, then HTTP,
  then SOCKS5). `<local>` in `ProxyOverride` is kept as a rule (below). A PAC script
  (`AutoConfigURL`) is **not** followed.
- **macOS**: `scutil --proxy` (HTTPS, else HTTP, else SOCKS; `ExceptionsList`, and `ExcludeSimpleHostnames` as the `<local>` rule; the
  latter is read from a fixture, not yet seen on a real Mac). A process spawn: it
  runs when the proxy is applied or refreshed, on a worker, never in a frame.
- **Linux**: no system setting; environment and manual only.

Parsers are pure and tested on every platform (`os/scutil.rs`, `os/server_list.rs`); only the
registry call (`os/registry.rs`) is `cfg(windows)`.

## How it reaches the code

- `net::current` holds the process-wide state: both settings, the resolved proxy `Resolved`
  (server, `ureq::Proxy` that knows what to skip, source), the names left to the system, and **one**
  generation that counts every change of any of them. Nothing is resolved before
  `net::init(&store)`, so tests and tools connect directly. In System mode the proxy is read again
  when older than 30 s: `current::refresh_if_stale`, which blocks, is called only where a worker is
  about to connect (`FollowingAgent::get_for`, `agent::for_url`, `tunnel::dial`, a live feed's
  route check), so a VPN client switching its proxy on or off is followed without a restart.
  `snapshot`, `route`, `generation` and `proxy_status` are cheap reads.
- `init` runs at both entry points: `run_gui_with` and `run_alert_agent`. The alert agent is a
  separate process: its loop calls `net::follow(&store)`, which every 2 s reads both saved settings
  and applies what changed, and re-reads the password every 30 s for a manual proxy with a
  user name (`ProxyPasswordStore::read_fresh`, past the per-process cache), so a change made in
  the app reaches it without a restart.
- **Only `service/net` opens connections.** `layout_tests::only_the_network_layer_opens_connections`
  fails if other production code builds a `ureq` agent, uses `ureq::get` and friends, opens a
  `TcpStream`, resolves with `ToSocketAddrs` or calls `tungstenite::connect`. Per call:
  `net::agent::for_url(url, |config| …)`. Kept in a struct or a static:
  `net::agent::FollowingAgent::get_for(url)`, which holds a proxied and a direct agent per
  generation (rebuilt after a change) and hands out the one the host calls for: `net::http`,
  the webhook, snapshot and FX transports. `llm::HttpProvider` keeps a `FollowingAgent` too and
  asks it per request, so building the client on the frame reads nothing from the system. Every
  agent resolves with `dns::AppResolver`; the one that talks to the DNS server uses
  `dns::client::Bootstrap`. `egui_extras` is built without its `http` loader, which would fetch
  images past both settings.
- **Redirects are followed by hand.** A `FollowingAgent`'s agents never follow them (`ureq` would
  keep the first hop's proxy or direct choice and match later hops by spelling only, so a redirect
  to `127.0.0.1` would reach the proxy). `get_following` / `head_following` (market data, images,
  FX) pick the agent for every hop, up to 5, resolve each `Location` as RFC 3986 says (dot
  segments removed, fragment dropped; `agent::resolve_location`), and send the caller's headers only
  to the host the request started at. The webhook, snapshot, AI, link-preview and update agents refuse redirects
  (update's own checked chain stays on its allow-list).
- **Which certificates are trusted.** `ureq` uses the bundled public roots (`webpki-roots`,
  Mozilla's list) for HTTP. Where the app does the TLS handshake itself, `net::tls::client_config`
  decides: the WebSockets (`net::ws::handshake`) and a custom source's PostgreSQL server. It trusts
  the bundled roots **and** the system's. The system's alone are not enough on Windows, which
  fetches most roots only when a program first verifies a certificate through the system's own API;
  reading the store does not count, so on a new machine the live feeds failed with `UnknownIssuer`.
  The bundled ones alone are not enough behind a proxy that inspects TLS, whose root only the
  system has (HTTP requests do not trust such a root). Live trading's account stream makes its own
  handshake inside `degenview-brokers` and still trusts the system's roots only.
- **One host is trusted with a root of its own** (`net::trust`). The Moscow Exchange's ISS service
  (`iss.moex.com`) is certified by the Russian Trusted Root CA, which no public list of roots has, so
  an ordinary agent refuses it ("self-signed certificate in certificate chain").
  `net::http` asks that one host with a second `FollowingAgent` whose only root is
  `assets/certs/russian_trusted_root_ca.der`; no other host is asked with it, and a redirect leaves
  it by the same agent, so a certificate that CA issued for another name is refused as anywhere. The
  file is the root from the Ministry of Digital Development's own download
  (`gu-st.ru/content/lending/russian_trusted_root_ca_pem.crt`), the same one `iss.moex.com` sends at
  the end of its chain (SHA-256 `D2:6D:2D:02:31:B7:C3:9F:92:CC:73:85:12:BA:54:10:35:19:E4:40:5D:68:B5:BD:70:3E:97:88:CA:8E:CF:31`,
  checked 2026-12-15; a test holds the bytes to it). It is valid until 2032-02-27: renew the file
  and the test's fingerprint together (`openssl s_client -showcerts -connect iss.moex.com:443`,
  the last self-signed certificate, `openssl x509 -outform der`). Anyone who holds a key that CA
  certifies could answer as that host, which is why the root is trusted for it alone and the
  venue's answers are only prices.
- **WebSockets** (a venue describes one as a `Session`, `market::venue::socket`; `net::ws::run` and `connect` run it) open their TCP stream with `proxy::dial`, which tunnels
  through the proxy unless it skips the host (a direct socket resolves with `dns::resolve`), and then speak TLS over the tunnel
  (`net::ws::handshake`; the tunnel is `tunnel/mod.rs`): HTTP `CONNECT` with Basic auth, SOCKS5 no-auth and user/password (the host
  name goes to the proxy, not an address, unless it is one). SOCKS4 and `https://` proxies work for
  REST (`ureq`) but not for live feeds: the error says so. Tests run against in-process fake
  proxies. A feed reconnects when a setting changes: `ws::connect` returns the generation
  it dialled under (`Route`), `Health::new` keeps it, and `Health::read` checks it once a second
  and fails with "the network settings changed", which the feed loops already answer by reconnecting
  after their backoff.
- The Settings host saves the setting on the frame (cheap), then hands it to `proxy::submit`
  (`proxy/applier.rs`). A worker on the `SNAPSHOTS` queue applies it (reading the system proxy and
  the Keychain block): one drain loop, the latest setting wins, and a save that keeps the password
  does not undo an earlier change to it. The queue is owned by the service, not the host, so a
  save made just before the window closes still takes effect. What the page should say (a password
  the storage refused) waits in `proxy::take_report` until the window is next drawn.

- **Live trading** (`degenview-brokers`, an external pinned crate with its own HTTP client and
  WebSocket) is routed through `proxy::BrokerNetwork` (`proxy/broker.rs`), which `host::broker`
  gives the crate in `Env::with_network`. The crate asks `route(url)` before every request and
  rebuilds its agent only when the answer changes; `route` is `route_for_url` (the same decision
  `agent::for_url` makes) mapped by the pure `to_broker_route`. Its account stream opens the
  socket with `dial` (the live-feed tunnel, so the same HTTP `CONNECT` and SOCKS5 limits: no SOCKS4
  or `https://` proxy for the stream, whose error says so) and checks the route about once a
  second, reconnecting after a change. Its REST requests look names up through `Network::resolve`,
  which `BrokerNetwork` answers from the DNS-over-HTTPS setting (`None`, the system's lookup,
  when it is off or the name is one the server is not asked about); over a proxy the crate asks
  for the proxy's host, not the broker's. The crate never reads `*_PROXY` variables itself. A
  `dev-mock-broker` loopback exchange is local, so it stays direct. Tested against in-process fake
  proxies in the crate and for the mapping and the routing decisions here; **not exercised**
  against a real exchange through a real proxy.

## Not covered

- CloudKit (iCloud Sync) uses the system's networking and its own proxy handling.
- PAC scripts and WPAD; per-host proxy rules beyond the no-proxy list.

## Verified and not

Unit-tested: resolution order, env and OS parsers, bypass rules, the tunnels against fake proxies,
the setting round trip, the page's rules, the broker route mapping, that only `service/net` opens
connections, which roots are trusted, and for DNS the wire format (including hostile answers), caching and sharing of
lookups, the names left to the system and fail-closed behaviour. Looked at in a picture: the Network
page in System, Manual and Off and the DNS card in its states, both themes. **Not exercised**: a real Windows
machine (the registry reader is only type-checked there), Karing, a real HTTP/SOCKS proxy end to end
against a market provider, and a live WebSocket feed through a proxy.
