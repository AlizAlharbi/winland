# Contributing

Small, focused changes are easiest to review. For anything large, open an issue first.

## The one rule

Winland should cost nothing while nothing happens. A change should not add a timer that runs at rest, a thread that outlives its job, or a library that loads a graphics driver. If memory or CPU use at rest goes up, say by how much and why.

## Layout

| File | Job |
| --- | --- |
| `main.rs` | Window, input queue, hotkeys, tray and the main loop |
| `app.rs` | State, and what each click and key does |
| `view.rs` | Draws every view |
| `gfx.rs`, `text.rs`, `surface.rs`, `icons.rs` | Software renderer and themes, text, window bitmap and blur, icons |
| `media.rs`, `audio.rs`, `privacy.rs` | Music, volume and levels, microphone and camera use |
| `online.rs` | Weather, lyrics and the update check |
| `lang.rs` | Every text in English and Arabic |
| `discord.rs` | Local connection to Discord |
| `search.rs`, `index.rs`, `calc.rs` | Results and ranking, file index, calculator and units |
| `shelf.rs` | Dragging files in and out |
| `sys.rs` | Settings, encryption, icons, clipboard and other Windows calls |

Windows events and worker threads only put messages in a queue. All state changes happen on the main thread.

## Checks

```
cargo test
cargo build --release
```

`cargo run --release --features preview -- <existing folder>` draws every view with sample data into that folder, as raw RGBA files named with their size. It is the quickest way to see a visual change.
