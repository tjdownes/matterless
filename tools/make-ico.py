#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 TJ Downes
#
# Build assets/logo/app-icon.ico (the Windows icon) from the PNG exports next to it. The PNGs are embedded unchanged (Windows Vista and
# later read PNG-compressed icon images), so the output is byte-for-byte reproducible. Run from the repository root: tools/make-ico.py
import struct
from pathlib import Path

SIZES = [16, 32, 64, 128, 256]
logo = Path("assets/logo")
pngs = [(s, (logo / f"app-icon-{s}.png").read_bytes()) for s in SIZES]
out = bytearray(struct.pack("<HHH", 0, 1, len(pngs)))  # reserved, type 1 = icon, image count
offset = 6 + 16 * len(pngs)
for size, data in pngs:
    out += struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(data), offset)  # 0 means 256
    offset += len(data)
for _, data in pngs:
    out += data
(logo / "app-icon.ico").write_bytes(out)
print(f"wrote {logo / 'app-icon.ico'} ({len(out)} bytes, sizes {SIZES})")
