# PawnIO modules

Signed modules for the [PawnIO](https://pawnio.eu) driver, from the official
[PawnIO.Modules 0.2.11 release](https://github.com/namazso/PawnIO.Modules/releases/tag/0.2.11).
They are licensed under the GNU LGPL 2.1 (see `COPYING`); the source is in that repository.

- `AMDFamily17.bin` – AMD Ryzen and later (family 17h–1Ah): temperature and energy counters
- `IntelMSR.bin` – Intel processors: temperature and energy counters
- `LpcIO.bin` – the motherboard's monitoring chip (Super I/O): fans, voltages, board temperatures

HWGlance only reads from them. The driver itself is not included: users install it from pawnio.eu.
