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

## graphify

This project has a knowledge graph at graphify-out/ with god nodes, community structure, and cross-file relationships.

Rules:
- When graphify-out/graph.json exists, run `graphify query "<question>"` before your first grep, search or source-file read for a codebase question, and put this rule in every subagent prompt that explores code. Read raw files only for lines the graph or an earlier read already located. Use `graphify path "<A>" "<B>"` for relationships and `graphify explain "<concept>"` for focused concepts. When the answer is under a Markdown heading, `graphify section "<heading>"` prints that section's text, so the .md need not be opened. These return a scoped subgraph, usually much smaller than GRAPH_REPORT.md or raw grep output.
- If graphify-out/wiki/index.md exists, use it for broad navigation instead of raw source browsing.
- Read graphify-out/GRAPH_REPORT.md only for broad architecture review or when query/path/explain do not surface enough context.
- After modifying code, run `graphify update .` to keep the graph current (AST-only, no API cost).
- `graphify-out/` is not committed; the SessionStart hook in `.claude/settings.json` rebuilds it with `graphify update .` when graphify is installed (`pip install graphifyy`, see `docs/dev-tools.md`). If `graphify` is missing, fall back to normal search.
