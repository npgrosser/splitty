#!/usr/bin/env python3
"""Exercise the private helper in disposable homes on Linux and through wsl.exe."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess as sp
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[2]
BIN = ROOT / "target/debug"
HELPER = BIN / "examples/handoff"


def environment(home):
    return dict(HOME=str(home), PATH=f"{BIN}:/usr/bin:/bin", SHELL="/bin/bash",
                SPLITTY_CONFIG_DIR=str(home / "config"), LANG="C.UTF-8")


def launcher(home):
    # This transient relay represents the desktop pipe. Its only child runs
    # without any inherited output handles that could pin wsl.exe open.
    env = environment(home)
    with (home / "helper.log").open("xb") as log:
        proc = sp.Popen([HELPER], cwd=home, env=env, stdin=sp.PIPE,
                        stdout=log, stderr=log, start_new_session=True)
    (home / "launcher.pid").write_text(str(os.getpid()))
    with proc.stdin:
        for line in sys.stdin.buffer:
            proc.stdin.write(line)
            proc.stdin.flush()


def wait(condition, description, seconds=8):
    deadline = time.monotonic() + seconds
    while not condition():
        if time.monotonic() > deadline:
            raise TimeoutError(description)
        time.sleep(0.01)


def running(pid):
    try:
        return Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()[0] != "Z"
    except FileNotFoundError:
        return False


def prepare(home):
    (home / "splitty").symlink_to(BIN / "splitty")
    (home / "config").mkdir(mode=0o700)
    for name in ("feed", "idle", "temp"):
        command = f'echo $$ > "$HOME/{name}.pid"\n'
        if name == "idle":
            command = "stty raw -echo\n" + command
        if name == "feed":
            command += """
echo "$SPLITTY_SOCK" > "$HOME/socket.before"
printf '\\033[2J\\033[H'
i=0
while [ "$i" -lt 1500 ]; do
    i=$((i + 1))
    printf 'ROW%06d!\\n' "$i"
    if [ "$i" = 4 ]; then touch "$HOME/producing"; fi
    if [ -e "$HOME/away" ] && [ ! -e "$HOME/burst" ]; then
        end=$((i + 100))
        while [ "$i" -lt "$end" ]; do
            i=$((i + 1))
            printf 'ROW%06d!\\n' "$i"
        done
        echo "$end" > "$HOME/burst"
    fi
    if [ -e "$HOME/reconnect" ] && [ ! -e "$HOME/cli.done" ]; then
        echo "$SPLITTY_SOCK" > "$HOME/socket.after"
        "$HOME/splitty" list-screens --json > "$HOME/screens" && echo ok > "$HOME/cli.done"
    fi
    sleep 0.02
done
"""
        else:
            command += "exec sleep 45\n"
        (home / f"{name}.sh").write_text(command)


def check_output(home):
    rows = []
    for phase in ("before", "after"):
        for part in ("vt", "live"):
            data = (home / f"{phase}.{part}").read_bytes()
            # VT snapshots may put cursor positioning between printed rows.
            numbers = list(map(int, re.findall(rb"ROW(\d{6})!", data)))
            assert numbers, (phase, part, data[:300])
            assert numbers == list(range(numbers[0], numbers[-1] + 1)), numbers
            rows.append(numbers)
    first, live, second, more = rows
    assert first[-1] + 1 == live[0] and second[-1] + 1 == more[0], rows
    assert second[0] <= live[-1] + 1, rows
    assert second[-1] >= int((home / "burst").read_text()) >= live[-1] + 100, rows
    assert int((home / "after.revision").read_text()) > int((home / "before.revision").read_text())
    return more[-1]


def windows_command(home, crash):
    # Use a Windows handle to terminate our own wsl.exe, not its Linux
    # interop proxy. Send EOF separately for a clean desktop shutdown.
    args = sp.list2cmdline(["--distribution", os.environ["WSL_DISTRO_NAME"],
                            "--exec", "/usr/bin/python3", str(Path(__file__).resolve()),
                            "--launcher", str(home)]).replace("'", "''")
    script = r"""
$ErrorActionPreference = 'Stop'
$start = New-Object System.Diagnostics.ProcessStartInfo
$start.FileName = 'wsl.exe'
$start.Arguments = 'ARGS'
$start.UseShellExecute = $false
$start.CreateNoWindow = $true
$start.RedirectStandardInput = $true
$p = [System.Diagnostics.Process]::Start($start)
try {
    while ($null -ne ($line = [Console]::ReadLine())) {
        $p.StandardInput.Write($line + [char]10)
        $p.StandardInput.Flush()
    }
    ACTION
    if (-not $p.WaitForExit(4000)) { throw 'WSL launcher did not exit' }
    Write-Output ("wsl.exe pid=" + $p.Id + " exit=" + $p.ExitCode)
} finally {
    if (-not $p.HasExited) { $p.Kill() }
    $p.Dispose()
}
"""
    action = "$p.Kill()" if crash else "$p.StandardInput.Close()"
    return ["powershell.exe", "-NoProfile", "-NonInteractive", "-Command",
            script.replace("ACTION", action).replace("ARGS", args)]


def exercise(home, windows, keep, crash):
    prepare(home)
    if windows:
        cmd = windows_command(home, crash)
    else:
        cmd = [sys.executable, __file__, "--launcher", str(home)]
    started = time.monotonic()
    proc = sp.Popen(cmd, stdin=sp.PIPE, stdout=sp.PIPE, stderr=sp.PIPE)
    try:
        def present(name):
            wait(lambda: (home / name).exists() and (home / name).stat().st_size, name)
        present("ready")
        pids = {p.stem: int(p.read_text()) for p in home.glob("*.pid")}
        assert all(running(pids[n]) for n in ("feed", "temp", "idle", "helper", "launcher"))
        if keep:
            proc.stdin.write(b"keep work\n")
            proc.stdin.flush()
            present("accepted")
        stop = time.monotonic()
        if crash and not windows:
            proc.kill()
        stdout, stderr = proc.communicate(timeout=6)
        assert proc.returncode == (-9 if crash and not windows else 0), (stdout, stderr)
        wait(lambda: not running(pids["launcher"]), "launcher exit", 3)
        wait(lambda: not running(pids["temp"]), "local terminal exit", 3)
        elapsed = time.monotonic() - stop
        assert elapsed < 3, elapsed
        count = 0
        if keep:
            present("retained")
            assert all(running(pids[n]) for n in ("feed", "idle", "helper"))
            (home / "away").touch()
            present("burst")
            (home / "reconnect").touch()
            present("observed")
            present("cli.done")
            assert (home / "socket.before").read_bytes() == (home / "socket.after").read_bytes()
            assert (home / "socket.before").read_text().strip().startswith(str(home))
            screens = json.loads((home / "screens").read_text())
            assert [(s["id"], s["paneCount"]) for s in screens] == [("work", 2)], screens
            assert len({(home / k).read_text() for k in ("ready", "accepted", "retained", "observed")}) == 1
            count = check_output(home)
            env = environment(home)
            env["SPLITTY_SOCK"] = (home / "socket.after").read_text().strip()
            sp.run([BIN / "splitty", "close-screen", "--screen", "work"],
                   env=env, cwd=home, stdout=sp.PIPE, check=True, timeout=4)
        present("closed")
        wait(lambda: not any(map(running, pids.values())), "helper and terminal cleanup", 3)
        assert not list((home / "config").rglob("*.sock"))
        print(f"{'WSL' if windows else 'Linux'} {keep=} {crash=} "
              f"local_exit={elapsed:.3f}s last_row={count} total={time.monotonic()-started:.2f}s "
              f"{stdout.decode().strip()}", flush=True)
    finally:
        if proc.poll() is None:
            proc.stdin.close()
            try:
                proc.wait(timeout=5)
            except sp.TimeoutExpired:
                proc.kill()
                proc.wait()
        if not (home / "closed").exists():
            (home / "abort").touch()
            helper = home / "helper.pid"
            if helper.exists():
                wait(lambda: not running(int(helper.read_text())), "failure cleanup", 35)


def main():
    if not __debug__:
        sys.exit("Run this probe with Python assertions enabled.")
    parser = argparse.ArgumentParser()
    parser.add_argument("--launcher", type=Path)
    parser.add_argument("--windows", action="store_true")
    parser.add_argument("--benchmark", action="store_true")
    args = parser.parse_args()
    if args.benchmark:
        from statistics import median
        samples = []
        for _ in range(11):
            with tempfile.TemporaryDirectory(prefix="handoff-", dir=Path.home()) as name:
                home = Path(name)
                prepare(home)
                pair = sp.check_output([HELPER, "--benchmark"], cwd=home, env=environment(home), timeout=10)
                samples.append(tuple(map(int, pair.split())))
        print("median to first native connection in microseconds (10 runs after warmup)")
        print("embedded, owner:", [median(col) for col in zip(*samples[1:])])
        return
    if args.launcher:
        launcher(args.launcher)
        return
    for keep, crash in [(True, False), (False, True), (True, True), (False, False)]:
        with tempfile.TemporaryDirectory(prefix="handoff-", dir=Path.home()) as name:
            home = Path(name)
            try:
                exercise(home, args.windows, keep, crash)
            except Exception:
                for p in home.glob("*.log"):
                    print(p.read_text()[-1500:], file=sys.stderr)
                print([p.name for p in home.iterdir()], file=sys.stderr)
                raise


if __name__ == "__main__":
    main()
