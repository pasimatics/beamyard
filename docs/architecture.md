# Beamyard – Architektur

## Ziel
Ein Bühnen- und Licht-Visualizer (vergleichbar mit dem grandMA3-3D-Fenster oder Capture):
- Bibliothek aus Lampen (GDTF), Traversen, Podesten, Rigging, Video, Props
- Rig bauen, patchen, in 3D ansehen
- Lampen reagieren live auf **Art-Net**, **sACN**, später PSN, CITP, OSC, MIDI
- Konsolen finden die virtuellen Lampen per **ArtPoll** und **RDM-Discovery**
- Austausch mit anderen Programmen über **MVR**
- **Läuft nativ (Windows/macOS/Linux) und im Browser** (WASM + WebGPU/WebGL2)

## Crates

| Crate | Bevy? | WASM? | Aufgabe |
|---|---|---|---|
| `by-core` | nein | ja | Datenmodell: Szene, Objekte, Transform, DMX-Adressen |
| `by-dmx` | nein | ja | Universe-Speicher, Merging (HTP/LTP/Priorität), Snapshots, Wire-Format Bridge→Browser |
| `by-artnet` | nein | Codec ja, Sockets nur nativ | Art-Net 4: Pakete, Empfang, ArtPollReply, ArtSync, RDM |
| `by-sacn` | nein | Codec ja, Sockets nur nativ | E1.31: Pakete, Multicast-Empfang, Prioritäten |
| `by-gdtf` | nein | ja | GDTF-/MVR-Parser (aus Bytes, nicht aus Pfaden) |
| `by-fixture` | nein | ja | DMX-Werte + GDTF-Modus → Attributzustand (Pan, Tilt, Dimmer, Farbe, Zoom …) |
| `by-library` | nein | ja | Bibliothekskatalog, parametrische Generatoren (Traversen, Podeste) als Mesh-Daten |
| `by-rdm` | nein | ja | RDM-Codec (E1.20) und virtuelle RDM-Responder für gepatchte Lampen |
| `by-builder` | nein | ja | Bauaufgaben: Traversenstrecken, Bühnen, Lampen hängen, Auto-Patch, Prüfung, MVR-Import |
| `by-render` | ja | ja | Bevy-Plugins: Szene darstellen, Strahlen, Haze, Kamera |
| `by-app` | ja | ja | Editor-Anwendung (nativ + Web) |
| `by-bridge` | nein | nein | Nativer Dienst: Art-Net/sACN rein, WebSocket raus, liefert den Web-Build aus |
| `by-mcp` | nein | nein | MCP-Server `beamyard-mcp` zum Bauen von Bühnen per KI-Assistent |
| `by-cli` | nein | nein | Werkzeuge: DMX-Monitor, Test-Sender, GDTF-Prüfung |

## Datenfluss

```
                ┌──────────── nativ ────────────┐
Pult ──Art-Net/sACN──► by-artnet / by-sacn ──► by-dmx ──► by-fixture ──► by-render
                                                 ▲
                ┌──────────── Web ──────────────┐│
Pult ──Art-Net/sACN──► by-bridge ──WebSocket──► by-dmx (im Browser) ──► by-fixture ──► by-render
```

Browser können kein UDP. Deshalb nimmt im Web-Betrieb `by-bridge` die Pakete
entgegen und leitet geänderte Universes per WebSocket weiter. Die App sieht in
beiden Fällen nur eine `DmxStore`-Quelle.

Netzwerk und Rendering sind entkoppelt: Das Rendering liest pro Frame einen
Snapshot des `DmxStore`, unabhängig davon, wann Pakete ankommen.

## Regeln für WASM-Fähigkeit
- Kern-Crates nutzen **keine** `std::thread`, Dateisystem- oder Socket-APIs außerhalb von `cfg(not(target_arch = "wasm32"))`.
- Parser nehmen `&[u8]`, keine Pfade.
- CI prüft `cargo check --target wasm32-unknown-unknown` für alle WASM-Crates.

## Meilensteine
| | Inhalt |
|---|---|
| M0 | Workspace, CI, 3D-Fenster mit Kamera und Grid (nativ + Web) |
| M1 | Art-Net/sACN empfangen, DMX-Monitor |
| M2 | GDTF-Import, erste Lampe reagiert (Pan/Tilt/Dimmer/Farbe) |
| M3 | Bibliothek: Traversen-Generator, Podeste, Platzieren, Snapping |
| M4 | Look: volumetrische Strahlen, Haze, Gobos, Zoom, Prisma, Schatten |
| M5 | ArtPoll-Antworten und RDM-Discovery |
| M6 | MVR-Import/-Export |
| M7 | PSN, CITP, LED-Wände mit Video, Aufnahme |
| Web | Bridge + WASM-Build laufen parallel zu M1–M4 mit |
