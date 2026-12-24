# Geekcom Deck Tools

[Русская версия](README.md)

![GDT window](docs/preview.png)

Updates a Steam Deck when Valve and Flathub servers are unreachable: it opens a temporary
tunnel, installs the update and closes the tunnel.

[![News](https://img.shields.io/badge/Telegram-News-2CA5E0?style=flat&logo=telegram&logoColor=white)](https://t.me/geekcomdeck_news)
[![Chat](https://img.shields.io/badge/Telegram-Chat-2CA5E0?style=flat&logo=telegram&logoColor=white)](https://t.me/Geekcom_hub)
[![Boosty](https://img.shields.io/badge/Boosty-Support-FF6A00?style=flat&logoColor=white)](https://boosty.to/steamdecks)

## What it does

- **SteamOS**: checks for a system update and installs it.
- **Flatpak apps**: updates everything installed from Discover.
- **OpenH264 video codec**: fixes error 403 when updating apps.

## Install and update

In Desktop Mode open Konsole and run:

```bash
curl -fsSL https://gdt.geekcom.org/gdt | bash
```

An icon appears on the desktop. The same command updates GDT and repairs it if it does not start.

## Password

Only SteamOS updates need it. GDT keeps it in memory while the window is open and never writes
it down. If your Steam Deck has no password yet, GDT offers to create one.

## If something goes wrong

Press Details, then Copy, and send the text to the [chat](https://t.me/Geekcom_hub).
The last log is also in `~/.config/gdt/last.log`.

## Uninstall

```bash
rm -rf ~/.scripts/geekcom-deck-tools ~/.config/gdt
rm -f ~/.local/share/applications/gdt.desktop ~/Desktop/gdt.desktop
```

## Building

`./package.sh` puts the release files into `dist/`, `cargo test` runs the checks,
`cargo run --example mockup -- DIR` takes pictures of every state of the window.

The interface is made with [Slint](https://slint.dev), the tunnel is opened by
[sing-box](https://github.com/SagerNet/sing-box) (GPL-3.0, unmodified), the font is
[Nunito](ui/OFL.txt) (OFL).
