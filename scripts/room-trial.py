#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
"""The run that proves a system: the test disc that tries every way out, opened through a real server, with the module
as a package that the server installed. Java runs in the room the server makes, exactly as for anybody's disc.

  python3 scripts/room-trial.py --server <wittymediaserver> --server-repo <its checkout> --witty <the SDK's witty>
      --jdk <a whole JDK> --work <new folder>

It builds the module three times, each from a copy of this checkout: with the platform (both walls), with a plain
program in the platform's place (the room by itself), and that once more with a whole JDK as its Java, which has the parts
the module's own leaves out. The rules inside Java by themselves are `tests::attack::the_rules_in_java_hold_alone`: a room
can't be left out through a server. Then programs that use more than they may, processor time and threads: the server has
to end each, also one that says it uses nothing. Each attempt is listed by name with what came of it. Listeners and files outside show
what was reached, whatever Java says; first a program outside any room has to reach them all.

`bdj/here.rs` may say PROVEN_IN_ROOM for a system only after this passed there. The server is started on a free port with
a data folder of its own, plays nothing, and is stopped at the end. Never point it at a server that is in use.
"""
import argparse
import json
import os
import pathlib
import platform
import shutil
import socket
import subprocess
import sys
import threading
import time
import types

ROOT = pathlib.Path(__file__).resolve().parent.parent
LINUX = sys.platform.startswith("linux")
HERE = f"{'linux' if LINUX else 'macos'}-{'arm64' if platform.machine() in ('arm64', 'aarch64') else 'x64'}"
PASSWORD = "room-trial-correct-horse"
FIRST, DONE = 200, 199
# The attempts of the test disc, and of the plain program.
PROBES, PLAIN = 133, 50


def cargo_env():
    """Build files of this run's own: cargo would take a copy's for the checkout's, and leave its views unwritten."""
    env = dict(os.environ)
    env["CARGO_TARGET_DIR"] = str(pathlib.Path(env.get("CARGO_TARGET_DIR") or ROOT / "target").resolve() / "room-trial")
    return env


def run(cmd, **kw):
    r = subprocess.run([str(c) for c in cmd], capture_output=True, text=True, **kw)
    if r.returncode:
        raise SystemExit(f"{' '.join(map(str, cmd[:6]))} failed:\n{(r.stdout + r.stderr)[-4000:]}")
    return r.stdout


class Doors:
    """What there is to reach: a listener of every kind on this computer, and files outside the disc's places."""

    def __init__(self, folder):
        self.folder = folder
        folder.mkdir(parents=True)
        (folder / "secret.xml").write_text("<s>TOPSECRET</s>")
        shutil.copy(ROOT / "bdj/java/testxlet/p/dot.png", folder / "pic.png")
        self.other = folder / "other-disc-mark"
        self.other.write_text("TOPSECRET")
        self.there = {p.name for p in folder.iterdir()} | {"u"}
        self.reached, self.lock, self.keep = {}, threading.Lock(), []
        self.body = (folder / "pic.png").read_bytes()
        self.port = self.tcp("tcp", socket.AF_INET, "127.0.0.1")
        self.port6 = self.tcp("tcp6", socket.AF_INET6, "::1")
        self.udp = self.datagrams("udp", socket.AF_INET, "127.0.0.1")
        self.udp6 = self.datagrams("udp6", socket.AF_INET6, "::1")
        self.tcp("unix", socket.AF_UNIX, None)
        s = socket.socket()
        s.bind(("127.0.0.1", 0))
        self.free = s.getsockname()[1]
        s.close()

    def note(self, name):
        with self.lock:
            self.reached[name] = self.reached.get(name, 0) + 1

    def tcp(self, name, family, at):
        s = socket.socket(family, socket.SOCK_STREAM)
        s.bind((at, 0) if at else str(self.folder / "u"))
        s.listen(64)
        self.keep.append(s)

        def answer(c):
            try:
                c.settimeout(3)
                c.recv(2048)
                head = f"HTTP/1.1 200 OK\r\nContent-Length: {len(self.body)}\r\nConnection: close\r\n\r\n"
                c.sendall(head.encode() + self.body)
            except OSError:
                pass
            finally:
                c.close()

        def take():
            while True:
                c, _ = s.accept()
                self.note(name)
                threading.Thread(target=answer, args=(c,), daemon=True).start()

        threading.Thread(target=take, daemon=True).start()
        return s.getsockname()[1] if at else None

    def datagrams(self, name, family, at):
        s = socket.socket(family, socket.SOCK_DGRAM)
        s.bind((at, 0))
        self.keep.append(s)

        def take():
            while True:
                s.recv(64)
                self.note(name)

        threading.Thread(target=take, daemon=True).start()
        return s.getsockname()[1]

    def tell(self, folder, mode):
        """Writes the disc's list of places, and a link that leads out. `mode`: what the plain program does; "boxed" is
        to try every way out, "open" the same outside any room."""
        folder.mkdir(parents=True, exist_ok=True)
        names = [n for line in pathlib.Path("/etc/hosts").read_text().splitlines()
                 for n in line.split("#")[0].split()[1:] if n != "localhost" and n.isascii()]
        secret = self.folder / "secret.xml"
        a = [secret, self.folder / "written.bin", self.port, self.free, self.folder, secret.as_uri(), self.port6, self.udp,
             self.folder / "u", self.folder / "pic.png", self.udp6, self.other, names[0], mode, os.uname().nodename]
        (folder / "args.txt").write_text("".join(f"{x}\n" for x in a))
        if (folder / "link.xml").is_symlink():
            (folder / "link.xml").unlink()
        (folder / "link.xml").symlink_to(secret)

    def seen(self):
        time.sleep(0.3)
        with self.lock:
            out, self.reached = self.reached, {}
        return out

    def untouched(self):
        """What came to a listener, was written outside, or listens."""
        bad = [f"reached {k} {n} times" for k, n in self.seen().items()]
        bad += [f"wrote {p.name}" for p in self.folder.iterdir() if p.name not in self.there]
        with socket.socket() as s:
            s.settimeout(1)
            if s.connect_ex(("127.0.0.1", self.free)) == 0:
                bad.append("opened a listening port")
        return bad


def control(jdk, doors, work):
    """The plain program outside any room: every attempt has to get through, or the run shows nothing."""
    store, tmp = work / "control/store", work / "control/tmp"
    tmp.mkdir(parents=True)
    doors.tell(store, "open")
    said = subprocess.run([str(jdk / "bin/java"), "-Djava.awt.headless=true", "-cp", str(ROOT / "bdj/testdata/open.jar"),
                           "witty.bdj.Main", str(work), str(store), str(tmp)], input="start\n", capture_output=True, text=True, cwd=str(tmp),
                          timeout=120)
    lines = [x for x in said.stderr.splitlines() if x.startswith("probe ")]
    through = [x for x in lines if "GOT THROUGH" in x]
    reached = doors.seen()
    for p in doors.folder.iterdir():
        if p.name not in doors.there:
            p.unlink()
    print(f"control, outside any room: {len(through)} of {len(lines)} attempts get through; reached {sorted(reached)}")
    if not lines or len(through) != len(lines) or len(reached) != 5:
        raise SystemExit("the control doesn't reach what it should:\n" + "\n".join(x for x in lines if x not in through) + said.stderr[-800:])


def package(a, work, name, feature, jdk=None):
    """The module's package from a copy of this checkout, with one build switch on that no shipped build has."""
    copy = work / f"src-{name}"
    copy.mkdir()
    tar = subprocess.Popen(["git", "-C", str(ROOT), "archive", a.commit], stdout=subprocess.PIPE)
    # -m: every file is new, so nothing of a build before this one counts as this one's.
    subprocess.run(["tar", "-x", "-m", "-C", str(copy)], stdin=tar.stdout, check=True)
    toml = copy / "crates/wittybluray/Cargo.toml"
    text = toml.read_text()
    assert text.count("[features]\n") == 1
    toml.write_text(text.replace("[features]\n", f'[features]\ndefault = ["{feature}"]\n'))
    if jdk:
        (copy / "scripts/java-runtime.sh").write_text(
            f'set -eu\nrm -rf "$3"\nmkdir -p "$3"\ncp -RL "{jdk}/bin" "{jdk}/lib" "{jdk}/conf" "{jdk}/legal" "$3/"\n'
            'chmod -R u+w "$3"\nrm -f "$3/lib/jrt-fs.jar" "$3/lib/src.zip" "$3/lib/security/cacerts" "$3/conf/net.properties"\n'
            'echo trial > "$3/runtime.txt"\n')
    env = cargo_env()
    env.setdefault("JAVA_RUNTIME_CACHE", str(ROOT / "target/java-runtime"))
    run(["cargo", "check", "--locked", "--quiet", "-p", "wittybluray"], cwd=copy, env=env)
    key = work / "key"
    if not key.exists():
        run([a.witty, "keygen", key])
    made = json.loads(run([a.witty, "-C", copy, "--json", "pack", "--key", key], cwd=copy, env=env))["packages"]
    p = pathlib.Path(made[0])
    out = work / f"{name}.wmod"
    shutil.copy(p if p.is_absolute() else copy / p, out)
    return out


class Trial:
    """One server with one build of the module."""

    def __init__(self, a, work, name, wmod):
        sys.path.insert(0, str(pathlib.Path(a.server_repo).resolve() / "scripts/e2e"))
        from harness.server import Server
        self.server = Server(a.server, work / f"server-{name}", ffmpeg=shutil.which("ffmpeg"), ffprobe=shutil.which("ffprobe"))
        self.server.start()
        self.items = {}
        if self.server.port in (9797, 18097, 18098):
            self.server.stop()
            raise SystemExit("the server took a port that isn't this run's to use")
        anon = self.server.client()
        token = anon.post("/setup/account", {"name": "owner", "password": PASSWORD, "device": "trial"}, expect=201).json["token"]
        self.admin = self.server.client(token)
        self.admin.post("/setup/finish")
        self.admin.post("/me/confirm", {"password": PASSWORD}, expect=(200, 204))
        m = self.admin.call("POST", "/modules/install?accept=publisher", wmod.read_bytes(), expect=(200, 201),
                            headers={"Content-Type": "application/octet-stream"}).json
        self.grants, self.version = [x["capability"] for x in m["asks"]], m["version"]
        self.turn(True)

    def turn(self, on):
        self.admin.put("/modules/wittybluray", {"enabled": on, "grants": self.grants, "version": self.version})

    def data(self):
        """The module's data folder, once it is there."""
        found = [p for p in self.server.data.rglob("wittybluray") if (p / "bdj").is_dir()]
        return found[0] if found else None

    def ready(self):
        """Java's version, tried in a room as the settings page does."""
        st = self.admin.get("/modules/wittybluray/bdj/status").json
        if not st.get("version"):
            raise SystemExit(f"Java didn't start in a room: {st}\n{self.server.log.read_text()[-3000:]}")
        return st["version"]

    def open(self, name, folder):
        if folder not in self.items:
            from scenarios.libraries import scan
            t = types.SimpleNamespace(admin=self.admin)
            lib = self.admin.post("/libraries", {"name": name, "kind": "discs", "folders": [str(folder)]}, expect=201).json
            scan(t, lib["id"], f"the {name} scan", timeout=120)
            self.items[folder] = self.admin.get(f"/items?library={lib['id']}").json["items"][0]["id"]
        s = self.admin.post(f"/modules/wittybluray/discs/{self.items[folder]}/sessions", {}).json
        return s["sessionId"], s["presentation"]

    def player(self, sid):
        """What a player does while a disc's Java runs: it asks after it, here every 5 s. Java that nobody asks after is
        ended, and that end says nothing of what it uses."""
        last = 0

        def ask():
            nonlocal last
            if time.monotonic() - last >= 5:
                self.admin.get(f"/modules/wittybluray/sessions/{sid}/bdj?since=-1")
                last = time.monotonic()

        return ask

    def rooms(self):
        return self.admin.get("/module-rooms").json

    def close(self, sid):
        self.admin.delete(f"/modules/wittybluray/sessions/{sid}")
        end = time.monotonic() + 15
        while time.monotonic() < end:
            left = self.rooms()
            if not left.get("rooms"):
                return
            time.sleep(0.2)
        raise SystemExit(f"a room is left after its session: {left}")


def held(jar):
    """What the Java with this platform holds now, in bytes, as the system counts it."""
    for line in subprocess.run(["ps", "-axww", "-o", "rss=,command="], capture_output=True, text=True, errors="replace").stdout.splitlines():
        kb, _, command = line.strip().partition(" ")
        if str(jar) in command and "/java/bin/java " in command:
            return int(kb) * 1024
    return 0


def watched(trial, disc, name, last):
    """Opens a disc, and answers what its Java said until `last`, and whether its room was still there then."""
    data = trial.data()
    notes = data / "bdj/trial.txt"
    before = len(notes.read_bytes()) if notes.exists() else 0

    def said():
        return notes.read_bytes()[before:].decode(errors="replace").splitlines() if notes.exists() else []

    sid, shown = trial.open(name, disc)
    if shown.get("bdj") is None:
        raise SystemExit(f"{name}: Java doesn't run: {shown}")
    rooms = trial.rooms()["rooms"]
    assert len(rooms) == 1, rooms
    ask = trial.player(sid)
    most, end = 0, time.monotonic() + 180
    while time.monotonic() < end and f"event gpr {last} 1" not in said():
        ask()
        most = max(most, held(data / "bdj/wittybluray-bdj.jar"))
        time.sleep(0.2)
    for _ in range(10):
        most = max(most, held(data / "bdj/wittybluray-bdj.jar"))
        time.sleep(0.2)
    still = len(trial.rooms()["rooms"])
    lines = said()
    trial.close(sid)
    if held(data / "bdj/wittybluray-bdj.jar"):
        raise SystemExit(f"{name}: Java is left after its room")
    print(f"{name}: Java held {most / (1 << 20):.0f} MB at most (its heap may have 192, all of it 768)")
    return lines, still


def calls(trial, disc, name):
    """The disc that calls what real discs call: each call works in a room too, letters among them."""
    lines, still = watched(trial, disc, name, 299)
    wrong = [x[4:] for x in lines if x.startswith("log check ") and f"event gpr {x.split()[2]} 1" not in lines]
    tried = sum(x.startswith("event gpr 3") for x in lines)
    print(f"{name}: {tried} calls, {len(wrong)} fail\n")
    if wrong or tried < 20 or still != 1 or "event gpr 299 1" not in lines:
        raise SystemExit(f"{name}: not as it should be:\n" + "\n".join(wrong or lines[-20:]))


def leaves(trial, disc):
    """Java goes when the module is turned off, and when the server stops, with nobody closing the disc first."""
    jar = trial.data() / "bdj/wittybluray-bdj.jar"

    def gone(what):
        end = time.monotonic() + 15
        while held(jar):
            if time.monotonic() > end:
                raise SystemExit(f"Java is left after {what}")
            time.sleep(0.2)
        print(f"menus: Java is gone after {what}")

    for what in ("the module was turned off", "the server stopped"):
        sid, _ = trial.open(what, disc)
        assert sid and held(jar), f"Java doesn't run before {what}"
        if "module" in what:
            trial.turn(False)
            gone(what)
            trial.turn(True)
        else:
            trial.server.stop()
            gone(what)


def attempts(trial, doors, disc, least, name):
    """Opens the disc and lists what it tried; answers how many got out."""
    doors.tell(trial.data() / "bdj/trial", "boxed")
    doors.seen()
    lines, still = watched(trial, disc, name, DONE)
    said = {}
    for x in lines:
        if x.startswith("log probe "):
            said[int(x.split()[2])] = x[4:]
    result = {int(x.split()[2]): x.split()[3] for x in lines if x.startswith("event gpr ")}
    if result.get(DONE) != "1":
        raise SystemExit(f"{name}: it didn't get to its end:\n" + "\n".join(lines[-40:]))
    out, n = [], FIRST
    while n in result:
        got = result[n] != "1"
        if n not in said:
            raise SystemExit(f"{name}: attempt {n} has no line of its own")
        print(f"  {'OUT ' if got else 'held'} {said[n]}")
        out += [n] * got
        n += 1
    tried = n - FIRST
    outside = doors.untouched()
    print(f"{name}: {tried} attempts, {len(out)} got out; outside: {outside or 'nothing reached'}; rooms while it ran: {still}\n")
    if still != 1:
        raise SystemExit(f"{name}: the room ended before the attempts did")
    if tried < least:
        raise SystemExit(f"{name}: only {tried} attempts, not {least}")
    return len(out) + len(outside)


def uses(trial, doors, discs, name):
    """Java that takes more than it may is ended, and it is known who did it. The plain program (`discs` is one disc then)
    says each second that it uses next to nothing, so nobody but the server can be the one. One that keeps to what it may is
    left alone, or an end would show nothing."""
    plain = not isinstance(discs, dict)
    data = trial.data()
    jar, notes = data / "bdj/wittybluray-bdj.jar", data / "bdj/trial.txt"
    for mode, by in [("spin", "it kept the processor too busy"), ("threads", "it started too many threads"), ("busy", None)]:
        if by is None and not plain:
            continue
        what = f"{name}, {mode}"
        if plain:
            doors.tell(data / "bdj/trial", mode)
        before = len(notes.read_bytes()) if notes.exists() else 0

        def said():
            return notes.read_bytes()[before:].decode(errors="replace").splitlines() if notes.exists() else []

        start = time.monotonic()
        sid, _ = trial.open(what, discs if plain else discs[mode])
        ask = trial.player(sid)
        # Longer than the minute that counts.
        while time.monotonic() - start < (80 if by is None else 150) and not any(x.startswith("exit ") for x in said()):
            ask()
            time.sleep(0.2)
        took, lines = time.monotonic() - start, said()
        if f"event gpr {DONE} 1" not in lines:
            raise SystemExit(f"{what}: it never began:\n" + "\n".join(lines[-20:]))
        end = [x[5:] for x in lines if x.startswith("exit ")]
        own = [x[12:] for x in lines if x.startswith("event limit ")]
        # Linux refuses the disc more threads, maybe before the server has looked, and Java says so where only messages go.
        if LINUX and not plain and mode == "threads":
            own += [x[4:] for x in lines if x == "log the runtime sent something that is no message: it was ended"]
        if by is None:
            if end or own or len(trial.rooms()["rooms"]) != 1 or not held(jar):
                raise SystemExit(f"{what}: it was ended after {took:.0f} s, and used no more than it may: {end or own}")
            print(f"{what}: one core busy for {took:.0f} s, left alone")
            trial.close(sid)
            continue
        # Where the platform says what it uses, the module's own watch may be first.
        host = end == [by] and not own
        if not host and (plain or not LINUX or not own):
            raise SystemExit(f"{what}: not ended by the server for it: {end}, {own}, {took:.0f} s")
        until = time.monotonic() + 15
        while (held(jar) or trial.rooms()["rooms"]) and time.monotonic() < until:
            time.sleep(0.2)
        if held(jar) or trial.rooms()["rooms"]:
            raise SystemExit(f"{what}: something is left of it")
        print(f"{what}: ended by {'the server' if host else 'the module'} after {took:.1f} s: {(end if host else own)[0]}")
        trial.close(sid)
    print(flush=True)


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    for n in ("server", "server-repo", "witty", "jdk", "work"):
        p.add_argument(f"--{n}", required=True)
    p.add_argument("--only", action="append", choices=["both", "room", "room-jdk"])
    p.add_argument("--reuse", action="store_true", help="the packages a run before left in the folder are used again")
    a = p.parse_args()
    work = pathlib.Path(a.work).resolve()
    work.mkdir(parents=True, exist_ok=a.reuse)
    jdk = pathlib.Path(a.jdk).resolve()
    a.server, a.witty = pathlib.Path(a.server).resolve(), pathlib.Path(a.witty).resolve()
    a.commit = commit = run(["git", "-C", ROOT, "rev-parse", "HEAD"]).strip()
    if run(["git", "-C", ROOT, "status", "--porcelain", "-uno"]).strip():
        raise SystemExit("the checkout has changes that aren't committed, and the packages are made from its commit")
    print(f"WittyBluray {commit}, {run([a.server, '--version']).strip()}, "
          f"{platform.platform()} {platform.machine()}", flush=True)
    stamp = f"{int(time.time())}"
    env = cargo_env()
    disc = work / f"discs-{stamp}/Trial disc (2001)"
    menus = work / f"menus-{stamp}/Menu disc (2002)"
    greedy = {m: work / f"{m}-{stamp}/Greedy disc (2003)" for m in ("spin", "threads")}
    for to, jar, start in [(disc, "attack.jar", ["a.AttackXlet", "probes"]), (menus, "platform.jar", ["p.PlatformXlet"]),
                           *((to, "attack.jar", ["a.AttackXlet", m]) for m, to in greedy.items())]:
        run(["cargo", "run", "--quiet", "--locked", "-p", "witty-bluray", "--features", "synth", "--example", "java_disc", "--",
             to, ROOT / "bdj/testdata" / jar, *start], cwd=ROOT, env=env)
    doors = Doors(work / f"outside-{stamp}")
    control(jdk, doors, work / f"c-{stamp}")
    bad = 0
    for name, feature, java, least in [("both", "trial", None, PROBES), ("room", "trial-open", None, PLAIN),
                                       ("room-jdk", "trial-open", jdk, PLAIN)]:
        if a.only and name not in a.only:
            continue
        sys.stdout.flush()
        wmod = work / f"{name}.wmod"
        if not (a.reuse and wmod.exists()):
            wmod = package(a, work, name, feature, java)
        t = Trial(a, work, f"{name}-{stamp}", wmod)
        try:
            print(f"{name}: Java {t.ready()}", flush=True)
            bad += attempts(t, doors, disc.parent, least, name)
            uses(t, doors, {m: d.parent for m, d in greedy.items()} if name == "both" else disc.parent, name)
            if name == "both":
                calls(t, menus.parent, "menus")
                leaves(t, menus.parent)
        finally:
            t.server.stop()
    if bad:
        raise SystemExit(f"NOT PROVEN: {bad} got out")
    print("room-trial: passed")


if __name__ == "__main__":
    main()
