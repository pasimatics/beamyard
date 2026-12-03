# ADR 0003: Koordinaten und Einheiten

**Status:** angenommen

**Entscheidung:**
- Kern: Meter, Grad, **Z-up, rechtshändig** (wie MVR/GDTF; GDTF-Millimeter werden beim Import umgerechnet).
- Bevy nutzt Y-up. Die Umrechnung passiert ausschließlich in `by-render` (Rotation −90° um X).
- DMX-Universes sind 0-basiert (Art-Net-Port-Address, 15 bit). sACN-Universe *n* wird zu `UniverseId(n − 1)`.
