"""Check that THIRD-PARTY-NOTICES.txt has what the licenses of the crates in ShareR ask for.

Run it in the root of the repository. It looks at each crate that is compiled into ShareR on some
system. The notices need the copyright lines of its license files. If they have none and there is no
choice but the MIT License, the notices need its authors. A crate also needs an entry if it is not
available under a license that the notices cover for all crates together, or if a file of it has a
license of its own that asks for a notice.
"""

import json
import re
import subprocess
import sys
from pathlib import Path

NOTICES = Path("THIRD-PARTY-NOTICES.txt")

TARGETS = [
    "x86_64-unknown-linux-gnu",
    "x86_64-pc-windows-msvc",
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
]

# The notices have the texts of the first two. The others ask for nothing beside a program.
COVERED = {
    "MIT",
    "Apache-2.0",
    "0BSD",
    "BSL-1.0",
    "CC0-1.0",
    "MIT-0",
    "Unlicense",
    "Zlib",
}

# What files say that came from elsewhere, under a license that asks for a notice.
FOREIGN = re.compile(
    rb"BSD-style license|Redistribution and use in source and binary forms", re.IGNORECASE
)

SOURCES = {".rs", ".c", ".cc", ".cpp", ".h", ".m", ".asm", ".S", ".hlsl"}

# Crates with such files that need no entry in a list of crates.
CHECKED = {
    "freetype-sys": "the checksums are compiled only to debug FreeType",
    "libsqlite3-sys": "SQLCipher is not compiled",
    "ultrahdr-sys": "section 5 names what it contains",
}

# Folders of crates whose files are not compiled.
UNUSED_FOLDERS = {"tests", "examples", "benches", "fonts", "html5lib-tests", "xml5lib-tests"}

LICENSE_FILE = re.compile(r"LICEN[CS]E|COPYING|COPYRIGHT|NOTICE", re.IGNORECASE)

# A line that names a holder, unlike the terms and their templates. Lines of the terms can begin with
# "COPYRIGHT HOLDERS" or "(c) You must", so "COPYRIGHT" needs a sign or a year after it, and "(c)"
# alone needs a year. More holders can follow the line, each on a line that begins with a year.
COPYRIGHT = re.compile(
    r"^[ \t/*#]*("
    r"(?:(?i:copyright)[ \t]*(?:(?:\([Cc]\)|©)(?![ \t]*<)|\[?\d)"
    r"|Copyright[ \t]+[A-Z]"
    r"|\([Cc]\)[ \t]*\d"
    r"|©[ \t]*\w)"
    r".*[^\W\d].*(?:\n +\d{4}.*)*)",
    re.MULTILINE,
)

# Such lines about something that ShareR does not contain, by the crate that has them.
UNUSED_LINES = {
    "crossbeam-channel": {
        "Copyright (c) 2009 The Go Authors. All rights reserved.": "its tests",
    },
    "libsqlite3-sys": {
        "Copyright (c) 2008-2020 Zetetic LLC": "SQLCipher is not compiled",
    },
    "ring": {
        "Copyright (c) 2009 The Go Authors. All rights reserved.": "tests of BoringSSL",
        "Copyright 2015 The Chromium Authors. All rights reserved.": "build scripts of BoringSSL",
    },
    "self_cell": {
        "Copyright (C) 1989, 1991 Free Software Foundation, Inc.,": "the GPL, which is a choice",
    },
    "wayland-protocols-plasma": {
        "Copyright (C) 1991, 1999 Free Software Foundation, Inc.": "the text of the LGPL itself",
    },
}


def is_covered(expression, licenses):
    """Whether an SPDX expression leaves a choice among these licenses."""
    tokens = re.findall(r"[()/]|[A-Za-z0-9.+-]+", expression)

    def alternatives():
        covered = requirements()

        while tokens and tokens[0] in ("OR", "/"):
            tokens.pop(0)
            covered = requirements() or covered

        return covered

    def requirements():
        covered = license_or_group()

        while tokens and tokens[0] == "AND":
            tokens.pop(0)
            covered = license_or_group() and covered

        return covered

    def license_or_group():
        token = tokens.pop(0)

        if token == "(":
            covered = alternatives()
            tokens.pop(0)

            return covered

        # An exception only takes conditions away.
        if tokens and tokens[0] == "WITH":
            del tokens[:2]

        return token in licenses

    return bool(tokens) and alternatives()


def compiled_crates():
    """Give name, version and license of everything that ShareR contains somewhere.

    The headless build has no crate that the desktop build does not have.
    """
    command = ["cargo", "tree", "--locked", "--features", "desktop"]
    command += [f"--target={target}" for target in TARGETS]
    command += ["--edges", "normal,no-proc-macro", "--prefix", "none", "--format", "{p}|{l}"]
    tree = subprocess.run(command, check=True, stdout=subprocess.PIPE, text=True).stdout

    for line in tree.splitlines():
        package, separator, expression = line.partition("|")

        if separator and not package.startswith("sharer "):
            name, version = package.split()[:2]

            yield name, version.removeprefix("v"), expression.removesuffix("(*)").strip()


def packages():
    """Give what Cargo knows about every crate of a desktop build by its name and version."""
    command = ["cargo", "metadata", "--locked", "--features", "desktop"]
    command += ["--format-version", "1"]
    metadata = subprocess.run(command, check=True, stdout=subprocess.PIPE).stdout

    return {
        (package["name"], package["version"]): package
        for package in json.loads(metadata)["packages"]
    }


def used_files(package):
    """Give each file of a crate that can be a part of ShareR or speak for one."""
    folder = Path(package["manifest_path"]).parent

    for path in sorted(folder.rglob("*")):
        if path.is_file() and not UNUSED_FOLDERS.intersection(path.relative_to(folder).parts):
            yield path


def foreign_file(package):
    """Find a file that is not under the license that the crate states."""
    for path in used_files(package):
        if path.suffix in SOURCES and FOREIGN.search(path.read_bytes()):
            return path

    return None


def copyright_lines(package):
    """Read the copyright lines in the license files of a crate."""
    lines = set()

    for path in used_files(package):
        if LICENSE_FILE.match(path.name) and path.suffix not in SOURCES:
            text = path.read_text(encoding="utf-8", errors="replace")
            lines.update(" ".join(line.split()) for line in COPYRIGHT.findall(text))

    return lines - UNUSED_LINES.get(package["name"], {}).keys()


def authors(package):
    """Name who published a crate, in a line that takes the place of a copyright line."""
    names = [author.partition("<")[0].strip() for author in package["authors"]]

    return f"{package['name']}: {', '.join(names) or package['repository']}"


def named_crates(notices):
    """Read the lists that begin with "Crates:" and hold nothing but names."""
    lists = re.findall(r"^Crates: ([\w, \n-]+?)\n\n", notices, re.MULTILINE)

    return {name for names in lists for name in re.split(r",\s*", names)}


def listed_lines(notices):
    """Read the list in section 8."""
    sections = notices.split("-" * 80 + "\n")
    section = sections[sections.index("8. ALL OTHER COPYRIGHT LINES\n") + 1]

    return re.findall(r"^    (.+)$", section, re.MULTILINE)


def main():
    notices = NOTICES.read_text(encoding="utf-8")
    present = {" ".join(line.split()) for line in notices.splitlines()}
    listed = listed_lines(notices)
    named = named_crates(notices)
    locked = set(re.findall(r'^name = "(.+)"$', Path("Cargo.lock").read_text(), re.MULTILINE))
    known = packages()
    needed = {}
    faults = []

    for name, version, expression in sorted(set(compiled_crates())):
        package = known[name, version]
        lines = copyright_lines(package)

        if not lines and name not in named and not is_covered(expression, COVERED - {"MIT"}):
            lines = {authors(package)}

        needed.update(dict.fromkeys(lines, name))

        if name in named:
            continue

        if not is_covered(expression, COVERED):
            faults.append(
                f"{NOTICES} does not name {name}, which is under {expression or 'no license'}"
            )
        # Where the license leaves a choice, the files repeat the part that nobody has to choose.
        elif name not in CHECKED and "BSD" not in expression:
            path = foreign_file(package)

            if path:
                faults.append(f"{NOTICES} does not name {name}, which has another license in {path}")

    faults += [
        f"{NOTICES} names {name}, which is not in Cargo.lock" for name in sorted(named - locked)
    ]
    faults += [
        f"{NOTICES} lacks this line for {needed[line]}: {line}"
        for line in sorted(needed.keys() - present)
    ]
    faults += [
        f"{NOTICES} has a line in section 8 that no crate has: {line}"
        for line in sorted(set(listed) - needed.keys())
    ]

    if listed != sorted(set(listed)):
        faults.append(f"{NOTICES} has a list in section 8 that is not sorted or repeats a line")

    if faults:
        sys.exit("\n".join(faults))


if __name__ == "__main__":
    main()
