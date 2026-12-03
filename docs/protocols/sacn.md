# sACN / E1.31 – implementation notes (`by-sacn`)

## Layout
- `packet` – pure codec (wasm-compatible).
- `net` (native only) – `SacnReceiver`, `SacnSender`, multicast helpers.

Universe mapping: sACN universes are 1-based on the wire (1..=63999);
`UniverseId(n - 1)` (`universe_id` / `sacn_universe`). Multicast group of
universe *n*: `239.255.(n >> 8).(n & 0xFF)`, port 5568.

## Packets
| Packet | Root vector | Framing vector | Encode | Decode |
|---|---|---|---|---|
| Data | 0x04 | 0x02 | yes | yes |
| Synchronization | 0x08 | 0x01 | yes | yes (ignored by receiver) |
| Universe discovery | 0x08 | 0x02 | yes (paged, ≤ 512 universes/page) | yes |

Data packet offsets: root layer 0..38 (preamble 0x0010, ACN id
`ASC-E1.17`, flags+length, vector, CID 22..38); framing 38..115 (source name
44..108, priority 108, sync address 109, sequence 111, options 112,
universe 113); DMP 115..126 (vector 0x02, type 0xA1, first address 0,
increment 1, count = slots + 1, start code 125), slots 126.. .
Flags+length = `0x7000 | (PDU length)`. Decoding validates the ACN id,
vectors, DMP type/increment, property count (1..=513), universe range.

## Receiver
- Binds `bind_ip:5568` with SO_REUSEADDR/REUSEPORT. Use `0.0.0.0` for
  multicast (binding a unicast IP filters multicast on Linux).
- Multicast: `join(universe)` / `leave(universe)` at runtime (idempotent,
  shared socket), initial list from config, interface configurable. Failed
  joins are logged; unicast keeps working. Discovery group (universe 64214)
  is joined when `discovery` is on; discovered sources:
  `discovered_sources()` (forgotten after 25 s).
- Unicast is accepted for any universe.
- Sequence check per E1.31 6.7.2, per (CID, universe): reject if
  `-20 < new - last <= 0`.
- Stream terminated (options bit 6) → `DmxStore::remove_source`, which
  re-merges the remaining sources (or holds last look if none).
- Preview packets (bit 7) are ignored unless `accept_preview`.
- Start code ≠ 0 ignored (no per-address priority 0xDD yet).
- Priority (0..=200, clamped) is passed to the store: highest priority
  wins, equal priority → HTP. Source timeout 2.5 s via `DmxStore::expire`.

## Sender
`SacnSender` (CID random or given): `send` (multicast or unicast target,
auto sequence), `terminate` (3 stream-terminated packets), `send_discovery`.

## Missing / TODO
- Universe synchronization (sync address / sync packets are parsed but data
  is applied immediately).
- Per-address priority (start code 0xDD).
- Sending universe discovery periodically (the receiver side only listens).
- IPv6 multicast (`ff18::83:00:hi:lo`).
- E1.31 "sampling period" after a source appears (1.5 s) is not modelled.
