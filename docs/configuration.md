# Configuration

Everything here can be changed in the settings window. The window writes
`~/.config/t3-discord/config.toml`, and the service picks up changes as soon as the file is saved.
Every key is optional.

```toml
[discord]
application_id = "123456789012345678"
large_image = "t3code"
small_image = "provider"         # the model's logo; or "status" / "none"
small_text = "{model}"

[discord.provider_images]        # word in the model or provider name = image name
claude = "claude"
gpt = "openai"
gemini = "gemini"

[presence]
details_template = "{status} in {project}"
state_template = "{thread}"
waiting_details_template = "Waiting on you in {project}"
idle_behavior = "show_idle"      # or "clear"
idle_timeout_secs = 300
thread_selection = "most_recent" # or "longest_running"
rotation_interval_secs = 15      # 0 = no rotation

# Extra lines shown in turn after the main ones. A line is skipped while any
# placeholder in it is empty. `when`: working / waiting / idle / always.
[[presence.rotation]]
when = "working"
details = "{status} in {project}"
state = "{branch} on {environment}"

[privacy]
show_thread_title = true
hidden_projects = ["client-secret-project"]
```

## Placeholders

| Placeholder | Becomes |
|---|---|
| `{status}` | Working, Waiting for approval, Waiting for input or Idle |
| `{project}` | Project name |
| `{thread}` | Thread title |
| `{branch}` | Git branch of the thread, if known |
| `{model}` | Model, such as Claude Opus 5.5 |
| `{provider}` | Agent provider, such as Codex or Claude |
| `{environment}` | Name of the machine |
| `{active_count}` | Number of threads running |
| `{threads}` | "2 active threads" |
| `{more}` | "2 more threads"; empty with a single running thread |
| `{today}` | Agent time today, such as 2h 14m |
| `{week}` | Agent time over the last seven days |

## Images

Discord shows a large image with a small round one on its corner. Upload them to your Discord
application's Rich Presence art assets; the file name becomes the image name.

| Image name | Used for |
|---|---|
| `t3code` | Large image |
| `claude`, `openai`, `gemini`, `cursor`, `opencode`, `grok` | Small image: the logo of the running model's maker |
| `working`, `waiting`, `idle` | Small image when it shows the status, or when no model logo matches |

`assets/discord/` has the T3 Code logo (`t3code.png`, also usable as the Discord app icon) and
the status images. Model makers' logos are trademarks of their owners and are not shipped here:
add your own copies, taken unmodified from each company's brand resources.

The settings window shows the card with your real images. It downloads them from Discord's
public CDN, sending only your Application ID.

## Device approval

If a machine has "Require device approval" turned on in T3 Code, the Account tab shows a code
such as `ABCD-EFGH` next to it. Approve that device in T3 Code and it connects within a few
seconds.

## Nix modules

```nix
# home-manager: a user service tied to your graphical session
imports = [ inputs.t3-discord.homeManagerModules.default ];
services.t3-discord = {
  enable = true;
  # tray = false;       # run without a tray icon
  # settings = { … };   # declarative config.toml; the window can then no longer save
};

# or NixOS
imports = [ inputs.t3-discord.nixosModules.default ];
programs.t3-discord.enable = true;
```

## Data and security

- Sign-in data (Clerk client JWT, session id, DPoP private key) is kept in
  `~/.local/share/t3-discord/t3-discord.sqlite`, created with mode `0600`.
- The service only calls read-only T3 RPCs (`server.getConfig`, `orchestration.subscribeShell`).
  It never sends commands to your agents.
- Message text from your threads is never published to Discord.
- T3 Connect's relay only accepts the official client ids, so this app identifies itself to the
  relay as `t3-web`, the least-privileged one. It labels its session on each machine
  "Discord Presence (t3-discord)" so you can find and revoke it in T3 Code.

## Environment variables

`T3_DISCORD_CONFIG`, `T3_DISCORD_DATA_DIR` and `T3_DISCORD_RUNTIME_DIR` move the config file,
the data directory and the socket directory. `T3_DISCORD_LOG` sets the log filter, for example
`t3_api=debug,info`.
