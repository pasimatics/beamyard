# Beamyard

**Stage & Lighting Visualizer** – build rigs from fixtures, truss and stage parts in 3D and drive them live from your lighting console.

> Status: early development (milestone M0/M1)

## Features (planned)
- Library: fixtures (GDTF), parametric truss, stage decks, rigging, LED walls, props
- Live control via **Art-Net 4** and **sACN (E1.31)**
- Consoles discover the virtual fixtures via **ArtPoll** and **RDM**
- Exchange with grandMA3, Vectorworks & co. via **MVR**
- Volumetric beams, haze, gobos
- Runs **natively** (Windows, macOS, Linux) and **in the browser**
- **MCP server**: build stages with AI assistants ("10×6 m stage, front truss at 7 m with 8 spots, patched from 1.001")
- Later: PosiStageNet, CITP, OSC, MIDI, timecode

## Structure
Rust workspace, see [`docs/architecture.md`](docs/architecture.md) for details.

```
crates/
  by-core      Data model, undoable scene commands
  by-dmx       Universe store and merging
  by-artnet    Art-Net 4
  by-sacn      sACN / E1.31
  by-gdtf      GDTF/MVR parser
  by-fixture   DMX → fixture state
  by-library   Library and parametric generators
  by-builder   High-level stage building (truss spans, stages, hanging, auto-patch)
  by-render    Bevy rendering
  by-app       Editor (binary: beamyard)
  by-bridge    Network bridge for running in the browser
  by-mcp       MCP server (binary: beamyard-mcp)
  by-cli       Tools (binary: by)
assets/library Library content
docs/          Architecture, ADRs, protocol notes
```

## Download (Windows)
Ready-made builds are on the [Releases page](https://github.com/pasimatics/beamyard/releases):
- **Nightly** – rebuilt on every push to `main`
- `Beamyard-Setup-*.exe` – installer (Start menu entry, optional firewall rule for Art-Net/sACN)
- `Beamyard-*-windows-x64.zip` – portable: unzip and run `beamyard.exe`

## Building
```sh
cargo run -p by-app          # editor
cargo run -p by-cli -- --help
cargo test --workspace
```

On Linux, Bevy needs: `libasound2-dev libudev-dev libwayland-dev libxkbcommon-dev`.
