Beamyard - Stage & Lighting Visualizer
======================================

beamyard.exe      3D editor. Receives Art-Net (UDP 6454) and sACN directly.
by.exe            Tools: "by monitor", "by send", "by scan" (run in a terminal).
by-bridge.exe     Network bridge for the browser version.
beamyard-mcp.exe  MCP server for AI assistants (see docs/mcp.md in the repository).

Quick test without a console:
  by.exe send --protocol artnet -u 0 --target 127.0.0.1 --pattern chase

The demo fixtures are patched on universe 1 (Art-Net universe 0).
Switch off "Demo DMX" in the top bar so your console takes over.

If no DMX arrives, allow Beamyard in the Windows firewall (private network).

https://github.com/pasimatics/beamyard
