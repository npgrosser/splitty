#!/usr/bin/env python3
"""The checks before a merge, as far as a change can reach.

    scripts/check.py              check what differs from main
    scripts/check.py --full       check everything, as CI does
    scripts/check.py --plan       only say what would run
    scripts/check.py run CMD...   run one command with the same environment

Heavy runs on one machine share a few slots, whichever checkout they start
from: more at once make each other slow and let tests run out of time.
"""

import argparse
import fcntl
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parent.parent
CACHE = Path(os.environ.get("XDG_CACHE_HOME") or Path.home() / ".cache")
SLOTS = 2
VIEW_TESTS = "splitty-gpui/ui-test-support"

# The client side and the architecture check: a change here is checked with the crates that depend on it.
# A change to any other crate reaches the service, and everything is checked.
ARCHITECTURE = "splitty-architecture"
CLIENT_CRATES = {ARCHITECTURE, "splitty-client-core", "splitty-gpui", "splitty-mobile",
                 "splitty-voice"}

# Files outside the crates that tests of these crates read.
READ_BY = {
    "docs/keyboard.md": "splitty-client-core",
    "docs/native-operations.json": "splitty-server",
    "docs/native-transport-v1.json": "splitty-transport",
    "testdata/": "splitty-client-core",
    "architecture/check/": ARCHITECTURE,
    "scripts/bootstrap-libghostty-vt.py": "splitty-gpui",
}
# Files that no Rust test reads, apart from the architecture check.
WITHOUT_TESTS = ("docs/", "openspec/", "roadmap/", "architecture/", "packaging/", "scripts/",
                 ".github/", ".agents/", ".claude/")


def output(*command):
    return subprocess.run(command, cwd=ROOT, check=True, stdout=subprocess.PIPE, text=True).stdout


def changed_files(base):
    """Commits since the base, uncommitted changes and new files; a move counts at both ends."""
    since = output("git", "merge-base", base, "HEAD").strip()
    listed = output("git", "diff", "--name-only", "--no-renames", "-z", since)
    listed += output("git", "ls-files", "--others", "--exclude-standard", "-z")
    return sorted({name for name in listed.split("\0") if name})


def dependents(crates):
    """The crates and every workspace member that depends on them, in any way."""
    packages = json.loads(output("cargo", "metadata", "--no-deps", "--format-version", "1"))["packages"]
    reached = set(crates)
    while True:
        more = {p["name"] for p in packages if reached & {d["name"] for d in p["dependencies"]}}
        if more <= reached:
            return reached
        reached |= more


def scope(files):
    """The crates to check, or None for everything, and the reason."""
    crates = set()
    for name in files:
        reader = next((crate for path, crate in READ_BY.items() if name.startswith(path)), None)
        if name.endswith("/Cargo.toml"):
            # Cargo joins the features of a shared dependency over all crates.
            return None, f"{name} can change the dependencies of every crate"
        if name.startswith("crates/"):
            reader = name.split("/")[1]
        if reader:
            if reader not in CLIENT_CRATES:
                return None, f"{name} reaches {reader}"
            crates.add(reader)
        elif not (name.startswith(WITHOUT_TESTS) or ("/" not in name and name.endswith(".md"))):
            return None, f"{name} can reach every crate"
    return dependents(crates), f"{len(files)} changed files"


def steps(crates):
    """Name and command of each check, the quick ones first."""
    yield "format", ["cargo", "fmt", "--all", "--check"]
    yield "specs", ["openspec", "validate", "--specs"]
    yield "architecture tools", ["pnpm", "install", "--frozen-lockfile", "--dir", "architecture"]
    if crates is None:
        chosen = ["--workspace"]
    else:
        chosen = [part for crate in sorted(crates) for part in ("-p", crate)]
    if chosen:
        yield "clippy", ["cargo", "clippy", *chosen, "--all-targets", "--", "-D", "warnings"]
    if crates is not None:
        # It reads the sources of every crate, the model and the specs' folders.
        chosen += [] if ARCHITECTURE in crates else ["-p", ARCHITECTURE]
    # One run with the view tests, in place of one without them and one with them.
    views = ["--features", VIEW_TESTS] if crates is None or "splitty-gpui" in crates else []
    yield "tests", ["cargo", "test", *chosen, *views, "--no-fail-fast"]
    if views and sys.platform == "darwin":
        # The view tests replace the web engine, so its own test needs a build without them.
        yield "web engine", ["cargo", "test", "-p", "splitty-gpui", "--test", "web_view"]


def version(text):
    found = re.search(r"(\d+)\.(\d+)", text)
    return tuple(map(int, found.groups())) if found else (0, 0)


def environment(native):
    """What the build needs and a shell may lack. What is already set stays.

    `native`: with the pinned terminal library, which is built where it is missing.
    """
    env = dict(os.environ)
    manifest = (ROOT / "crates/splitty-gpui/Cargo.toml").read_text()
    needed = version(re.search(r'^rust-version = "(.*)"', manifest, re.M)[1])
    if "RUSTUP_TOOLCHAIN" not in env and version(output("rustc", "--version")) < needed:
        names = output("rustup", "toolchain", "list").split() if shutil.which("rustup") else []
        newest = max((n for n in names if n[0].isdigit()), key=version, default="")
        if version(newest) < needed:
            sys.exit("Rust {}.{} or later is needed: rustup update stable".format(*needed))
        env["RUSTUP_TOOLCHAIN"] = newest
    if native and "GHOSTTY_VT_DIR" not in env:
        env["GHOSTTY_VT_DIR"] = output(sys.executable, "scripts/bootstrap-libghostty-vt.py").strip()
    # Libraries unpacked without root, as docs/gpui-spike.md describes.
    unpacked = CACHE / "splitty-gpui-deps/prefix/usr"
    libraries = unpacked / "lib/x86_64-linux-gnu"
    if libraries.is_dir():
        for name, path in (("PKG_CONFIG_PATH", libraries / "pkgconfig"), ("CPATH", unpacked / "include"),
                           ("LIBRARY_PATH", libraries), ("LD_LIBRARY_PATH", libraries)):
            env[name] = os.pathsep.join(filter(None, [str(path), env.get(name)]))
    share = str(max(1, (os.cpu_count() or 1) // SLOTS))
    env.setdefault("CARGO_BUILD_JOBS", share)
    env.setdefault("RUST_TEST_THREADS", share)
    return env


def slot():
    """Wait for a free slot. It is held until the returned file is closed."""
    # Not below XDG_CACHE_HOME: a run with a cache of its own shares the processors too.
    folder = Path.home() / ".cache/splitty/check-slots"
    folder.mkdir(parents=True, exist_ok=True)
    files = [open(folder / str(number), "w") for number in range(SLOTS)]
    waited = False
    while True:
        for file in files:
            try:
                fcntl.flock(file, fcntl.LOCK_EX | fcntl.LOCK_NB)
                return file
            except BlockingIOError:
                pass
        if not waited:
            print(f"{SLOTS} heavy runs are going on, waiting for one to end", flush=True)
            waited = True
        time.sleep(1)


def main():
    if sys.argv[1:2] == ["run"]:
        if not sys.argv[2:]:
            sys.exit("run needs a command")
        with slot():
            env = environment(native=True)
            sys.exit(subprocess.run(sys.argv[2:], env=env).returncode)
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--full", action="store_true", help="check everything")
    parser.add_argument("--plan", action="store_true", help="only say what would run")
    parser.add_argument("--base", default="main", help="what the change is compared with (default: main)")
    args = parser.parse_args()

    crates, reason = (None, "asked for") if args.full else scope(changed_files(args.base))
    print(f"Scope: {'everything' if crates is None else ', '.join(sorted(crates)) or 'no crate'} ({reason})")
    plan = list(steps(crates))
    if args.plan:
        for _, command in plan:
            print("  " + " ".join(command))
        return
    failed = []
    with slot():
        # Every crate here but the architecture check is built with the desktop app.
        env = environment(native=crates is None or bool(crates - {ARCHITECTURE}))
        for name, command in plan:
            print(f"\n== {name}: {' '.join(command)}", flush=True)
            began = time.monotonic()
            try:
                code = subprocess.run(command, cwd=ROOT, env=env).returncode
            except FileNotFoundError:
                print(f"{command[0]} is not installed")
                code = 127
            print(f"== {name} {'passed' if code == 0 else 'FAILED'} in {time.monotonic() - began:.0f} s", flush=True)
            if code:
                failed.append(name)
    if failed:
        sys.exit("\nFailed: " + ", ".join(failed))
    print("\nEvery check passed.")


if __name__ == "__main__":
    main()
