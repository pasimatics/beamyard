# RDM – virtual responders (`by-rdm`, `by-artnet::rdm`)

Beamyard exposes every virtual fixture as an RDM (ANSI E1.20) responder so
that consoles and RDM tools can discover the patch, read fixture
information and re-address fixtures remotely — like real fixtures behind an
Art-Net node.

## Crates
- `by-rdm` (pure, wasm-compatible)
  - `message` – codec: `RdmMessage` (encode with/without start code,
    decode both forms, 16-bit checksum verified when present), `Uid`,
    `CommandClass`, `ResponseType`, `NackReason`, `pid::*`, `category::*`,
    DISC_UNIQUE_BRANCH response encoding (`encode/decode_discovery_response`).
  - `responder` – `ResponderInfo` (plain description), `VirtualResponder`,
    `ResponderSet`, `RdmChange`/`RdmChangeKind`, `DeviceInfo` (parser).
  - `scene` – `responders_from_scene(scene, lookup)`, `change_to_command`,
    `tag_of` / `object_for_tag`.
- `by-artnet::rdm::RdmHandler` – shared (Arc/Mutex) responder state for an
  `ArtNetReceiver` (see `artnet.md`).

## UIDs
`7FF0:xxxxxxxx`: manufacturer id from the ESTA prototype range
(0x7FF0..=0x7FFF, `BEAMYARD_MANUFACTURER = 0x7FF0`); device id = 32-bit
FNV-1a of the fixture's `ObjectId` bytes (`Uid::from_key`), never
`0xFFFFFFFF`. `responders_from_scene` resolves hash collisions by
incrementing the device id (stable as long as the scene order is). The
UID is therefore stable across sessions and project save/load.

## Message format
| Offset (with SC) | Field |
|---|---|
| 0 | START code 0xCC (omitted in ArtRdm) |
| 1 | Sub-START 0x01 |
| 2 | Message length = 24 + PDL |
| 3..9 / 9..15 | Destination / source UID (big-endian) |
| 15 | Transaction number |
| 16 | Port ID (request) / response type (response) |
| 17 | Message count (always 0, no queued messages) |
| 18..20 | Sub-device (only root 0 is supported) |
| 20 | Command class 0x10/0x11 discovery, 0x20/0x21 GET, 0x30/0x31 SET |
| 21..23 | PID |
| 23 | PDL (≤ 231) |
| 24.. | parameter data, then checksum (sum of all bytes incl. SC) |

## Supported parameters
| PID | GET | SET | Notes |
|---|---|---|---|
| DISC_UNIQUE_BRANCH 0x0001 | – | – | Discovery class; answered when not muted and lower ≤ UID ≤ upper (several responders = collision, all replies returned) |
| DISC_MUTE / DISC_UN_MUTE 0x0002/3 | – | – | Discovery class; control field 0x0000; no reply to broadcasts |
| SUPPORTED_PARAMETERS 0x0050 | yes | NACK | lists the optional PIDs below (required PIDs are not listed, E1.20 10.4.1) |
| DEVICE_INFO 0x0060 | yes | NACK | protocol 1.0, model id (hash of fixture type id), category (default FIXTURE 0x0100), software version id, footprint of the current personality, personality n/count, start address (0xFFFF when unpatched/no footprint), 0 sub-devices, 0 sensors |
| DEVICE_MODEL_DESCRIPTION 0x0080 | yes | NACK | GDTF fixture type name |
| MANUFACTURER_LABEL 0x0081 | yes | NACK | GDTF manufacturer |
| DEVICE_LABEL 0x0082 | yes | yes | fixture name; SET → `RdmChangeKind::Label` |
| SOFTWARE_VERSION_LABEL 0x00C0 | yes | NACK | `Beamyard <version>` |
| DMX_PERSONALITY 0x00E0 | yes | yes | personalities = GDTF DMX modes (1-based, GDTF order); SET → `Personality { index, description }` |
| DMX_PERSONALITY_DESCRIPTION 0x00E1 | yes | NACK | footprint + mode name |
| DMX_START_ADDRESS 0x00F0 | yes | yes | 1..=512 else NACK DATA_OUT_OF_RANGE; SET → `StartAddress(n)` (within the current universe) |
| IDENTIFY_DEVICE 0x1000 | yes | yes | 0/1; SET → `Identify(bool)` |

Other PIDs: NACK UNKNOWN_PID. Wrong PD length: NACK FORMAT_ERROR.
Non-root sub-device: NACK SUB_DEVICE_OUT_OF_RANGE. GET to a broadcast UID
is not answered; SET to a broadcast (or manufacturer broadcast) UID is
applied to all addressed responders without a reply. Sensors are not
implemented (sensor count 0).

SETs update the responder immediately (a following GET returns the new
value) and are queued as `RdmChange { uid, tag, universe, kind }`. The app
remains the source of truth: when it pushes a new responder list (after
applying or rejecting the change) the responder state is replaced; the
discovery mute flag of UIDs that stay is preserved.

## Wiring in the app (by-app)
1. Build a lookup `fixture_type id → FixtureTypeInfo { manufacturer, model,
   category, modes: Vec<Personality { description: mode name, footprint:
   channel count }> }` from the fixture library / parsed GDTF.
2. `let handler = RdmHandler::new(by_rdm::responders_from_scene(&scene,
   lookup));` and start the receiver with `ReceiverConfig { rdm:
   Some(handler.clone()), node: NodeInfo { ports: <patched universes>, .. },
   .. }`.
3. Whenever the scene/patch changes: `handler.set_responders(
   responders_from_scene(&scene, lookup))` and
   `receiver.set_node_info(NodeInfo { ports: <patched universes>, .. })`
   (subscribed controllers get unsolicited ArtPollReply / ArtTodData).
4. Every frame: `for c in handler.take_changes()` →
   - `by_rdm::change_to_command(&scene, &c)` gives `SetPatch` (start address)
     or `Rename` (label) → execute through `History` like any edit;
   - `Personality { description, .. }`: set the fixture's `mode` to
     `description` (needs a "set fixture mode" scene command – not in
     by-core yet);
   - `Identify(on)`: highlight/flash the fixture in the viewport (view
     state, not a scene change).
   Then push the updated responder list (step 3).

## Not implemented
- Sub-devices, sensors, status/queued messages, ACK_TIMER/ACK_OVERFLOW
  (all responses fit into one message), PARAMETER_DESCRIPTION
  (manufacturer PIDs), SLOT_INFO, RDM over sACN (E1.33/RDMnet).
