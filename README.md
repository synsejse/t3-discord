# t3-discord

Shows what your [T3 Code](https://t3.codes) agents are doing as your Discord status.

![The Today page: the live Discord card, agent time today and a strip of today's runs](docs/screenshots/today.png)

It follows every machine linked to your T3 account through T3 Connect, the way the mobile
app does. A tray service keeps your status current, and this window decides what it says.

## Install

Linux, with Nix:

```sh
nix run github:synsejse/t3-discord
```

To start it with your session, use the home-manager module:

```nix
inputs.t3-discord.url = "github:synsejse/t3-discord";

imports = [ inputs.t3-discord.homeManagerModules.default ];
services.t3-discord.enable = true;
```

## Set up

1. Create an application in the [Discord Developer Portal](https://discord.com/developers/applications)
   and copy its Application ID. The application's name becomes the title of your status.
2. Click the tray icon to open the window.
3. On the Discord tab, paste the Application ID and save.
4. On the Account tab, enter your T3 email, then the six-digit code T3 sends you.

## Make it say what you want

![The Wording page: lines for working, waiting and idle](docs/screenshots/wording.png)

![Placeholders and rotating lines](docs/screenshots/rotating-lines.png)

## More

- [Configuration](docs/configuration.md): the config file, images, privacy and where data is kept
- [Development](docs/development.md): the workspace, building and screenshots
- [How it talks to T3 Connect](docs/t3-connect-protocol.md)
- [Third-party assets](assets/THIRD-PARTY.md)

This is an unofficial project, not affiliated with T3 Tools or Discord. It only reads your
thread list and never sends anything to your agents. MIT licensed.
