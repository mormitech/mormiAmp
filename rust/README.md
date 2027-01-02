# mormiAmp (native)

A Winamp-style player written in Rust, replacing the Electron version. It runs on macOS, Windows and Linux.

- **Skins**: classic `.wsz` skins (drop one on a window, or right-click → Skins → Load skin file). Seven skins ship inside the app.
- **Windows**: main, equalizer and playlist are separate borderless windows that dock and snap to each other. `Ctrl+D` doubles the main window. The layout is remembered.
- **Audio**: MP3, FLAC, OGG/Vorbis, WAV, AAC/M4A and more (symphonia + cpal). 10-band equalizer (low shelf, 8 peaking, high shelf, like webamp), preamp, volume, balance, spectrum analyzer and oscilloscope.
- **Visualization**: Winamp's options, with a right-click on the display: normal, fire or line style, peaks, thin or thick bands, falloff speeds, dot, line or solid oscilloscope, and the refresh rate. A click switches between analyzer, oscilloscope and off.
- **Long titles**: drag the scrolling title left or right to read all of it, like in Winamp.
- **Playlist**: add files or folders (button, drag and drop, command line), select, remove, crop, sort, reverse, randomize, M3U load/save, double-click to play, remembered between runs.
- **Drag and drop**: files and folders dropped on the playlist window are added and wait for their turn, the current song goes on. Dropped on the main window or the equalizer, they are added and play at once.
- **Right-click menu of files and folders**: *Open in mormiAmp* replaces the playlist and plays, *Add to mormiAmp playlist* adds to the end of it. On Windows they are in Explorer's menu (Windows 11: under *Show more options*), on macOS in Finder's under *Services* or *Quick Actions*, on Linux in Dolphin, Nemo and Nautilus (there under *Scripts*). Preferences → General turns them off on Windows and Linux, System Settings → Keyboard → Keyboard Shortcuts → Services on macOS.
- **One player or several**: files opened from outside go to the mormiAmp that is open (if several are, the one used last). With *Open files in a new instance* in Preferences → General they open in a player of their own; files selected together share one. On the command line: `mormiamp FILES` does what the setting says, `mormiamp --add FILES` adds, `mormiamp --new FILES` always starts another player.
- **Network shares and removable disks**: a song goes on where it stopped when its disk answers again. On macOS the player remembers which share a song came from and connects it again when you play it (macOS asks for the password if it is not in the keychain). A song that cannot be played says why in the title and is faded in the playlist.
- **System media controls**: the current song shows up in Now Playing on macOS (Control Center, menu bar, lock screen), in the media controls of Windows, and on Linux in desktops that support MPRIS (GNOME, KDE, `playerctl`). Their buttons and the keyboard's media keys control the player, also in the background.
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

Right-click any window for the menu; it is grouped like Winamp's, with Options, Playback, Visualization and Skins submenus. **Preferences** also has the settings that are rarely changed: snap distance, title scrolling, track numbers and the playlist font size. On macOS the menu bar has all of these settings too. `Cmd` works like `Ctrl` on macOS.

## Control it from an AI assistant (MCP)

mormiAmp is an [MCP](https://modelcontextprotocol.io) server while it runs. Assistants such as Claude can:

- **play**: play, pause, stop, next, previous, seek, volume, balance, shuffle, repeat, equalizer and presets
- **manage the playlist**: list and search tracks, open files, folders and M3U lists, remove, move, sort, clear, save
- **read tags**: ID3/Vorbis/MP4 tags and audio properties of the current or any other track, and edit them
- **read the log**: what the player did and what went wrong, for example "what did mormiAmp do in the last 10 minutes, and was there an error?"
- **the rest**: status, version, update check, windows, visualization, skins, quit

On the same computer, let the client start `mormiamp mcp`; it needs no other setup and starts the player when it is not running:

```bash
claude mcp add mormiamp -- /Applications/mormiAmp.app/Contents/MacOS/mormiamp mcp
```

From another computer on the local network, use the address shown in **Preferences → Remote control**:

```bash
claude mcp add --transport http mormiamp http://192.168.1.2:47800/mcp
```

This computer and the local network (private and link-local IPv4 addresses) connect without a password: any device there can control the player, see the names of your files, read the log, edit the tags of the songs in the playlist and save playlist files. Turn the server off in Preferences on a network you do not trust. Use the computer's IP address or its plain name (`my-pc`, `mac-mini.local`); under other names a token is needed. Requests from web pages are refused.

From outside the local network a token is needed. Create one in **Preferences → Remote control**: choose what it may do (control playback, change the playlist, edit tags, change windows and skins and read the log, or everything) and how long it is valid, from a day to forever. It is copied to the clipboard; add it with `--header "Authorization: Bearer <token>"`. Copy or remove tokens on the same page. While there is no valid token, connections from outside are dropped. The connection is not encrypted, so reach it through a VPN or an HTTPS proxy rather than an open port on the router. What a VPN, proxy or router passes on under a local address counts as local.

`mcp_port` in `settings.txt` changes the port (edit it while mormiAmp is closed). An update is never installed without a click in the player.

### The log

mormiAmp writes down what it does: songs played, files on network shares (opening them, waiting for the server, connecting the share again and why that failed), sound output, changed settings, updates, requests from assistants and crashes. Every line has a severity: `debug`, `info`, `warning` or `error`. The `get_log` tool finds lines by time (the last minutes, a day, from / to), by run of the player (the latest or the one before), by severity (exactly, or from one up) and by text. It also works when the player is not running.

The files are in the `logs` folder next to the settings (see the end of this page), one per day, and are deleted after 14 days. They stay on your computer; they contain file names and the addresses of refused clients, never tokens.

## Build

```bash
cd rust
cargo run --release -- song.mp3          # or: cargo build --release
./packaging/macos-app.sh                 # macOS: wraps the binary in mormiAmp.app
```

Windows: the release has `mormiAmp-setup-<version>-windows-x64.exe` (per-user install, Start menu entry) and a portable zip.

Linux: unpack the tar.gz and run `./install.sh` (adds the menu entry, so "Open with" lists mormiAmp for audio files). macOS lists the app for audio files automatically.

Linux needs the ALSA headers (`libasound2-dev`).

All settings are remembered between runs. When two copies of mormiAmp run at once, each saves only what was changed in it. They live in `~/Library/Application Support/mormiAmp` (macOS), `%APPDATA%\mormiAmp` (Windows) or `~/.config/mormiAmp` (Linux).
