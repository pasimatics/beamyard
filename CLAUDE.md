# Beamyard – Hinweise für Claude

## Regeln
- **Niemals** einen Claude-Session-Link (`Claude-Session: https://claude.ai/...`) in Commit-Messages, PRs oder Code schreiben.
- Selbstständig weiterarbeiten; nur bei kritischen Fragen nachfragen.
- Aufgaben dürfen an Sub-Agents delegiert werden.

## Projekt
Beamyard ist ein Bühnen- und Licht-Visualizer in Rust (Cargo-Workspace, Bevy für Rendering).
Siehe `docs/architecture.md` und `docs/adr/`.

## Konventionen
- Kern-Crates (`by-core`, `by-dmx`, `by-artnet`, `by-sacn`, `by-gdtf`, `by-fixture`, `by-library`) sind **frei von Bevy** und rein in Rust testbar.
- Nur `by-render` und `by-app` hängen von Bevy ab.
- Einheiten im Kern: Meter, Grad, **Z-up, rechtshändig** (wie MVR/GDTF). Umrechnung nach Bevy (Y-up) passiert ausschließlich in `by-render`.
- DMX-Adressen: Universe 0-basiert (Art-Net Port-Address 15 bit), Kanal 1..=512.
- `cargo fmt`, `cargo clippy --workspace --all-targets -- -D warnings` und `cargo test --workspace` müssen grün sein.
