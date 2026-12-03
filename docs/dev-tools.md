# Developer tools

## graphify (code knowledge graph for AI assistants)

[graphify](https://github.com/safishamsi/graphify) turns the workspace into a queryable
knowledge graph (`graphify-out/graph.json`). Claude Code uses it to find the relevant
code with a few small queries instead of reading many files, which keeps the context small.

The code graph is built from the Rust AST and `Cargo.toml` locally — no API key, no cost.

### Setup
```sh
pipx install graphifyy        # or: pip install graphifyy
graphify extract . --code-only --cargo   # first full build
graphify hook install         # optional: git hooks rebuild the graph after commit/checkout/merge
```

The repository already contains the Claude Code integration:
- `CLAUDE.md` – section "graphify" with the rules for the assistant
- `.claude/settings.json` – hooks: rebuild the graph on session start, and nudge towards
  `graphify query` before grep/read. All hooks are no-ops when `graphify` is not installed.

`graphify-out/` is in `.gitignore`; everyone builds it locally.

### Useful commands
```sh
graphify query "how does DMX reach the fixture beams"
graphify explain "DmxStore"
graphify path "ArtNetReceiver" "FixtureEvaluator"
graphify god-nodes
graphify update .        # after code changes (incremental, AST only)
```
