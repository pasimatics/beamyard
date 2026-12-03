# ADR 0005: MCP-Schnittstelle zum Bauen von Bühnen

**Status:** angenommen

**Kontext:** Bühnen sollen sich auch per KI-Assistent bauen lassen („Baue eine 10×6 m Bühne, 1 m hoch, Fronttraverse auf 7 m mit 8 Spots, ab 1.001 gepatcht“). Das Model Context Protocol (MCP) ist dafür der Standard.

**Entscheidung:**
- Alle Szenenänderungen laufen über `by_core::SceneCommand` (rückgängig machbar, serialisierbar). Editor, MCP und Fernsteuerung nutzen denselben Weg.
- `by-builder` enthält die Logik für Bauaufgaben auf hoher Ebene (Traversenstrecken aus verfügbaren Längen zusammensetzen, Podestflächen, Lampen gleichmäßig verteilen, Auto-Patch). Er erzeugt `SceneCommand`-Batches und ist ohne Bevy und WASM-tauglich, damit auch der Editor ihn direkt nutzt.
- `by-mcp` (Binary `beamyard-mcp`) ist ein MCP-Server (stdio und Streamable HTTP) mit zwei Backends:
  - **Projektdatei:** bearbeitet eine Szene-Datei direkt, ohne laufende App.
  - **Live:** verbindet sich mit der laufenden App über deren Steuerschnittstelle (WebSocket, JSON) und schickt Befehle; Änderungen erscheinen sofort im 3D-Fenster.

**Folgen:** Jede neue Editor-Funktion sollte als Builder-Operation oder `SceneCommand` umgesetzt werden, damit sie automatisch auch über MCP verfügbar ist.
