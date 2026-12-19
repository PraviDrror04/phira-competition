#!/usr/bin/env python3
"""Replace the native library in the existing, version-matched competition APK."""
import argparse
import hashlib
import pathlib
import zipfile

ABI = "arm64-v8a"
LIB = f"lib/{ABI}/libphira.so"
BASE_SHA256 = "07017092939df23a2a88af71788cd5c01106eea4394e82d1665df12eb9c465c7"


def digest(path):
    with open(path, "rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def is_signature(name):
    directory, _, leaf = name.upper().rpartition("/")
    return directory == "META-INF" and (
        leaf == "MANIFEST.MF"
        or leaf.startswith("SIG-")
        or leaf.endswith((".SF", ".RSA", ".DSA", ".EC"))
    )


def replace(base, library, output):
    if digest(base) != BASE_SHA256:
        raise ValueError("APK template SHA-256 mismatch")
    if len({base.resolve(), library.resolve(), output.resolve()}) != 3:
        raise ValueError("Input and output paths must differ")
    with open(library, "rb") as f:
        header = f.read(20)
    if len(header) != 20 or header[:6] != b"\x7fELF\x02\x01" or int.from_bytes(header[18:20], "little") != 183:
        raise ValueError("Expected a 64-bit little-endian AArch64 ELF library")

    with zipfile.ZipFile(base) as source, zipfile.ZipFile(output, "w", allowZip64=False) as target:
        names = source.namelist()
        if names.count(LIB) != 1 or "AndroidManifest.xml" not in names:
            raise ValueError("Template has missing or duplicate required entries")
        for item in source.infolist():
            name = item.filename
            if is_signature(name):
                continue
            parts = name.split("/")
            if len(parts) >= 3 and parts[0] == "lib" and parts[1] != ABI:
                continue
            # Android requires uncompressed native libraries for direct loading.
            item.extra = b""
            if name == LIB:
                target.writestr(item, library.read_bytes(), compress_type=zipfile.ZIP_STORED)
            elif not item.is_dir():
                target.writestr(item, source.read(item), compress_type=item.compress_type)
            else:
                target.writestr(item, b"")
    with zipfile.ZipFile(output) as result:
        if result.testzip() is not None or hashlib.sha256(result.read(LIB)).hexdigest() != digest(library):
            raise ValueError("APK integrity check failed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("base", type=pathlib.Path)
    parser.add_argument("library", type=pathlib.Path)
    parser.add_argument("output", type=pathlib.Path)
    args = parser.parse_args()
    replace(args.base, args.library, args.output)
