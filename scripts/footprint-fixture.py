"""Create a new, isolated desktop dataset; never reuse a user's data directory."""
import argparse
import hashlib
from pathlib import Path
import sqlite3
import struct
import zlib


def create_fixture(root, capture=False):
    root.mkdir(parents=True, exist_ok=False)
    images = root / "images"
    images.mkdir()
    png = images / "fixture.png"

    def chunk(kind, body):
        return struct.pack(">I", len(body)) + kind + body + struct.pack(
            ">I", zlib.crc32(kind + body) & 0xffffffff)

    png.write_bytes(b"\x89PNG\r\n\x1a\n"
                    + chunk(b"IHDR", struct.pack(">IIBBBBB", 1600, 900, 8, 2, 0, 0, 0))
                    + chunk(b"IDAT", zlib.compress((b"\0" + b"\x40\x90\xb0" * 1600) * 900))
                    + chunk(b"IEND", b""))
    with sqlite3.connect(root / "trayclip.db") as conn:
        conn.executescript("""
            CREATE TABLE app_settings (
                id INTEGER PRIMARY KEY, retention_limit INTEGER NOT NULL,
                launch_on_startup INTEGER NOT NULL, pause_capture INTEGER NOT NULL,
                locale TEXT NOT NULL, accessibility_prompted INTEGER NOT NULL,
                close_behavior TEXT NOT NULL, url_toast INTEGER NOT NULL);
            CREATE TABLE clips (
                id INTEGER PRIMARY KEY AUTOINCREMENT, content_type TEXT NOT NULL,
                plain_text TEXT, rich_text TEXT, summary TEXT NOT NULL, image_path TEXT,
                file_paths_json TEXT NOT NULL DEFAULT '[]', source_app TEXT NOT NULL,
                is_pinned INTEGER NOT NULL DEFAULT 0, is_truncated INTEGER NOT NULL DEFAULT 0,
                group_id INTEGER, created_at TEXT NOT NULL, updated_at TEXT NOT NULL,
                last_used_at TEXT, content_hash TEXT NOT NULL, position_updated_at TEXT NOT NULL);
        """)
        conn.execute("INSERT INTO app_settings VALUES(1, 1000, 0, ?, 'zh-CN', 1, 'hide', 1)",
                     (0 if capture else 1,))
        for index in range(500):
            text = f"Footprint fixture {index:03}: " + "local clipboard text " * 100
            image = index % 25 == 0
            conn.execute("""
                INSERT INTO clips(content_type, plain_text, summary, image_path, source_app,
                    created_at, updated_at, content_hash, position_updated_at)
                VALUES(?, ?, ?, ?, 'Footprint fixture', ?, ?, ?, ?)
            """, ("image" if image else "plain_text", None if image else text,
                  f"Fixture {index:03}", str(png.resolve()) if image else None,
                  "2026-12-04T00:00:00Z", "2026-12-04T00:00:00Z",
                  hashlib.sha256(text.encode()).hexdigest(), "2026-12-04T00:00:00Z"))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path, help="A NEW isolated data directory")
    parser.add_argument("--capture", action="store_true", help="Enable clipboard monitoring for manual native tests")
    args = parser.parse_args()
    create_fixture(args.root, args.capture)
