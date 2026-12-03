# ADR 0001: Rust mit Bevy

**Status:** angenommen

**Kontext:** Echtzeit-Rendering vieler Lichtstrahlen, sichere Netzwerk-Parser, plattformübergreifend inklusive Browser.

**Entscheidung:** Rust als Sprache. Bevy (auf wgpu) für Rendering, ECS und Editor-UI (`bevy_egui`).

**Folgen:**
- Bevy bringt Kamera, Szenengraph, glTF, PBR, WASM-Support mit.
- Bevy-APIs ändern sich zwischen Versionen. Deshalb hängen nur `by-render` und `by-app` von Bevy ab; der Rest ist reines Rust und bleibt stabil.
