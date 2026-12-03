# Art-Net 4 – implementation notes (`by-artnet`)

## Layout
- `packet` – pure codec, wasm-compatible. Parsers take `&[u8]`.
- `rdm` (pure) – `RdmHandler`: virtual RDM responders behind the node's
  ports (uses `by-rdm`, see `rdm.md`).
- `net` (native only) – `ArtNetReceiver`, `ArtNetScanner`, `ArtNetSender`.

All packets: `"Art-Net\0"`, OpCode (u16 **LE**), then ProtVer (u16 BE, 14)
except ArtPollReply. Header = 12 bytes; body offsets below are absolute.

| OpCode | Packet | Encode | Decode | Notes |
|---|---|---|---|---|
| 0x2000 | ArtPoll | yes | yes | 14-byte legacy polls accepted; targeted mode (flags bit 5, top/bottom at 14/16) honoured when building replies; flags bit 1 = reply on change |
| 0x2100 | ArtPollReply | yes | yes | full Art-Net 4 layout, 239 bytes; replies ≥ 207 bytes (pre-Art-Net 4) are accepted, missing fields = 0 |
| 0x5000 | ArtDmx | yes | yes | Sequence 12, Physical 13, SubUni 14, Net 15 (7 bit), Length BE 16, data 18.. ; odd lengths padded on encode, accepted on decode |
| 0x5200 | ArtSync | yes | yes | |
| 0x6000 | ArtAddress | yes | yes | 107 bytes; helpers `program_net/sub_net/sw_out` (bit 7 = program); applied by the receiver (`NodeInfo::apply_address`) |
| 0x8000 | ArtTodRequest | yes | yes | Net 21, Command 22, AdCount 23, addresses 24.. ; answered with ArtTodData |
| 0x8100 | ArtTodData | yes | yes | RdmVer 12, Port 13, BindIndex 20, Net 21, CommandResponse 22, Address 23, UidTotal BE 24, BlockCount 26, UidCount 27, UIDs 28.. |
| 0x8200 | ArtTodControl | yes | yes | Net 21, Command 22 (AtcFlush = 1), Address 23 |
| 0x8300 | ArtRdm | yes | yes | RdmVer 12, FifoAvail 19, FifoMax 20, Net 21, Command 22, Address 23, RDM payload without start code (checksum included) 24.. |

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
- ArtAddress (`accept_address`, default on): non-empty short/long names
  replace the node's names; Net/Sub-Net/SwOut (bit 7 set) re-program the
  ports of the page selected by BindIndex (0/1 = first page). The sender
  always receives an ArtPollReply. Input ports and the Command field
  (merge modes, indicators, cancel) are not modelled. The current node
  description is available via `ArtNetReceiver::node_info()`.
- Reply on change: controllers whose last ArtPoll had flags bit 1 set are
  remembered (for 30 s after their last poll) and get unsolicited
  ArtPollReply pages (unicast) when the node changes
  (`set_node_info`, ArtAddress) and unsolicited ArtTodData when the TOD of
  a served universe changes (`RdmHandler::set_responders`).

## RDM
Enabled by `ReceiverConfig::rdm = Some(RdmHandler)` (also sets
`NodeInfo::rdm`: Status1 bit 1 "RDM capable", GoodOutputB bit 7 cleared).
Without a handler RDM packets are ignored.
- ArtTodRequest: for each requested port-address that is a node port or
  has responders, ArtTodData with the sorted UIDs of the responders patched
  to that universe, ≤ 200 UIDs per packet (BlockCount = packet index,
  UidTotal = all). BindIndex/Port are taken from the ArtPollReply page
  layout (`NodeInfo::port_of`), BindIndex 1/Port 1 if it is no node port.
  An empty TOD is sent as one packet with 0 UIDs.
- ArtTodControl AtcFlush: discovery state reset (mute flags cleared), TOD
  re-sent. Other commands are ignored.
- ArtRdm (ArProcess): the RDM message is routed to the responders on that
  port-address; the response goes back as ArtRdm with the same Net/Address.
  SET changes are queued (`RdmHandler::take_changes`). DISC_UNIQUE_BRANCH
  is not carried over Art-Net (the node does discovery itself).
- Replies are unicast to the requesting controller (Art-Net 4 allows
  directed broadcast for ArtTodData; unicast keeps traffic local).
- `RdmHandler` is shared with the app: `set_responders` on patch changes,
  `take_changes` every frame (see `rdm.md` for the wiring).

## Scanner / sender
- `ArtNetScanner::scan(target, wait)` sends one ArtPoll and groups replies by
  IP+MAC into `DiscoveredNode { from, pages }`. Bind port 6454 to also see
  nodes that reply to the Art-Net port rather than the source port.
- `ArtNetSender` sends ArtDmx (auto sequence 1..255), ArtSync, ArtPoll.

## Missing / TODO
- Periodic unsolicited ArtPollReplies (only on change).
- ArtAddress commands (merge mode, LED indicators, port direction).
- ArtRdmSub, RDM sub-devices.
- ArtDiagData, ArtIpProg, ArtTimeCode, ArtTrigger, ArtCommand, ArtNzs
  (non-zero start code) are not parsed.
- Multiple network interfaces: one receiver binds one IP.
