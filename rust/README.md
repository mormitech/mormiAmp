# mormiAmp (native)

A Winamp-style player written in Rust, replacing the Electron version. It runs on macOS, Windows and Linux.

- **Skins**: classic `.wsz` skins (drop one on a window, or right-click → Skins → Load skin file). Seven skins ship inside the app.
- **Windows**: main, equalizer and playlist are separate borderless windows that dock and snap to each other. `Ctrl+D` doubles the main window. The layout is remembered.
- **Audio**: MP3, FLAC, OGG/Vorbis, WAV, AAC/M4A and more (symphonia + cpal). 10-band equalizer (low shelf, 8 peaking, high shelf, like webamp), preamp, volume, balance, spectrum analyzer and oscilloscope.
- **Playlist**: add files or folders (button, drag and drop, command line), select, remove, crop, sort, reverse, randomize, M3U load/save, double-click to play, remembered between runs.
- **Network shares and removable disks**: a song goes on where it stopped when its disk answers again. On macOS the player remembers which share a song came from and connects it again when you play it (macOS asks for the password if it is not in the keychain). A song that cannot be played says why in the title and is faded in the playlist.
- **File info**: double-click the main window's title bar (or MISC → file info) to edit ID3/Vorbis/MP4 tags.

Behaviour that has a counterpart in [webamp](https://github.com/captbaritone/webamp) follows it: the visualizer (its FFT, fall-off and peaks), EQ filters and presets, balance snapping, the equalizer graph spline, the marquee, snap distance and key bindings.

## Keys

| Key | Action |
| --- | --- |
| `Z` `X` `C` `V` `B` | previous, play, pause, stop, next |
| `←` `→` | seek 5 seconds |
| `↑` `↓` | volume |
| `R` `S` | repeat, shuffle |
| `L` | open files |
| `Del` | remove selected from the playlist |
| `Ctrl+A` / `Ctrl+R` | select all / reverse the list |
| `Ctrl+D` | double size |
| `Ctrl+W` | windowshade (collapse the main window; also double-click its title bar) |
| `Ctrl+T` | elapsed / remaining time |
| `Alt+G` `Alt+E` | equalizer, playlist |
| `Alt+3` | file info |
| `Alt+F` | main menu |
| `Ctrl+P` | preferences |

Right-click any window for the menu; it is grouped like Winamp's, with Options, Playback, Visualization and Skins submenus. **Preferences** also has the settings that are rarely changed: snap distance, title scrolling, track numbers and the playlist font size. `Cmd` works like `Ctrl` on macOS.

## Build

```bash
cd rust
cargo run --release -- song.mp3          # or: cargo build --release
./packaging/macos-app.sh                 # macOS: wraps the binary in mormiAmp.app
```

Windows: the release has `mormiAmp-setup-<version>-windows-x64.exe` (per-user install, Start menu entry) and a portable zip.

Linux: unpack the tar.gz and run `./install.sh` (adds the menu entry, so "Open with" lists mormiAmp for audio files). macOS lists the app for audio files automatically.

Linux needs the ALSA headers (`libasound2-dev`).

Settings live in `~/Library/Application Support/mormiAmp` (macOS), `%APPDATA%\mormiAmp` (Windows) or `~/.config/mormiAmp` (Linux).
