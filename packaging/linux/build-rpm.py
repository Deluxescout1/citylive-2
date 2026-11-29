#!/usr/bin/env python3
"""Build an x86_64 binary .rpm from a staged root directory without rpmbuild.

Usage:
    build-rpm.py --root <stage_root> --out <out.rpm> --name citylive-2 --version 0.3.0 --release 1
"""

import argparse
import gzip
import hashlib
import io
import os
import stat
import struct
import time

RPM_LEAD_MAGIC = b"\xed\xab\xee\xdb"
RPM_HEADER_MAGIC = b"\x8e\xad\xe8\x01\x00\x00\x00\x00"

# Header tag types
RPM_INT16_TYPE = 3
RPM_INT32_TYPE = 4
RPM_STRING_TYPE = 6
RPM_BIN_TYPE = 7
RPM_STRING_ARRAY_TYPE = 8
RPM_I18NSTRING_TYPE = 9


def align_up(n: int, align: int) -> int:
    rem = n % align
    return n if rem == 0 else n + (align - rem)


def encode_header(entries: list[tuple[int, int, object]]) -> bytes:
    """Encode an RPM header section from (tag, type, value) tuples."""
    # The region tag (62 signature / 63 header immutable) is the first index entry, and
    # rpm's headerImport requires its 16-byte trailer to be the *last* thing in the data
    # store (region offset + 16 == data length), so its data is written after the rest.
    region = [e for e in entries if e[0] in (62, 63)]
    others = sorted((e for e in entries if e[0] not in (62, 63)), key=lambda e: e[0])
    index_buf = bytearray()
    data_buf = bytearray()
    region_index = bytearray()

    for tag, typ, val in others:
        if typ == RPM_INT16_TYPE:
            vals = val if isinstance(val, list) else [val]
            align = 2
            pad = align_up(len(data_buf), align) - len(data_buf)
            data_buf.extend(b"\x00" * pad)
            offset = len(data_buf)
            count = len(vals)
            for v in vals:
                data_buf.extend(struct.pack(">H", v & 0xFFFF))
        elif typ == RPM_INT32_TYPE:
            vals = val if isinstance(val, list) else [val]
            align = 4
            pad = align_up(len(data_buf), align) - len(data_buf)
            data_buf.extend(b"\x00" * pad)
            offset = len(data_buf)
            count = len(vals)
            for v in vals:
                data_buf.extend(struct.pack(">I", v & 0xFFFFFFFF))
        elif typ in (RPM_STRING_TYPE, RPM_I18NSTRING_TYPE):
            s = val.encode("utf-8") + b"\x00"
            offset = len(data_buf)
            count = 1
            data_buf.extend(s)
        elif typ == RPM_STRING_ARRAY_TYPE:
            vals = val
            offset = len(data_buf)
            count = len(vals)
            for s in vals:
                data_buf.extend(s.encode("utf-8") + b"\x00")
        elif typ == RPM_BIN_TYPE:
            b = bytes(val)
            offset = len(data_buf)
            count = len(b)
            data_buf.extend(b)
        else:
            raise ValueError(f"unsupported RPM tag type {typ}")

        index_buf.extend(struct.pack(">IIII", tag, typ, offset, count))

    for tag, typ, val in region:
        b = bytes(val)
        region_index.extend(struct.pack(">IIII", tag, typ, len(data_buf), len(b)))
        data_buf.extend(b)
    index_buf = region_index + index_buf

    header = bytearray(RPM_HEADER_MAGIC)
    header.extend(struct.pack(">II", len(entries), len(data_buf)))
    header.extend(index_buf)
    header.extend(data_buf)
    return bytes(header)


def build_cpio_and_meta(root: str, mtime: int):
    """Walk `root` and build an SVR4 newc cpio archive plus RPM file metadata."""
    cpio = io.BytesIO()
    files = []
    ino = 1

    # Collect entries deterministically (excluding directories owned by filesystem itself).
    # Create only package-owned directories under /usr/lib/citylive-2, /usr/share/citylive-2, /usr/share/doc/citylive-2.
    owned_prefixes = (
        "/usr/lib/citylive-2",
        "/usr/share/citylive-2",
        "/usr/share/doc/citylive-2",
        "/usr/share/gnome-shell/extensions/citylive-iso@citylive.org",
    )

    all_paths = []
    for dirpath, dirnames, filenames in os.walk(root):
        dirnames.sort()
        filenames.sort()
        rel_dir = "/" + os.path.relpath(dirpath, root).replace(os.sep, "/")
        if rel_dir == "/.":
            rel_dir = "/"
        for d in dirnames:
            p = ("/" if rel_dir == "/" else rel_dir + "/") + d
            if any(p == pref or p.startswith(pref + "/") for pref in owned_prefixes):
                all_paths.append((os.path.join(dirpath, d), p, True))
        for f in filenames:
            p = ("/" if rel_dir == "/" else rel_dir + "/") + f
            all_paths.append((os.path.join(dirpath, f), p, False))

    all_paths.sort(key=lambda item: item[1])

    total_size = 0
    for host_path, pkg_path, is_dir in all_paths:
        lst = os.lstat(host_path)
        if stat.S_ISLNK(lst.st_mode):
            target = os.readlink(host_path)
            payload_bytes = target.encode("utf-8")
            mode = stat.S_IFLNK | 0o777
            size = len(payload_bytes)
            digest = ""
            linkto = target
        elif is_dir:
            payload_bytes = b""
            mode = stat.S_IFDIR | 0o755
            size = 0
            digest = ""
            linkto = ""
        else:
            with open(host_path, "rb") as fh:
                payload_bytes = fh.read()
            perm = 0o755 if (lst.st_mode & 0o111) else 0o644
            mode = stat.S_IFREG | perm
            size = len(payload_bytes)
            digest = hashlib.sha256(payload_bytes).hexdigest()
            linkto = ""
            total_size += size

        cpio_name = ("." + pkg_path).encode("utf-8") + b"\x00"
        hdr = (
            f"070701"
            f"{ino:08X}{mode:08X}{0:08X}{0:08X}"
            f"{1:08X}{mtime:08X}{size:08X}"
            f"{0:08X}{0:08X}{0:08X}{0:08X}"
            f"{len(cpio_name):08X}{0:08X}"
        ).encode("ascii")
        cpio.write(hdr)
        cpio.write(cpio_name)
        pad = align_up(len(hdr) + len(cpio_name), 4) - (len(hdr) + len(cpio_name))
        cpio.write(b"\x00" * pad)
        if size > 0:
            cpio.write(payload_bytes)
            pad2 = align_up(size, 4) - size
            cpio.write(b"\x00" * pad2)

        dirname, basename = os.path.split(pkg_path)
        if not dirname.endswith("/"):
            dirname += "/"
        files.append({
            "dirname": dirname,
            "basename": basename,
            "size": size,
            "mode": mode,
            "mtime": mtime,
            "digest": digest,
            "linkto": linkto,
            "inode": ino,
        })
        ino += 1

    # Trailer
    trailer = b"TRAILER!!!\x00"
    hdr = (
        f"070701"
        f"{0:08X}{0:08X}{0:08X}{0:08X}"
        f"{1:08X}{0:08X}{0:08X}"
        f"{0:08X}{0:08X}{0:08X}{0:08X}"
        f"{len(trailer):08X}{0:08X}"
    ).encode("ascii")
    cpio.write(hdr)
    cpio.write(trailer)
    pad = align_up(len(hdr) + len(trailer), 4) - (len(hdr) + len(trailer))
    cpio.write(b"\x00" * pad)

    raw_cpio = cpio.getvalue()
    gz_buf = io.BytesIO()
    with gzip.GzipFile(fileobj=gz_buf, mode="wb", compresslevel=9, mtime=mtime) as gz:
        gz.write(raw_cpio)
    return files, total_size, len(raw_cpio), gz_buf.getvalue()


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--root", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--name", default="citylive-2")
    ap.add_argument("--version", required=True)
    ap.add_argument("--release", default="1")
    ap.add_argument("--postin", default="")
    args = ap.parse_args()

    mtime = 1767225600  # 2026-01-01 00:00:00 UTC for reproducibility
    files, installed_size, raw_cpio_size, payload_gz = build_cpio_and_meta(args.root, mtime)

    dirnames = []
    dir_map = {}
    dirindexes = []
    for f in files:
        d = f["dirname"]
        if d not in dir_map:
            dir_map[d] = len(dirnames)
            dirnames.append(d)
        dirindexes.append(dir_map[d])

    # Build immutable header region (standard RPM v4 requirement for rpm/dnf/zypper).
    # First build main tags, then wrap with RPMTAG_HEADERIMMUTABLE (63).
    postin_script = ""
    if args.postin and os.path.isfile(args.postin):
        with open(args.postin, "r", encoding="utf-8") as fh:
            postin_script = fh.read()

    # Dependencies: standard ELF libc/libm/ld-linux + /bin/sh
    requires = ["/bin/sh", "libc.so.6()(64bit)", "libm.so.6()(64bit)", "libpthread.so.0()(64bit)", "libdl.so.2()(64bit)",
                "libxkbcommon-x11.so.0()(64bit)"]
    req_flags = [0] * len(requires)
    req_vers = [""] * len(requires)

    provides = [args.name, f"{args.name}(x86-64)"]
    prov_flags = [8, 8]  # RPMSENSE_EQUAL
    prov_vers = [f"{args.version}-{args.release}"] * 2

    main_entries = [
        (100, RPM_STRING_ARRAY_TYPE, ["C"]),  # HEADERI18NTABLE
        (1000, RPM_STRING_TYPE, args.name),
        (1001, RPM_STRING_TYPE, args.version),
        (1002, RPM_STRING_TYPE, args.release),
        (1004, RPM_I18NSTRING_TYPE, "Living isometric pixel-art city as a desktop wallpaper"),
        (1005, RPM_I18NSTRING_TYPE, (
            "Citylive 2 grows a small isometric pixel-art city on your desktop, with the "
            "real sun, moon, weather and seasons for your location. Enable the user service "
            "to start it: systemctl --user enable --now citylive-2.service"
        )),
        (1006, RPM_INT32_TYPE, mtime),
        (1009, RPM_INT32_TYPE, installed_size),
        (1014, RPM_STRING_TYPE, "MIT"),
        (1016, RPM_I18NSTRING_TYPE, "Amusements/Graphics"),
        (1020, RPM_STRING_TYPE, "https://github.com/Deluxescout1/citylive-2"),
        (1021, RPM_STRING_TYPE, "linux"),
        (1022, RPM_STRING_TYPE, "x86_64"),
        (1028, RPM_INT32_TYPE, [f["size"] for f in files]),
        (1030, RPM_INT16_TYPE, [f["mode"] for f in files]),
        (1033, RPM_INT16_TYPE, [0 for _ in files]),
        (1034, RPM_INT32_TYPE, [f["mtime"] for f in files]),
        (1035, RPM_STRING_ARRAY_TYPE, [f["digest"] for f in files]),
        (1036, RPM_STRING_ARRAY_TYPE, [f["linkto"] for f in files]),
        (1037, RPM_INT32_TYPE, [0 for _ in files]),
        (1039, RPM_STRING_ARRAY_TYPE, ["root" for _ in files]),
        (1040, RPM_STRING_ARRAY_TYPE, ["root" for _ in files]),
        (1044, RPM_STRING_TYPE, f"{args.name}-{args.version}-{args.release}.src.rpm"),
        (1047, RPM_STRING_ARRAY_TYPE, provides),
        (1048, RPM_INT32_TYPE, req_flags),
        (1049, RPM_STRING_ARRAY_TYPE, requires),
        (1050, RPM_STRING_ARRAY_TYPE, req_vers),
        (1095, RPM_INT32_TYPE, [1 for _ in files]),  # FILEDEVICES
        (1096, RPM_INT32_TYPE, [f["inode"] for f in files]),  # FILEINODES
        (1097, RPM_STRING_ARRAY_TYPE, ["" for _ in files]),  # FILELANGS
        (1112, RPM_INT32_TYPE, prov_flags),
        (1113, RPM_STRING_ARRAY_TYPE, prov_vers),
        (1116, RPM_INT32_TYPE, dirindexes),
        (1117, RPM_STRING_ARRAY_TYPE, [f["basename"] for f in files]),
        (1118, RPM_STRING_ARRAY_TYPE, dirnames),
        (1124, RPM_STRING_TYPE, "cpio"),
        (1125, RPM_STRING_TYPE, "gzip"),
        (1126, RPM_STRING_TYPE, "9"),
        (5011, RPM_INT32_TYPE, 8),  # SHA-256 file digests
        # rpm >= 4.14 verifies the payload against these; rpm 6 (Fedora 45) refuses a
        # package without any payload digest ("does not verify: no digest").
        (5092, RPM_STRING_ARRAY_TYPE, [hashlib.sha256(payload_gz).hexdigest()]),  # PAYLOADDIGEST
        (5093, RPM_INT32_TYPE, 8),  # PAYLOADDIGESTALGO: SHA-256
    ]
    if postin_script:
        main_entries.append((1024, RPM_STRING_TYPE, postin_script))
        main_entries.append((1086, RPM_STRING_TYPE, "/bin/sh"))

    # Add RPMTAG_HEADERIMMUTABLE (63)
    # Count of entries including tag 63:
    n_idx = len(main_entries) + 1
    trailer_offset = -(n_idx * 16)
    temp_hdr = encode_header(main_entries + [(63, RPM_BIN_TYPE, b"\x00" * 16)])
    # In RPM, HEADERIMMUTABLE stores (tag=63, type=7, offset=-(n_idx*16), count=16) at the end of data store
    # Wait: the offset inside the BIN value points relative to the end of the header's data section,
    # specifically -(n_idx * 16).
    imm_val = struct.pack(">IIiI", 63, 7, trailer_offset, 16)
    main_hdr = encode_header(main_entries + [(63, RPM_BIN_TYPE, imm_val)])
    # Move tag 63 index entry to first position? No, tag 63 is tag 63 so sorted ascending puts it first!
    assert len(main_hdr) == len(temp_hdr)

    header_sha256 = hashlib.sha256(main_hdr).hexdigest()
    header_sha1 = hashlib.sha1(main_hdr).hexdigest()
    md5_digest = hashlib.md5(main_hdr + payload_gz).digest()

    sig_entries = [
        (269, RPM_STRING_TYPE, header_sha1),
        (273, RPM_STRING_TYPE, header_sha256),
        (1000, RPM_INT32_TYPE, len(main_hdr) + len(payload_gz)),
        (1004, RPM_BIN_TYPE, md5_digest),
        (1007, RPM_INT32_TYPE, raw_cpio_size),
    ]
    n_sig = len(sig_entries) + 1
    sig_imm = struct.pack(">IIiI", 62, 7, -(n_sig * 16), 16)
    sig_hdr = encode_header(sig_entries + [(62, RPM_BIN_TYPE, sig_imm)])
    sig_pad = b"\x00" * (align_up(len(sig_hdr), 8) - len(sig_hdr))

    nevra = f"{args.name}-{args.version}-{args.release}".encode("utf-8")[:65]
    nevra = nevra + b"\x00" * (66 - len(nevra))
    lead = struct.pack(">4sBBHH", RPM_LEAD_MAGIC, 3, 0, 0, 1) + nevra + struct.pack(">HH16s", 1, 5, b"\x00" * 16)
    assert len(lead) == 96

    os.makedirs(os.path.dirname(os.path.abspath(args.out)), exist_ok=True)
    with open(args.out, "wb") as out_f:
        out_f.write(lead)
        out_f.write(sig_hdr)
        out_f.write(sig_pad)
        out_f.write(main_hdr)
        out_f.write(payload_gz)

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
