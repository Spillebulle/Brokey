#!/usr/bin/env python3
"""Fails when a Windows program needs the Visual C++ runtime.

    python packaging/windows/check-runtime.py target/release/brokey.exe ...

A fresh Windows has no vcruntime140.dll, and nothing Brokey ships brings one, so
a program that asks for it does not start there at all: the setup program first,
which is the one everybody starts with. `.cargo/config.toml` and the workflows
link the runtime in (`+crt-static`), and a RUSTFLAGS in the environment switches
the first of those off without a word, so the finished file is what is asked.

The list is read from the program's own import table, and from the one of the
DLLs it loads later. No tool is needed but Python.
"""
import re
import struct
import sys

# The runtime's parts, whatever their number: vcruntime140_1, msvcp140_atomic_wait.
# The number matters: msvcrt.dll and msvcp_win.dll are Windows' own.
RUNTIME = re.compile(r"(vcruntime|msvcp|msvcr|concrt|vcomp|vccorlib)\d", re.IGNORECASE)


def imports(data):
    """The DLL names in a PE file's import and delay-import tables."""
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    if data[:2] != b"MZ" or data[pe : pe + 4] != b"PE\0\0":
        raise ValueError("not a Windows program")
    sections, optional_size = struct.unpack_from("<H12xH", data, pe + 6)
    optional = pe + 24
    magic = struct.unpack_from("<H", data, optional)[0]
    if magic not in (0x10B, 0x20B):
        raise ValueError("neither a 32-bit nor a 64-bit program")
    directories = optional + (112 if magic == 0x20B else 96)
    table = [struct.unpack_from("<8xIIII", data, optional + optional_size + 40 * i) for i in range(sections)]

    def at(rva):
        for size, start, raw_size, raw in table:
            if start <= rva < start + max(size, raw_size):
                return raw + rva - start
        raise ValueError("an address outside every section")

    def name(rva):
        start = at(rva)
        return data[start : data.index(b"\0", start)].decode("ascii")

    found = []
    # Directory 1 is the imports, 13 the DLLs loaded on first use: the size of
    # one entry, and where in it the name's address is.
    for directory, entry, where in ((1, 20, 12), (13, 32, 4)):
        rva = struct.unpack_from("<I", data, directories + 8 * directory)[0]
        if not rva:
            continue
        here = at(rva)
        while (found_at := struct.unpack_from("<I", data, here + where)[0]) != 0:
            found.append(name(found_at))
            here += entry
    return found


def main(paths):
    if not paths:
        sys.exit("usage: check-runtime.py <program.exe> ...")
    bad = False
    for path in paths:
        with open(path, "rb") as f:
            names = imports(f.read())
        if not names:
            sys.exit(f"{path}: no imports at all, so this check read it wrongly.")
        needs = sorted({n for n in names if RUNTIME.match(n)})
        if needs:
            bad = True
            print(f"{path}: needs {', '.join(needs)}, which a fresh Windows does not have. "
                  "Build with -C target-feature=+crt-static; a RUSTFLAGS in the environment "
                  "replaces the one in .cargo/config.toml.", file=sys.stderr)
        else:
            print(f"  ok  {path}: {len(names)} DLLs, none of the Visual C++ runtime")
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main(sys.argv[1:])
