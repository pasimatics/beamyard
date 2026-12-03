# Art-Net 4 – implementation notes (`by-artnet`)

## Layout
- `packet` – pure codec, wasm-compatible. Parsers take `&[u8]`.
- `net` (native only) – `ArtNetReceiver`, `ArtNetScanner`, `ArtNetSender`.

All packets: `"Art-Net\0"`, OpCode (u16 **LE**), then ProtVer (u16 BE, 14)
except ArtPollReply. Header = 12 bytes; body offsets below are absolute.

| OpCode | Packet | Encode | Decode | Notes |
|---|---|---|---|---|
| 0x2000 | ArtPoll | yes | yes | 14-byte legacy polls accepted; targeted mode (flags bit 5, top/bottom at 14/16) honoured when building replies |
| 0x2100 | ArtPollReply | yes | yes | full Art-Net 4 layout, 239 bytes; replies ≥ 207 bytes (pre-Art-Net 4) are accepted, missing fields = 0 |
| 0x5000 | ArtDmx | yes | yes | Sequence 12, Physical 13, SubUni 14, Net 15 (7 bit), Length BE 16, data 18.. ; odd lengths padded on encode, accepted on decode |
| 0x5200 | ArtSync | yes | yes | |
| 0x6000 | ArtAddress | yes | yes | 107 bytes; helpers `program_net/sub_net/sw_out` (bit 7 = program). Receiver only logs it |
| 0x8000 | ArtTodRequest | yes | yes | codec only |
| 0x8100 | ArtTodData | yes | yes | codec only |
| 0x8300 | ArtRdm | yes | yes | codec only, RDM payload without start code |

Universes are `by_core::UniverseId` = 15-bit Port-Address (Net:SubNet:Universe).

## Receiver
- Binds `bind_ip:6454` with SO_REUSEADDR (+ SO_REUSEPORT on unix) and
  broadcast enabled, so it coexists with other Art-Net software on the host.
  Note: with SO_REUSEPORT, *unicast* datagrams are load-balanced between
  sockets on Linux; broadcast reaches all.
- Background thread, 100 ms receive timeout; `stop()`/drop joins it.
- ArtDmx → `DmxStore::submit(SourceId::ArtNet(sender_ip), …, priority)`
  (default priority 100). Merging between multiple Art-Net sources is HTP
  via the store; Art-Net's "max. 2 sources"/LTP merge modes are not modelled.
- ArtSync (`honor_sync`, default on): after an ArtSync, ArtDmx is buffered
  and flushed on the next ArtSync; after 4 s without ArtSync the receiver
  falls back to immediate output (as per spec).
- ArtPoll → ArtPollReply, unicast to the poller's address/port. Node IP is
  `reply_ip`, else the bind IP, else the local IP routing towards the
  poller. Ports from `NodeInfo::ports` are grouped into pages of ≤ 4 ports
  sharing Net/SubNet; pages are numbered with BindIndex 1.. (and BindIp set
  when there is more than one page). Style = `StVisual`.
- The store's source timeout is driven by calling `DmxStore::expire` every
  100 ms from the receive thread.

## Scanner / sender
- `ArtNetScanner::scan(target, wait)` sends one ArtPoll and groups replies by
  IP+MAC into `DiscoveredNode { from, pages }`. Bind port 6454 to also see
  nodes that reply to the Art-Net port rather than the source port.
- `ArtNetSender` sends ArtDmx (auto sequence 1..255), ArtSync, ArtPoll.

## Missing / TODO
- ArtPollReply on change (flags bit 1) and periodic unsolicited replies.
- Applying ArtAddress (renaming / re-patching ports remotely).
- RDM: ArtTodControl, responding to ArtTodRequest/ArtRdm (M5).
- ArtDiagData, ArtIpProg, ArtTimeCode, ArtTrigger, ArtCommand, ArtNzs
  (non-zero start code) are not parsed.
- Multiple network interfaces: one receiver binds one IP.
