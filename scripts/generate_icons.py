"""Generates crisp multi-resolution Oncord brand icons (.ico + .png) for Tauri v2 Windows packaging.
Zero external runtime dependencies required: constructs valid PNG & multi-entry Windows ICO binary files directly!
"""
from __future__ import annotations

import math
import struct
import zlib
from pathlib import Path


def render_oncord_rgba(size: int) -> bytes:
    buf = bytearray(size * size * 4)
    cx = (size - 1) / 2.0
    cy = (size - 1) / 2.0
    radius = size * 0.45
    corner = size * 0.22

    for y in range(size):
        for x in range(size):
            idx = (y * size + x) * 4
            # Rounded squircle distance
            dx = max(abs(x - cx) - (radius - corner), 0.0)
            dy = max(abs(y - cy) - (radius - corner), 0.0)
            dist = math.hypot(dx, dy)
            if dist > corner + 1.0:
                buf[idx : idx + 4] = b"\x00\x00\x00\x00"
                continue

            alpha = 255 if dist <= corner else int(255 * max(0.0, 1.0 - (dist - corner)))

            # Deep obsidian background (#0b1222 -> #16233d)
            t = y / max(1, size - 1)
            r = int(11 + 14 * t)
            g = int(18 + 20 * t)
            b = int(34 + 30 * t)

            # Glowing cyan acoustic pulse ring ("O" of Oncord: #38bdf8) & emerald core (#22c55e)
            ring_d = math.hypot(x - cx, y - cy)
            outer_r = size * 0.27
            inner_r = size * 0.17
            if inner_r <= ring_d <= outer_r:
                # Cyan ring with gap on bottom-right for dynamic wave aesthetic
                angle = math.atan2(y - cy, x - cx)
                if not (0.35 < angle < 0.95):
                    r, g, b = 56, 189, 248
            elif ring_d <= size * 0.085:
                # Active voice emerald center dot
                r, g, b = 34, 197, 94

            buf[idx] = r
            buf[idx + 1] = g
            buf[idx + 2] = b
            buf[idx + 3] = alpha
    return bytes(buf)


def encode_png(width: int, height: int, rgba: bytes) -> bytes:
    def chunk(tag: bytes, data: bytes) -> bytes:
        crc = zlib.crc32(tag + data) & 0xFFFFFFFF
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", crc)

    raw_rows = bytearray()
    stride = width * 4
    for y in range(height):
        raw_rows.append(0)  # Filter type 0 (None)
        raw_rows.extend(rgba[y * stride : (y + 1) * stride])

    ihdr = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    idat = zlib.compress(bytes(raw_rows), 9)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", idat) + chunk(b"IEND", b"")


def encode_ico(png_entries: list[tuple[int, bytes]]) -> bytes:
    header = struct.pack("<HHH", 0, 1, len(png_entries))
    directory = bytearray()
    offset = 6 + 16 * len(png_entries)
    payloads = bytearray()

    for size, png_data in png_entries:
        dim_byte = 0 if size >= 256 else size
        directory.extend(
            struct.pack(
                "<BBBBHHII",
                dim_byte,
                dim_byte,
                0,
                0,
                1,
                32,
                len(png_data),
                offset,
            )
        )
        payloads.extend(png_data)
        offset += len(png_data)

    return header + bytes(directory) + bytes(payloads)


def main() -> None:
    icons_dir = Path(__file__).resolve().parent.parent / "apps" / "desktop" / "src-tauri" / "icons"
    icons_dir.mkdir(parents=True, exist_ok=True)

    png_by_size: dict[int, bytes] = {}
    for s in (16, 32, 48, 64, 128, 256):
        png_by_size[s] = encode_png(s, s, render_oncord_rgba(s))

    (icons_dir / "32x32.png").write_bytes(png_by_size[32])
    (icons_dir / "128x128.png").write_bytes(png_by_size[128])
    (icons_dir / "128x128@2x.png").write_bytes(png_by_size[256])
    (icons_dir / "icon.png").write_bytes(png_by_size[256])

    ico_bytes = encode_ico([(s, png_by_size[s]) for s in (16, 32, 48, 64, 128, 256)])
    (icons_dir / "icon.ico").write_bytes(ico_bytes)
    print(f"Generated Oncord icons in {icons_dir}")


if __name__ == "__main__":
    main()
