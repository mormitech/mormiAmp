# mormiAmp native layout spike

Three borderless Winamp windows (main, equalizer, playlist) drawn from a real
classic skin (`assets/base-2.91.wsz`, loaded at runtime so any `.wsz` can be
swapped in later). No player, no menus: this is about the windows.

```
cargo run --release
```

- Drag a window by its title bar. Windows snap to each other and to the screen
  edge, and stay docked. Main drags everything docked to it; a sub window drags
  itself and what hangs off it.
- Buttons and sliders show their pressed state. `EQ` / `PL` and `[x]` show and
  hide the sub windows, `[x]` on main quits.
- `Ctrl+D` doubles the main window (docked neighbours move out of the way).
- The layout (main position, double size, sub window positions relative to main,
  which are visible) is saved to `layout.txt` in the app's config folder.
