# Web build

Beamyard's editor (`by-app`) runs in the browser as WebAssembly. The same
code is built for native and web (ADR 0004); platform differences are
behind `cfg(target_arch = "wasm32")`.

| | native | web |
|---|---|---|
| Renderer | wgpu (Vulkan/Metal/DX12) | WebGL2 (default) or WebGPU (`--features webgpu`) |
| DMX input | Art-Net + sACN receivers in-process | WebSocket `ws(s)://<host>/dmx` from `by-bridge` |
| Assets | `assets/` on disk | `assets/` over HTTP, relative to the page |

## Prerequisites

```sh
rustup target add wasm32-unknown-unknown
# wasm-bindgen-cli must match the wasm-bindgen version in Cargo.lock exactly:
cargo install wasm-bindgen-cli --version "$(cargo metadata --format-version 1 \
  | jq -r '.packages[] | select(.name=="wasm-bindgen") | .version')"
# optional, shrinks the .wasm considerably:
#   install binaryen (wasm-opt) from your package manager
```

## Build

```sh
# 1. compile (release: the debug build is very large and slow in the browser)
cargo build -p by-app --release --target wasm32-unknown-unknown

# 2. generate the JS glue into web/pkg
wasm-bindgen --target web --no-typescript --out-dir web/pkg --out-name beamyard \
  target/wasm32-unknown-unknown/release/beamyard.wasm

# 3. optional: optimize
wasm-opt -Oz -o web/pkg/beamyard_bg.wasm web/pkg/beamyard_bg.wasm

# 4. make the assets reachable as web/assets (symlink or copy)
ln -sfn ../assets web/assets
```

`web/index.html` loads `pkg/beamyard.js` and renders into
`<canvas id="beamyard-canvas">`. `web/pkg/` and `web/assets` are build
output (see `web/.gitignore`).

Quick check without building a bundle (what CI does):

```sh
cargo check -p by-app --target wasm32-unknown-unknown
```

### WebGPU

The default web backend is WebGL2, which runs everywhere. To use WebGPU
(Chrome/Edge, Safari 26+, Firefox 141+ on Windows), build with
`--features webgpu`. WebGPU builds do not fall back to WebGL2, so ship the
WebGL2 build unless you know your audience's browsers.

## Serve

`by-bridge` serves the web build and the DMX WebSocket from one origin:

```sh
cargo run -p by-bridge --release -- --web-dir web --http 0.0.0.0:8080
# open http://<bridge-host>:8080/
```

Any static file server works for the page itself (e.g.
`python3 -m http.server -d web`), but then no DMX arrives unless a bridge
is reachable at `ws://<same host>/dmx`. The app shows the bridge status in
the top bar and reconnects every 3 s. The built-in "Demo DMX" generator
works without a bridge.

## Assets over HTTP

The app uses Bevy's `AssetServer` with root `assets/` (relative to the
page). Fixture type ids are paths below `assets/library/fixtures` without
the extension (e.g. `generic/generic-moving-spot` →
`assets/library/fixtures/generic/generic-moving-spot.gdtf`); `by-render`
loads them through its `GdtfLoader` on first use, over HTTP on the web, so
`web/assets` must point to the repository's `assets/` directory (step 4
above). Until a GDTF has arrived the fixture shows a placeholder body and
stays dark; its DMX footprint falls back to a built-in table for the
bundled generic fixtures, so the demo patch is identical on native and
web. `.meta` files are not requested (`AssetMetaCheck::Never`).

Natively the bundled generic fixtures are preloaded synchronously at
startup; the asset root is `$BEAMYARD_ASSETS`, `./assets`, or the
workspace `assets/` when run via cargo.

User files (GDTF, MVR, `.byard`) are loaded via File → Open / Import in the browser (file picker). Uploaded GDTFs last for the session.

Test hooks: `?select=<name>[|<name>…]` selects objects at startup; `?open=<url>` fetches and opens a `.byard` / `.mvr` / `.gdtf` (relative to the page); `?frame=1` frames the selection (`frame=clear` deselects afterwards) and `?orbit=<yaw>,<pitch>[,<zoom>]` sets the view (degrees, distance factor); `?walk=<x>,<y>,<z>[,<yaw>,<pitch>]` starts in first-person walk mode with the eye at core position `(x, y, z)` (meters, Z-up; the feet settle on the floor/stage below), heading `yaw` (degrees, 0 = looking upstage along +Y, counter-clockwise positive) and `pitch` (degrees, positive looks up), e.g. `?walk=0,-10,1.7,0,8` stands in the audience; `?haze=0.6&gobo=3&prism=3&split=0.5&proj=0` forces a look (natively via `BEAMYARD_SELECT` / `BEAMYARD_WALK` / `BEAMYARD_LOOK`).

## Walk mode

`V` (or the toolbar's "Walk (V)") switches the viewport to a first-person
camera; `Esc` (or `V`) returns to the orbit camera, focused a few meters in
front of you. WASD / arrow keys walk (1.4 m/s, `Shift` runs at 4 m/s), the
mouse wheel scales the speed, and holding the right mouse button looks
around, so no pointer lock is needed in the browser ("Lock pointer" hides
and locks it while looking). The eye stays 1.70 m above the floor or the top
of stage decks/risers/stairs (steps up to 0.45 m are climbed, so use the
stairs to get onto a high stage); "Fly" lifts that (`Space`/`E` up,
`C`/`Q` down). The FOV slider (default 70°) only affects walk mode. Keys are
ignored while a text field has focus; gizmo hotkeys are off in walk mode.

## Native-only extras

- Art-Net (UDP 6454) and sACN (multicast, universes of patched fixtures are
  joined automatically) receivers run in-process.
- Live control WebSocket `ws://127.0.0.1:7800/control` (see `docs/mcp.md`);
  `BEAMYARD_CONTROL=<addr>` changes the address, `BEAMYARD_CONTROL=off`
  disables it.
- `BEAMYARD_SCREENSHOT=<file.png>` saves a screenshot after ~4 s and exits
  (headless checks; needs a GPU or a software adapter such as lavapipe).
- `BEAMYARD_NO_DEMO=1` starts with the demo DMX generator off.
- Wayland: build with `--features wayland` (needs `libwayland-dev`).

## Notes / limits

- Browsers cannot receive UDP: Art-Net/sACN always go through `by-bridge`.
- WebGL2 limits the number of spot lights and shadow maps; keep
  `RenderSettings::max_shadow_casters` small (default 4).
- `uuid` uses `crypto.getRandomValues` on wasm (feature `js`, enabled for
  the wasm target in `by-app`).
