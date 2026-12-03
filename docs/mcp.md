# Beamyard MCP server (`beamyard-mcp`)

`beamyard-mcp` is a [Model Context Protocol](https://modelcontextprotocol.io) server. It lets an
AI assistant (Claude Code, Claude Desktop, or any MCP client) build stages, truss, rigs and the DMX
patch in Beamyard: "Build a 10×6 m stage at 1 m, a front truss at 7 m with 8 spots, patched from 1.001".

It is built on the official Rust SDK (`rmcp`). The building logic lives in `by-builder`, which the
editor uses too (see ADR 0005). Every change is a `by_core::SceneCommand` and can be undone.

## Backends

| Mode | Flag | What it does |
|---|---|---|
| Project file | `--project show.byard` (default: in memory) | Loads the file, or starts a new project if the file does not exist yet. Edits happen in memory with undo history. `save_project` writes the file. `--autosave` saves after every change. |
| Live | `--live ws://127.0.0.1:7800/control` | Sends commands to the running Beamyard app over the [control protocol](#live-control-protocol). Changes show up in the 3D view right away. |

`.byard` files are currently pretty-printed JSON (`by_core::project::Project`:
`{version, name, scene, settings}`). Packaging as zip/MVR may come later.

## Running

```sh
cargo build --release -p by-mcp            # → target/release/beamyard-mcp

beamyard-mcp --project show.byard          # stdio transport (default)
beamyard-mcp --project show.byard --autosave
beamyard-mcp --live ws://127.0.0.1:7800/control
beamyard-mcp --project show.byard --http 127.0.0.1:7801   # streamable HTTP at http://127.0.0.1:7801/mcp
```

Options:

- `--assets <dir>`: library asset directory. The default is `$BEAMYARD_ASSETS`, then `./assets/library`, then a
  directory next to the executable, then the source tree. Fixture types are read from `<assets>/fixtures/**/*.gdtf`.
- Logs go to stderr. Set the level with `RUST_LOG` (for example `RUST_LOG=debug`).

The HTTP transport accepts only `localhost`/`127.0.0.1` `Host` headers (DNS rebinding protection) and has no
authentication. Bind it to loopback only.

### Register in Claude Code

```sh
claude mcp add beamyard -- beamyard-mcp --project show.byard
# live mode, app running:
claude mcp add beamyard-live -- beamyard-mcp --live ws://127.0.0.1:7800/control
# HTTP transport (server started separately):
claude mcp add --transport http beamyard http://127.0.0.1:7801/mcp
```

Use an absolute path to the binary and the project if it is not on `PATH` or not in the current directory.

### Register in Claude Desktop

Edit `claude_desktop_config.json`. On macOS it is at `~/Library/Application Support/Claude/`, on Windows at
`%APPDATA%\Claude\`.

```json
{
  "mcpServers": {
    "beamyard": {
      "command": "/path/to/beamyard-mcp",
      "args": ["--project", "/path/to/show.byard", "--autosave"],
      "env": { "BEAMYARD_ASSETS": "/path/to/beamyard/assets/library" }
    }
  }
}
```

## Conventions

- Units are meters and degrees. **Z is up.** X runs left↔right, the audience is at **−Y** (the stage front faces −Y)
  and upstage is +Y.
- Rotations are given as `[x, y, z]` degrees and applied as roll (X), then pitch (Y), then yaw (Z). Yaw about Z is
  the common one.
- Objects are referenced by id (UUID) or by exact name. Names are case-insensitive when they are unique.
- DMX addresses are written as `"universe.channel"` with **universes counted from 1**, as on consoles and in sACN.
  `"1.001"` is the first channel. Internally this becomes `UniverseId(0)` (see ADR 0003). A plain absolute
  channel number works too: `"513"` = `"2.001"`.
- Object transforms are world transforms. `parent` groups objects, and moving or rotating a group moves its
  contents along.
- Fixtures with identity rotation hang with the beam pointing down (−Z), as in GDTF/MVR.
- Fixture type ids are GDTF file paths relative to `assets/library/fixtures` without the extension, for example
  `generic/generic-moving-spot`. Tools also accept an unambiguous part of the name, for example `"moving spot"`.
- Every tool returns a short text summary and structured JSON (`structuredContent`) with the ids it created. If a
  tool fails (unknown item, bad height, …), it returns a result with `isError: true` and an explanation.

## Tools

| Tool | Purpose |
|---|---|
| `list_library(category?, search?, limit?)` | Library items (truss, stage, rigging, video, atmosphere, props) and the truss family codes (`f34` = 290 mm 4-chord box, …). |
| `describe_item(id)` | Generator parameters, weight, bounding size and connectors of one item. |
| `list_fixture_types()` | GDTF fixture types with modes and channel footprints. |
| `get_scene(detail = summary\|full)` | Scene hierarchy with group ids, fixtures and patch, or every object as JSON. |
| `get_object(id)` | One object. |
| `add_item(item_id, position, rotation_deg?, name?, parent?)` | Place one library item. |
| `add_fixture(fixture_type, mode?, position, rotation_deg?, orientation?, address?, fid?, name?, parent?)` | Place one fixture. |
| `build_stage(width, depth, height, center?, deck_sizes?, stairs?, railings?, name?)` | Tile decks (2×1 m preferred) and add stairs and railings. |
| `build_truss_span(family?, start, end, name?)` | Straight truss between two center-line points with the fewest segments. Leftover length is reported. |
| `build_truss_rectangle(family?, width, depth, height, center?, mode = hoists\|ground_support\|floor, max_hoist_spacing?, name?)` | Closed rectangle with corner blocks, hoists or ground-support towers. Each side gets its own group named `"<name> front\|right\|back\|left"`. |
| `hang_fixtures(truss, fixture_type, mode?, count\|spacing, orientation?, aim?, aim_point?, end_margin?, start_fid?, patch_start?, name?)` | Spread fixtures along a straight truss, under it or on top of it. Can patch them in the same undo step. |
| `auto_patch(fixtures, start, gap?, start_fid?)` | Patch fixtures in sequence. Addresses already in use are skipped, and a fixture that does not fit moves to the next universe. Groups are expanded to their fixtures. |
| `move_objects(ids, delta \| to)` | Move objects. |
| `rotate_objects(ids, rotation_deg, pivot?)` | Rotate objects. |
| `arrange_objects(ids, op = align\|distribute\|snap_to_grid, axis?, align_to?, grid?)` | Align, distribute or snap objects. |
| `delete_objects(ids, with_children?)` | Delete objects. |
| `rename_object(id, name)` | Rename an object. |
| `group_objects(ids, name)` | Put objects into a new group. |
| `undo()`, `redo()` | One step each. A builder call is one step. |
| `validate_rig()` | Checks patch overlaps, patches that run past channel 512, unpatched fixtures, duplicate FIDs, objects below the floor and unknown items. Also sums the weight of each top-level group that contains truss: truss, fixtures and other parts. |
| `save_project(path?)`, `new_project(name?, path?)` | Save the project or start a new one. |

**Resources:** `beamyard://library` (catalog and fixture types as JSON) and `beamyard://scene` (summary and all
objects).

**Prompt:** `build_stage_from_description(description)` gives the assistant a step-by-step plan that uses the
tools above.

## Example conversation

> **User:** Build a 10×6 m stage at 1 m with stairs at the front, a front truss 10 m wide at 7 m, hang 8 spots on it
> and patch them from 1.001 with FIDs from 101.

The assistant calls:

1. `build_stage {"width": 10, "depth": 6, "height": 1, "stairs": ["front"]}`
   → `Stage: 10 × 6 m at 1 m height, 30 decks (30× stage/deck/2000x1000/1000), stairs [front]`
2. `build_truss_span {"family": "f34", "start": [-5, -4, 7], "end": [5, -4, 7], "name": "Front truss"}`
   → `Front truss: 10 m of F34 truss = 4 + 4 + 2 m` (group id returned)
3. `hang_fixtures {"truss": "Front truss", "fixture_type": "moving spot", "count": 8, "start_fid": 101, "patch_start": "1.001"}`
   → `8 × generic/generic-moving-spot (Standard) hanging on "Front truss" (10 m), spacing 1.25 m; patched 8 fixtures: Generic LED Moving Spot 1 [FID 101] → 1.001 (19 ch), … → 1.134 (19 ch)`
4. `validate_rig {}` → `8 fixtures (8 patched), 0 issue(s)` plus the load on "Front truss"
5. `save_project {}`

## Live control protocol

The running app listens on a WebSocket (default `ws://127.0.0.1:7800/control`). Each text frame holds one JSON
message. The types are in `by_core::control`, so the app and its clients share them.

### Client → app: `ControlRequest`

```json
{"id": 1, "method": "hello"}
{"id": 2, "method": "get_scene"}
{"id": 3, "method": "execute", "params": {"command": {"op": "rename", "id": "<uuid>", "name": "Spot 1"}}}
{"id": 4, "method": "undo"}
{"id": 5, "method": "redo"}
{"id": 6, "method": "replace_scene", "params": {"scene": {"objects": []}}}
{"id": 7, "method": "save_project", "params": {"path": "/shows/a.byard"}}
```

`command` is a serialized `SceneCommand` with these ops (tag `op`): `add`, `remove`, `set_transform`, `rename`,
`set_parent`, `set_patch` and `batch` (`{"op": "batch", "label": "...", "commands": [...]}`). A batch is applied
and undone as one step. If one command in a batch fails, the whole batch is rolled back. `replace_scene` clears the
undo history.

### App → client: response or event

```json
{"id": 1, "result": {"kind": "info", "app": "beamyard", "version": "0.1.0", "protocol": 1}}
{"id": 2, "result": {"kind": "scene", "scene": {"objects": [...]}, "revision": 12}}
{"id": 3, "result": {"kind": "applied", "revision": 13}}
{"id": 4, "result": {"kind": "undo_redo", "changed": true, "revision": 14}}
{"id": 7, "result": {"kind": "saved", "path": "/shows/a.byard"}}
{"id": 3, "error": {"code": "command_failed", "message": "object ... not found"}}
{"event": "scene_changed", "revision": 14, "label": "build stage"}
```

Each response carries the `id` of its request. Error codes are `invalid_request`, `command_failed`, `unsupported`
and `internal`. Every change to the scene, by any client or by the editor UI, increments `revision` and is sent to
all connected clients as a `scene_changed` event.

### Implementing the app side

`by_core::control::ControlState` is a ready-made, WASM-compatible handler. It holds a scene, its undo history and
the revision counter. `handle(request)` returns the response and, if the scene changed, the event to broadcast. It
answers `hello` and `save_project` with `unsupported`, because the host handles those itself.
`by_mcp::control_client::spawn_mock_app` is a small reference server built on it, used by the tests.
