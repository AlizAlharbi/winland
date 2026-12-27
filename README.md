<div align="center">

<img src="docs/icon.svg" width="88" alt="">

# Winland

**A dynamic island and search bar for Windows that you won't notice in Task Manager.**

[![Build](https://github.com/AlizAlharbi/winland/actions/workflows/build.yml/badge.svg)](https://github.com/AlizAlharbi/winland/actions/workflows/build.yml)
[![Release](https://img.shields.io/github/v/release/AlizAlharbi/winland?color=2f6feb)](https://github.com/AlizAlharbi/winland/releases/latest)
[![License: MIT](https://img.shields.io/badge/license-MIT-2f6feb)](LICENSE)

[**Download**](https://github.com/AlizAlharbi/winland/releases/latest) · [Features](#features) · [Themes](#themes) · [Discord setup](#discord-setup) · [Build it yourself](#build-it-yourself) · [العربية](README.ar.md)

<img src="docs/demo.gif" width="820" alt="The island announces a song, opens into a player, shows a voice call, then becomes a search bar that finds files and does math">

</div>

Winland is a small black pill at the top of your screen. It grows when something happens: a song starts, someone talks in your call, a timer ends. Press `Alt+Space` and it turns into a search bar.

<img src="docs/themes.png" alt="The same island in three themes over a colorful wallpaper: black, glass and liquid glass">

It is written in Rust and draws itself. There is no browser engine, no installer and no background service.

| At rest | |
| --- | --- |
| Private memory | **2.7 MB** |
| CPU time in 60 seconds | **none measurable** |
| GPU use | **none** |
| Program size | **about 1.5 MB**, one file |

<sub>Measured on one Windows 11 PC with a 4K screen, before search was first opened. After using search it settles at about 5 MB. Building the first file index takes more memory and CPU for under a minute.</sub>

> [!NOTE]
> This is an early version. Music, Discord, lyrics and the file shelf still need testing on more PCs. If something breaks, [open an issue](https://github.com/AlizAlharbi/winland/issues/new/choose).

## Features

### Music

<img src="docs/music.png" width="460" alt="The open island with cover art, a seek bar, playback buttons, a running timer and volume">

Works with any player that Windows shows in its own media controls. You get cover art, seek, previous, pause and next, and bars that follow the real sound. The island takes its color from the cover.

Turn on **Synced lyrics** in settings and the current line appears under the player.

### Discord calls

<img src="docs/discord.png" width="460" alt="The open island with a voice call showing who is talking, and buttons to mute, deafen and leave">

See who is in the call and who is talking. Mute, deafen or leave without switching windows. This needs a [short setup](#discord-setup).

### Search

<img src="docs/search.png" width="600" alt="The search bar with file and folder results for the letters invo">

Press `Alt+Space` to find apps, open windows, files, Windows settings and commands. Your own folders come before program files, one mistyped letter is forgiven, and what you open often moves up. Web results only appear if you ask for them.

| Type | To |
| --- | --- |
| `15% of 240` | calculate, then press Enter to copy |
| `10 km to miles` | convert units |
| `timer 25m` | start a timer |
| `*.pdf invoice` | find one kind of file |
| `lock` | run a Windows command |

### Small things

<img src="docs/pills.png" width="760" alt="Smaller states: a song, a song with a timer, a call, the volume, a muted microphone and the file shelf">

- **Weather:** type `weather oslo` in search. The temperature joins the clock, and the open island shows the next three days.
- **Messages:** any script can show one with `winland --notify "Backup finished" "12 folders"`. They wait in the island until you close them.
- **Quiet mode:** type `quiet` in search, and nothing pops up for an hour.
- **Microphone:** `Ctrl+Alt+M` mutes it for the whole PC. The island shows which app is using the microphone or camera.
- **Shelf:** drag files onto the island, then drag them out somewhere else.
- **Volume, timers, keep awake, CPU, memory and network speed** are one click away.
- **It stays out of the way:** it hides under fullscreen games and videos, and shrinks to a thin line over maximized windows.

## Themes

Choose **Black**, **Glass** or **Liquid** in settings.

The glass themes blur what is behind the island. In Liquid, the edge also catches light like a lens, and the light follows your pointer. Windows does the blurring as part of drawing your desktop, so Winland itself stays small: about 0.3 MB more than Black in our measurement. Your graphics card does a little work for it, which Black avoids.

Glass is tested on Windows 11. If the blur is missing, or you turn off transparency effects in Windows, the island turns black.

## Arabic

<img src="docs/arabic.png" width="820" alt="The island in Arabic, laid out from right to left">

With Windows in Arabic, Winland is in Arabic too, and the whole layout runs from right to left. In every language, search finds settings and commands by their Arabic names, and understands `مؤقت 10 دقائق` and `طقس الرياض`.

## Get started

1. Download `winland.exe` from the [latest release](https://github.com/AlizAlharbi/winland/releases/latest) and run it. Windows 10 (1809 or later) or Windows 11. PCs with an ARM processor use `winland-arm64.exe`.
2. Click the pill to open it, drag it sideways to move it, and right-click it for settings.

The program is not signed yet, so Windows SmartScreen may warn on the first run. Choose **More info**, then **Run anyway**, or [build it yourself](#build-it-yourself).

To remove it, switch off "Start with Windows" in settings, quit, and delete the program and the `%LOCALAPPDATA%\Winland` folder.

## Discord setup

Discord allows voice control only for an application you own, so Winland uses a free one of yours.

1. Open the [Discord developer page](https://discord.com/developers/applications) and create an application.
2. Under **OAuth2**, add the redirect `http://localhost` and save.
3. In Winland, open **Settings**, then **Discord**, and paste the Client ID and Client Secret.
4. Approve the request that Discord shows.

The secret and sign-in are encrypted for your Windows account and stay on your PC. Without this setup, Winland still notices that Discord is using the microphone and can mute it for the whole PC.

## Settings

Most options are switches in the settings page. A few more go in `%LOCALAPPDATA%\Winland\settings.txt`, one per line. Quit Winland before editing.

| Key | Default |
| --- | --- |
| `search_hotkey` | `Alt+Space` |
| `mic_hotkey` | `Ctrl+Alt+M` |
| `island_hotkey` | none, opens the island |
| `play_hotkey` | none, plays and pauses music |
| `quiet_hotkey` | none, starts and ends quiet mode |
| `web_search` | `https://www.google.com/search?q=%s` |
| `hide_over` | none, programs to hide for, such as `powerpnt.exe, obs64.exe` |
| `lang` | the language of Windows, or `en` or `ar` |

Scripts can also use `winland --open`, `winland --search` and `winland --quiet 30`.

## How it stays light

- **No graphics driver.** Loading one costs tens of megabytes before anything is drawn. Winland draws on the processor, and only when something changes.
- **No polling.** It sleeps until Windows reports a change.
- **No index in memory.** File names live on disk and are opened only while the search bar is open. Windows already keeps a journal of file changes on NTFS drives, so Winland reads that instead of watching your folders. It needs no administrator rights.

## Privacy

Winland has no account, no analytics and no server. File names never leave your PC. It goes online only for what you turn on:

| When you | It contacts | And sends |
| --- | --- | --- |
| choose a city for weather | [Open-Meteo](https://open-meteo.com) | the city |
| switch on lyrics | [LRCLIB](https://lrclib.net) | the song and artist |
| press **Check now** for updates | GitHub | nothing about you |
| connect Discord | Discord | your sign-in |

A web search you choose opens in your browser.

## Build it yourself

On Windows, install [Rust](https://rustup.rs) and run:

```
git clone https://github.com/AlizAlharbi/winland
cd winland
cargo build --release
```

The program is `target\release\winland.exe`.

## Contributing

Bug reports and pull requests are welcome. [CONTRIBUTING.md](CONTRIBUTING.md) explains how the code is laid out.

## License

[MIT](LICENSE). Weather data by [Open-Meteo.com](https://open-meteo.com). Winland is not affiliated with Discord or Microsoft. All names and files in the pictures are invented.
