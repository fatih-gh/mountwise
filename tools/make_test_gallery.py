import struct
import sys
from pathlib import Path


def jpeg_with_exif(when: str, salt: int) -> bytes:
    tiff = b"MM\x00\x2a\x00\x00\x00\x08"
    tiff += struct.pack(">H", 1) + bytes([0x87, 0x69, 0, 4, 0, 0, 0, 1]) + struct.pack(">I", 26) + struct.pack(">I", 0)
    tiff += struct.pack(">H", 1) + bytes([0x90, 0x03, 0, 2, 0, 0, 0, 20]) + struct.pack(">I", 44) + struct.pack(">I", 0)
    tiff += when.encode() + b"\x00"
    app1 = b"Exif\x00\x00" + tiff
    return b"\xff\xd8\xff\xe1" + struct.pack(">H", len(app1) + 2) + app1 + bytes([0xFF, 0xFE, 0, 3, salt]) + b"\xff\xd9"


def jpeg_plain(salt: int) -> bytes:
    return b"\xff\xd8\xff\xe0\x00\x10JFIF\x00\x01\x01\x00\x00\x01\x00\x01\x00\x00" + bytes([0xFF, 0xFE, 0, 3, salt]) + b"\xff\xd9"


def atom(kind: bytes, payload: bytes) -> bytes:
    return struct.pack(">I", len(payload) + 8) + kind + payload


def movie(*children: bytes) -> bytes:
    return atom(b"ftyp", b"isom\x00\x00\x02\x00") + atom(b"moov", b"".join(children))


def mvhd(secs_since_1904: int) -> bytes:
    payload = bytearray(100)
    payload[4:8] = struct.pack(">I", secs_since_1904)
    return atom(b"mvhd", bytes(payload))


def mp4(secs_since_1904: int) -> bytes:
    return movie(mvhd(secs_since_1904))


def iphone_mov(unix_utc: int, local: str) -> bytes:
    keys = bytes(4) + struct.pack(">I", 1) + atom(b"mdta", b"com.apple.quicktime.creationdate")
    data = atom(b"data", struct.pack(">I", 1) + bytes(4) + local.encode())
    meta = atom(b"hdlr", bytes(25)) + atom(b"keys", keys) + atom(b"ilst", atom(struct.pack(">I", 1), data))
    return movie(mvhd(unix_utc + 2_082_844_800), atom(b"meta", meta))


def main(root: Path):
    files = {
        "DCIM/Camera/IMG_20200101_000000.jpg": jpeg_with_exif("2024:05:12 14:30:00", 1),
        "DCIM/IMG_1234.JPG": jpeg_with_exif("2023:07:04 20:15:00", 2),
        "DCIM/IMG_1234.MOV": mp4(0),
        "DCIM/IMG_1234.AAE": b"<plist/>",
        "DCIM/clip.mp4": mp4(1_642_248_000 + 2_082_844_800),
        "DCIM/IMG_5000.MOV": iphone_mov(1_704_083_400, "2023-12-31T23:30:00-0500"),
        "WhatsApp/Media/WhatsApp Images/IMG-20220315-WA0001.jpg": jpeg_plain(3),
        "Pictures/Screenshots/Screenshot_2021-11-02-10-00-00.png": b"\x89PNG\r\n\x1a\n test",
        "Takeout/IMG_9.jpg": jpeg_plain(4),
        "Takeout/IMG_9.jpg.json": b'{"photoTakenTime":{"timestamp":"1263556800"}}',
        "Old Scans/scan001.jpg": jpeg_plain(5),
        "Copies/IMG_1234 copy.JPG": jpeg_with_exif("2023:07:04 20:15:00", 2),
        "Phone Backup/IMG_1234.JPG": jpeg_with_exif("2023:07:04 20:15:00", 2),
        "notes.txt": b"not a picture",
    }
    for rel, data in files.items():
        p = root / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_bytes(data)
    expected = [
        ("2024/2024-05 May/IMG_20200101_000000.jpg", "DCIM/Camera/IMG_20200101_000000.jpg"),
        ("2023/2023-07 July/IMG_1234.JPG", "DCIM/IMG_1234.JPG"),
        ("2023/2023-07 July/IMG_1234.MOV", "DCIM/IMG_1234.MOV"),
        ("2023/2023-07 July/IMG_1234.AAE", "DCIM/IMG_1234.AAE"),
        ("2022/2022-01 January/clip.mp4", "DCIM/clip.mp4"),
        ("2023/2023-12 December/IMG_5000.MOV", "DCIM/IMG_5000.MOV"),
        ("WhatsApp/2022/2022-03 March/IMG-20220315-WA0001.jpg", "WhatsApp/Media/WhatsApp Images/IMG-20220315-WA0001.jpg"),
        ("Screenshots/2021/2021-11 November/Screenshot_2021-11-02-10-00-00.png", "Pictures/Screenshots/Screenshot_2021-11-02-10-00-00.png"),
        ("2010/2010-01 January/IMG_9.jpg", "Takeout/IMG_9.jpg"),
        ("2010/2010-01 January/IMG_9.jpg.json", "Takeout/IMG_9.jpg.json"),
        ("Undated/Old Scans/scan001.jpg", "Old Scans/scan001.jpg"),
        ("2023/2023-07 July/IMG_1234 copy.JPG", "Copies/IMG_1234 copy.JPG"),
    ]
    for dest, src in expected:
        print(f"{dest}\t{src}")


if __name__ == "__main__":
    main(Path(sys.argv[1]))
