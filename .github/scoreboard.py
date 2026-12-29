"""Measures what leaves the computer when OpenSearch, Edge, Chrome and Firefox do the same things.

    python .github/scoreboard.py path/to/opensearch-browser.exe results

Runs on Windows as an administrator, with nothing but Python's own library. Every browser starts
with a new profile and its own defaults, and is used only by keyboard. Windows' packet monitor
records the network card, outside of the browsers, and the names in the opening message of every
encrypted connection are counted. It cannot see what is inside the connections.
"""

import base64
import collections, ctypes, datetime, html, json, os, pathlib, shutil, struct, subprocess, sys, tempfile, threading, time, urllib.request

SITES = [
    "www.theguardian.com", "edition.cnn.com", "www.forbes.com", "www.dailymail.co.uk",
    "stackoverflow.com", "weather.com", "www.imdb.com", "en.wikipedia.org",
]
TYPED = "why does my head hurt"
SECONDS = {"start": 45, "type": 6, "site": 14}
# DuckDuckGo publishes it, whose browser is not measured here.
TRACKERS = "https://staticcdn.duckduckgo.com/trackerblocking/v6/current/extension-tds.json"
PROGRAMS = os.environ.get("ProgramFiles", ""), os.environ.get("ProgramFiles(x86)", "")
user32 = ctypes.windll.user32 if os.name == "nt" else None


def run(*command, check=True):
    done = subprocess.run(command, capture_output=True, text=True, errors="replace")
    if check and done.returncode:
        raise RuntimeError(f"{command}: {done.stdout} {done.stderr}")
    return done.stdout


# Using a browser


def key(code, up=False):
    user32.keybd_event(code, 0, 2 if up else 0, 0)


def press(character, control=False):
    code = user32.VkKeyScanW(ord(character))
    held = ([0x11] if control else []) + ([0x10] if code >> 8 & 1 else [])
    for each in held:
        key(each)
    key(code & 0xFF)
    key(code & 0xFF, up=True)
    for each in reversed(held):
        key(each, up=True)
    time.sleep(0.03)


def address(text, enter):
    press("l", control=True)
    time.sleep(0.6)
    press("a", control=True)
    time.sleep(0.2)
    for character in text:
        press(character)
    if enter:
        press("\r")


def family(pid):
    """The process and everything it started."""
    table = json.loads(run("powershell", "-NoProfile", "-Command",
        "Get-CimInstance Win32_Process | Select-Object ProcessId,ParentProcessId | ConvertTo-Json"))
    found = {pid}
    while True:
        more = {p["ProcessId"] for p in table if p["ParentProcessId"] in found} - found
        if not more:
            return found
        found |= more


def bring_forward(pids):
    windows = []

    @ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)
    def look(window, _):
        pid = ctypes.c_ulong()
        user32.GetWindowThreadProcessId(ctypes.c_void_p(window), ctypes.byref(pid))
        if pid.value in pids and user32.IsWindowVisible(ctypes.c_void_p(window)) and user32.GetWindowTextLengthW(ctypes.c_void_p(window)):
            windows.append(window)
        return True

    user32.EnumWindows(look, None)
    if not windows:
        return False
    # Windows lets a program change the front window only after a key was pressed.
    key(0x12)
    user32.ShowWindow(ctypes.c_void_p(windows[0]), 3)
    user32.SetForegroundWindow(ctypes.c_void_p(windows[0]))
    key(0x12, up=True)
    return True


# Recording


class Recording:
    def __init__(self, folder, name):
        self.file = folder / name
        self.marks = []

    def __enter__(self):
        run("pktmon", "stop", check=False)
        run("pktmon", "filter", "remove", check=False)
        run("pktmon", "filter", "add", "web", "-p", "443")
        run("pktmon", "start", "--capture", "--comp", "nics", "--pkt-size", "0", "--file-size", "2048", "-f", str(self.file) + ".etl")
        return self

    def mark(self, name):
        self.marks.append((time.time(), name))

    def __exit__(self, *_):
        run("pktmon", "stop")
        run("pktmon", "etl2pcap", str(self.file) + ".etl", "-o", str(self.file) + ".pcapng")

    def connections(self):
        return connections(pathlib.Path(str(self.file) + ".pcapng").read_bytes(), self.marks)


def packets(data):
    """The time and bytes of every packet in a pcapng file."""
    at, order, scales = 0, "<", []
    while at + 12 <= len(data):
        kind = data[at:at + 4]
        if kind == b"\n\r\r\n":
            order = "<" if data[at + 8:at + 12] == b"\x4d\x3c\x2b\x1a" else ">"
            scales = []
        size = struct.unpack(order + "I", data[at + 4:at + 8])[0]
        body = data[at + 8:at + size - 4]
        number = struct.unpack(order + "I", kind)[0]
        if number == 1:
            scale, option = 1e-6, 8
            while option + 4 <= len(body):
                code, length = struct.unpack(order + "HH", body[option:option + 4])
                if code == 9:
                    value = body[option + 4]
                    scale = 2.0 ** -(value & 127) if value & 128 else 10.0 ** -value
                if code == 0:
                    break
                option += 4 + (length + 3) // 4 * 4
            scales.append((struct.unpack(order + "H", body[:2])[0], scale))
        elif number == 6:
            card, high, low, kept, _ = struct.unpack(order + "IIIII", body[:20])
            link, scale = scales[card]
            yield (high << 32 | low) * scale, link, body[20:20 + kept]
        at += max(size, 12)


def segment(link, packet):
    """Who sent a TCP segment to whom, its number and what it carries."""
    if link == 1:
        kind, packet = packet[12:14], packet[14:]
        if kind not in (b"\x08\x00", b"\x86\xdd"):
            return None
    if not packet:
        return None
    if packet[0] >> 4 == 4 and len(packet) >= 20 and packet[9] == 6:
        head, total = (packet[0] & 15) * 4, struct.unpack(">H", packet[2:4])[0]
        source, target, tcp = packet[12:16], packet[16:20], packet[head:total or None]
    elif packet[0] >> 4 == 6 and len(packet) >= 40 and packet[6] == 6:
        source, target, tcp = packet[8:24], packet[24:40], packet[40:]
    else:
        return None
    if len(tcp) < 20:
        return None
    from_port, to_port, number = struct.unpack(">HHI", tcp[:8])
    return (source, from_port), (target, to_port), number, tcp[(tcp[12] >> 4) * 4:]


def server_name(hello):
    """The name in the first message of a TLS connection. None if there is not one yet."""
    try:
        records, message = hello, b""
        while records[:1] == b"\x16":
            size = struct.unpack(">H", records[3:5])[0]
            message += records[5:5 + size]
            records = records[5 + size:]
        if message[:1] != b"\x01":
            return None
        at = 4 + 2 + 32
        at += 1 + message[at]
        at += 2 + struct.unpack(">H", message[at:at + 2])[0]
        at += 1 + message[at] + 2
        while True:
            kind, size = struct.unpack(">HH", message[at:at + 4])
            if kind == 0:
                length = struct.unpack(">H", message[at + 7:at + 9])[0]
                name = message[at + 9:at + 9 + length]
                return name.decode("ascii").lower() if len(name) == length else None
            at += 4 + size
    except (IndexError, struct.error, UnicodeDecodeError):
        return None


def after(number, first):
    """How far a TCP number is after another. They begin again after 32 bits."""
    return (number - first + (1 << 31) & 0xFFFFFFFF) - (1 << 31)


def connections(data, marks):
    """Name, phase, own port and bytes received of every connection that began while recording."""
    flows = {}
    for moment, link, packet in packets(data):
        read = segment(link, packet)
        if not read:
            continue
        source, target, number, carried = read
        if target[1] == 443:
            flow = flows.setdefault((source, target), {"time": moment, "sent": {}, "first": None, "bytes": 0})
            # The same packet is seen at several layers of Windows' network, so parts are kept by number.
            if carried and len(flow["sent"]) < 12:
                flow["sent"].setdefault(number, carried)
        elif source[1] == 443 and (target, source) in flows and carried:
            flow = flows[(target, source)]
            if flow["first"] is None:
                flow["first"] = number
            flow["bytes"] = max(flow["bytes"], after(number, flow["first"]) + len(carried))
    found = []
    for (source, _), flow in flows.items():
        some = next(iter(flow["sent"]), 0)
        name = server_name(b"".join(flow["sent"][n] for n in sorted(flow["sent"], key=lambda n: after(n, some))))
        phase = [mark for time_, mark in marks if time_ <= flow["time"]]
        if name and phase:
            found.append({"host": name, "phase": phase[-1], "port": source[1], "bytes": flow["bytes"]})
    return found


# The browsers


def installed(*paths):
    return next((str(p) for folder in PROGRAMS for path in paths if (p := pathlib.Path(folder) / path).exists()), None)


def browsers(opensearch):
    edge, chrome = installed("Microsoft/Edge/Application/msedge.exe"), installed("Google/Chrome/Application/chrome.exe")
    quiet = ["--no-first-run", "--no-default-browser-check"]
    return {
        "OpenSearch": (opensearch, lambda folder: skip(folder, ".opensearch.onboarded", "1"), lambda folder: {"OPENSEARCH_DATA": folder}),
        "Edge": (edge, lambda folder: [f"--user-data-dir={folder}", *quiet], lambda _: {}),
        "Chrome": (chrome, lambda folder: [f"--user-data-dir={folder}", *quiet], lambda _: {}),
        "Firefox": (installed("Mozilla Firefox/firefox.exe"), lambda folder: [*skip(folder, "user.js", WELCOME), "-no-remote", "-profile", folder], lambda _: {}),
    }


# Firefox's welcome and terms, which cover the window until somebody answers them.
WELCOME = "".join(f'user_pref("{name}", {value});\n' for name, value in [
    ("termsofuse.bypassNotification", "true"),
    ("datareporting.policy.dataSubmissionPolicyBypassNotification", "true"),
    ("browser.preonboarding.enabled", "false"),
    ("browser.aboutwelcome.enabled", "false"),
])


def skip(folder, name, text):
    """Leaves out a browser's welcome, as --no-first-run does for Edge and Chrome."""
    (pathlib.Path(folder) / name).write_text(text)
    return []


def version(path):
    return run("powershell", "-NoProfile", "-Command", f"(Get-Item '{path}').VersionInfo.ProductVersion").strip()


def owners(stop, seen):
    """Notes which process uses which port, until `stop`."""
    while not stop.wait(1):
        for line in run("netstat", "-ano", "-p", "TCP").splitlines():
            part = line.split()
            # A connection that was just closed belongs to process 0.
            if len(part) == 5 and part[2].endswith(":443") and part[4] != "0":
                seen[int(part[1].rsplit(":", 1)[1])] = int(part[4])


def measure(name, path, arguments, environment, folder):
    profile = tempfile.mkdtemp(prefix="scoreboard-")
    stop, ports = threading.Event(), {}
    watcher = threading.Thread(target=owners, args=(stop, ports))
    with Recording(folder, name) as recording:
        recording.mark("start")
        watcher.start()
        began = time.time()
        browser = subprocess.Popen([path, *arguments(profile)], env={**os.environ, **environment(profile)}, stderr=subprocess.DEVNULL)
        for _ in range(30):
            time.sleep(1)
            if bring_forward(family(browser.pid)):
                break
        else:
            raise RuntimeError(f"{name} showed no window")
        time.sleep(max(0, SECONDS["start"] - (time.time() - began)))
        bring_forward(family(browser.pid))
        recording.mark("type")
        address(TYPED, enter=False)
        time.sleep(SECONDS["type"])
        for site in SITES:
            recording.mark(site)
            address(f"https://{site}/", enter=True)
            time.sleep(SECONDS["site"])
            picture(folder / f"{name}-{site}.jpg")
        members = family(browser.pid)
        stop.set()
        watcher.join()
    run("taskkill", "/T", "/F", "/PID", str(browser.pid), check=False)
    shutil.rmtree(profile, ignore_errors=True)
    # A connection that is known to be another program's does not count.
    return [c for c in recording.connections() if ports.get(c["port"], browser.pid) in members]


def picture(path):
    """A small picture of the screen, also in the log for readers who cannot download files."""
    run("powershell", "-NoProfile", "-Command", f"""
        Add-Type -AssemblyName System.Windows.Forms, System.Drawing
        $s = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds; $b = New-Object System.Drawing.Bitmap $s.Width, $s.Height
        [System.Drawing.Graphics]::FromImage($b).CopyFromScreen(0, 0, 0, 0, $b.Size)
        (New-Object System.Drawing.Bitmap $b, 480, 360).Save('{path}', [System.Drawing.Imaging.ImageFormat]::Jpeg)""", check=False)
    if path.exists():
        print("PICTURE", path.stem, base64.b64encode(path.read_bytes()).decode())


# The results


def below(host, domains):
    parts = host.split(".")
    return next((".".join(parts[n:]) for n in range(len(parts) - 1) if ".".join(parts[n:]) in domains), None)


def tally(found, others, trackers):
    found = [c for c in found if c["host"] not in others]
    by_phase = collections.defaultdict(set)
    for connection in found:
        by_phase[connection["phase"]].add(connection["host"])
    visited = {site: by_phase[site] for site in SITES if any(below(h, {site.removeprefix("www.")}) or h == site for h in by_phase[site])}
    tracked = {below(host, trackers) for hosts in visited.values() for host in hosts} - {None}
    return {
        "started": sorted(by_phase["start"]),
        "typed": sorted(by_phase["type"]),
        "opened": sorted(visited),
        "hosts": len(set().union(*visited.values())) if visited else 0,
        "trackers": sorted(tracked),
        "megabytes": round(sum(c["bytes"] for c in found if c["phase"] in visited) / 1e6, 1),
    }


ROWS = [
    ("Computers it talks to when it starts, before you do anything", lambda r: len(r["started"])),
    ("Computers it talks to while you type a search, before you send it", lambda r: len(r["typed"])),
    ("Tracking companies' domains reached on the test websites", lambda r: len(r["trackers"])),
    ("Computers reached on the test websites", lambda r: r["hosts"]),
    ("Megabytes received on the test websites", lambda r: r["megabytes"]),
    ("Test websites that opened", lambda r: f"{len(r['opened'])} of {len(SITES)}"),
]


def table(results, versions):
    head = "| | " + " | ".join(f"{name} {versions[name]}" for name in results) + " |"
    lines = [head, "|---" * (len(results) + 1) + "|"]
    lines += [f"| {title} | " + " | ".join(str(value(r)) for r in results.values()) + " |" for title, value in ROWS]
    return "\n".join(lines)


def page(results, versions, about):
    rows = "".join(f"<tr><th scope=row>{title}</th>" + "".join(f"<td>{value(r)}</td>" for r in results.values()) + "</tr>" for title, value in ROWS)
    head = "".join(f"<th scope=col>{name}<br><small>{html.escape(versions[name])}</small></th>" for name in results)
    lists = "".join(
        f"<h3>{name}</h3><p>At the start: {html.escape(', '.join(r['started']) or 'none')}</p>"
        f"<p>While typing: {html.escape(', '.join(r['typed']) or 'none')}</p>"
        f"<p>Trackers: {html.escape(', '.join(r['trackers']) or 'none')}</p>" for name, r in results.items())
    return f"""<!doctype html><html lang=en><meta charset=utf-8><meta name=viewport content="width=device-width"><title>Browser scoreboard</title>
<style>body{{font:16px/1.5 system-ui;max-width:60rem;margin:2rem auto;padding:0 1rem;color-scheme:light dark}}table{{border-collapse:collapse;width:100%}}
th,td{{padding:.6rem;border-bottom:1px solid #8886;text-align:left}}td{{font-variant-numeric:tabular-nums}}p{{overflow-wrap:anywhere}}</style>
<h1>Browser scoreboard</h1>{"".join(f"<p>{html.escape(p)}</p>" for p in about)}
<table><thead><tr><td></td>{head}</tr></thead><tbody>{rows}</tbody></table><h2>What was reached</h2>{lists}</html>"""


def main(opensearch, folder):
    folder = pathlib.Path(folder).resolve()
    folder.mkdir(parents=True, exist_ok=True)
    trackers = {domain for domain, about in json.load(urllib.request.urlopen(TRACKERS))["trackers"].items() if about.get("default") == "block"}
    # The names in QUIC connections cannot be read this way. Browsers fall back to TLS.
    run("netsh", "advfirewall", "firewall", "add", "rule", "name=scoreboard", "dir=out", "action=block", "protocol=UDP", "remoteport=443")
    try:
        # What this computer does by itself.
        with Recording(folder, "nothing") as recording:
            recording.mark("start")
            time.sleep(30)
        others = {c["host"] for c in recording.connections()}
        results, versions = {}, {}
        for name, (path, arguments, environment) in browsers(str(pathlib.Path(opensearch).resolve())).items():
            if not path:
                print(f"{name} is not installed")
                continue
            versions[name] = version(path)
            results[name] = tally(measure(name, path, arguments, environment, folder), others, trackers)
            print(name, versions[name], json.dumps(results[name]))
    finally:
        run("netsh", "advfirewall", "firewall", "delete", "rule", "name=scoreboard", check=False)
        for left in [*folder.glob("*.etl"), *folder.glob("*.pcapng")]:
            left.unlink()
    today = datetime.date.today().isoformat()
    about = [
        f"Measured on {today} by the makers of OpenSearch, on a computer of GitHub, so this is not an independent test. Anyone can repeat it with .github/scoreboard.py.",
        "Every browser started with a new profile and its own defaults, without its welcome. Nobody answered questions about cookies on the websites, so they load less than they would for a visitor who agrees.",
        f"The websites: {', '.join(SITES)}. A domain counts as tracking if DuckDuckGo's public list blocks it. Websites change with every visit, so small differences mean nothing.",
    ]
    (folder / "scoreboard.json").write_text(json.dumps({"date": today, "sites": SITES, "versions": versions, "results": results}, indent=1))
    (folder / "scoreboard.html").write_text(page(results, versions, about), encoding="utf-8")
    text = "## Browser scoreboard\n\n" + "\n\n".join(about) + "\n\n" + table(results, versions) + "\n"
    print(text)
    if "GITHUB_STEP_SUMMARY" in os.environ:
        pathlib.Path(os.environ["GITHUB_STEP_SUMMARY"]).write_text(text, encoding="utf-8")
    incomplete = [name for name, r in results.items() if len(r["opened"]) < len(SITES) - 2]
    if len(results) < 4 or incomplete:
        sys.exit(f"The comparison is not fair: {incomplete or 'a browser is missing'}")


if __name__ == "__main__":
    main(*sys.argv[1:])
