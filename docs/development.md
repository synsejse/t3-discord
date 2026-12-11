# Development

`nix develop` (or `direnv allow`) gives a shell with cargo, clippy, rust-analyzer, diesel-cli
and the libraries the window loads at run time. Outside that shell the window cannot find
Wayland.

```sh
cargo run -p t3-discord-tray   # the service and tray icon; --no-tray runs it headless
cargo run -p t3-discord-gui    # the settings window
cargo test --workspace
nix build                      # both programs, a desktop entry and an icon
```

## Workspace

| Crate | What it does |
|---|---|
| `t3-config` | TOML config model, XDG paths, atomic save |
| `t3-db` | Diesel and SQLite: sign-in data, machine cache, history of agent runs |
| `t3-auth` | Clerk email-code sign-in, relay session tokens, DPoP proof keys |
| `t3-api` | T3 Connect client: relay, host token exchange, RPC over WebSocket, thread list stream, reconnecting watcher |
| `t3-core` | Shared thread model and the function that composes the card, used by the service and the window's preview |
| `discord-presence` | Discord IPC worker: reconnects, de-duplication, rate limiting, placeholder templates |
| `t3-ipc` | JSON-lines protocol over a Unix socket between the service and the window |
| `t3-service` | The background service: account, watchers, thread store, history, presence, config reload |
| `t3-discord-tray` | Program: the service plus a tray icon |
| `t3-discord-gui` | Program: the settings window (egui) |

How T3 Connect works, with source references, is written up in
[t3-connect-protocol.md](t3-connect-protocol.md).

## Screenshots

The window can render one page to a PNG and exit:

```sh
T3_DISCORD_GUI_DEMO=1 T3_DISCORD_GUI_SHOT=docs/screenshots/today.png \
  T3_DISCORD_GUI_TAB=today T3_DISCORD_GUI_THEME=dark cargo run -p t3-discord-gui
```

`T3_DISCORD_GUI_DEMO=1` swaps your own threads for made-up ones. Other values show a state
that is hard to catch on a real account, such as `starting`, `stopped`, `finding` or
`reaching`; `crates/t3-discord-gui/src/demo.rs` lists them. The remaining options are
described in `crates/t3-discord-gui/src/shot.rs`.
