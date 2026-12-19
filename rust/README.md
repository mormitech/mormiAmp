# mormiAmp native layout spike

Three borderless Winamp-style windows (main, equalizer, playlist) with
placeholder graphics. No player, no menu: this only exists to test the window
layout on macOS, Windows and Linux.

```
cargo run --release
```

- Drag a window by its title bar. Main moves the whole stack, the equalizer
  moves itself and the playlist, the playlist moves alone.
- `[x]` closes: main quits, the others hide. `Esc` quits.
