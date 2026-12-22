# Clawd

A small desktop pet that wanders around your desktop, and walks and sits on your app windows, doing random things. Built with Tauri v2 + Rust.

![Clawd idle](media/idle.png)

## Poses

<p>
<img src="media/idle.png" width="76" alt="idle">
<img src="media/look-right.png" width="76" alt="look-right">
<img src="media/look-left.png" width="76" alt="look-left">
<img src="media/scratch.png" width="76" alt="scratch">
<img src="media/happy.png" width="76" alt="happy">
<img src="media/thuglife.png" width="76" alt="thuglife">
<img src="media/vibing.png" width="76" alt="vibing">
<img src="media/cheese.png" width="76" alt="cheese">
<img src="media/typing.png" width="76" alt="typing">
<img src="media/coffee-sip.png" width="76" alt="coffee-sip">
<img src="media/walk-right.png" width="76" alt="walk-right">
<img src="media/walk-left.png" width="76" alt="walk-left">
<img src="media/copy.png" width="76" alt="copy">
<img src="media/paste.png" width="76" alt="paste">
<img src="media/drowsy.png" width="76" alt="drowsy">
<img src="media/asleep.png" width="76" alt="asleep">
<img src="media/charging.png" width="76" alt="charging">
<img src="media/low-battery.png" width="76" alt="low-battery">
<img src="media/late-night.png" width="76" alt="late-night">
<img src="media/edge-peek.png" width="76" alt="edge-peek">
</p>

## What it does

Clawd strolls around the desktop and, at random intervals, looks around, scratches, bounces, dances, naps, stretches, has a coffee, poses for a photo, does the thug life bit or catches a parachute banner.

On macOS, when an app window is open he hops onto its top edge, rides along when it moves and jumps across when you switch windows. If a window reaches the top of the screen he uses its bottom edge instead. With no windows open he roams the desktop.

- Click: happy bounce
- Drag: pick it up and put it somewhere else
- Right-click: quit

It does not watch your apps, keys, clipboard or files; only the cursor position (for its eyes) and, on macOS, where windows are.

## Install

### Download
Grab `Clawd_3.0.0_x64-setup.exe` from [Releases](../../releases) and run it. That's it.

### macOS

Universal app (Apple Silicon and Intel), macOS 11 or later. On a Mac, `cargo tauri build` produces `Clawd.app` and a `.dmg`.

### Build from source

Requires [Rust](https://rustup.rs) and the Tauri CLI:

```bash
cargo install tauri-cli
cargo tauri build
```

The binary lands at `src-tauri/target/release/clawd.exe`. An NSIS installer is generated at `src-tauri/target/release/bundle/nsis/`.

## Configuration

`clawd.config.json` ships with the app (`Clawd.app/Contents/Resources` on macOS).

| Key | Default | What it controls |
|-----|---------|-----------------|
| `window.scale` | `0.5` | Clawd's size (1 is the original 220x260) |
| `window.margin` | `24` | Starting distance from the screen corner |
| `poll.cursor` | `33` | Cursor tracking interval in ms |

## License

MIT
