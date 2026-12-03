# Beamyard

**Stage & Lighting Visualizer** – Lampen, Traversen und Bühnenteile in 3D aufbauen und live vom Lichtpult steuern.

> Status: frühe Entwicklung (Meilenstein M0/M1)

## Funktionen (geplant)
- Bibliothek: Lampen (GDTF), Traversen (parametrisch), Podeste, Rigging, LED-Wände, Props
- Live-Steuerung über **Art-Net 4** und **sACN (E1.31)**
- Konsolen finden die virtuellen Lampen per **ArtPoll** und **RDM**
- Austausch mit grandMA3, Vectorworks & Co. über **MVR**
- Volumetrische Strahlen, Haze, Gobos
- Läuft **nativ** (Windows, macOS, Linux) und **im Browser**
- Später: PosiStageNet, CITP, OSC, MIDI, Timecode

## Aufbau
Rust-Workspace, Details in [`docs/architecture.md`](docs/architecture.md).

```
crates/
  by-core      Datenmodell
  by-dmx       Universe-Speicher und Merging
  by-artnet    Art-Net 4
  by-sacn      sACN / E1.31
  by-gdtf      GDTF/MVR-Parser
  by-fixture   DMX → Lampenzustand
  by-library   Bibliothek und Generatoren
  by-render    Bevy-Rendering
  by-app       Editor (Binary: beamyard)
  by-bridge    Netzwerk-Brücke für den Browser-Betrieb
  by-cli       Werkzeuge (Binary: by)
assets/library Bibliotheksinhalte
docs/          Architektur, ADRs, Protokollnotizen
```

## Bauen
```sh
cargo run -p by-app          # Editor
cargo run -p by-cli -- --help
cargo test --workspace
```

Linux braucht für Bevy: `libasound2-dev libudev-dev libwayland-dev libxkbcommon-dev`.
