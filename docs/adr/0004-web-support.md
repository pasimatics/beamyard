# ADR 0004: Von Anfang an webfähig

**Status:** angenommen

**Kontext:** Beamyard soll auch im Browser laufen (z. B. auf einem Tablet oder ohne Installation). Browser können aber kein UDP und damit weder Art-Net noch sACN empfangen.

**Entscheidung:**
- Dieselbe App (`by-app`) wird nativ und als WASM gebaut (Bevy mit WebGPU, Fallback WebGL2).
- Im Browser kommt DMX über einen nativen Dienst `by-bridge`: er empfängt Art-Net/sACN, antwortet auf ArtPoll und schickt geänderte Universes per WebSocket an alle verbundenen Browser. Er liefert auch den Web-Build aus.
- Kern-Crates bleiben WASM-tauglich (siehe Regeln in `architecture.md`), CI prüft das.

**Folgen:**
- Im Web-Betrieb muss `by-bridge` im selben Netz wie das Pult laufen (z. B. auf einem Raspberry Pi oder dem Laptop).
- Dateien (GDTF, MVR) werden im Browser per Upload geladen, die Bibliothek per HTTP.
