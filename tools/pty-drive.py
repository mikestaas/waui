#!/usr/bin/env python3
"""Drive the tui host in a PTY and report where the focus ring sits.

Usage: pty-drive.py <cols> <rows> <script> <host-binary> <component> [extra args...]

The script is a colon-separated list of steps:
  <n>t   press tab n times
  <n>s   press shift+tab n times
  e      enter
  esc    escape
  w      wait 0.5s
  r      report the ring
  q      quit (q)

After each step the driver drains the PTY into a screen emulator and, on
report, prints the ring's location: the rows/cols of the cyan-bold cells and
the text of the row containing the ring's top-left cell.
"""
import fcntl
import os
import pty
import select
import struct
import sys
import termios
import time


class Screen:
    def __init__(self, cols, rows):
        self.cols = cols
        self.rows = rows
        self.buf = b""
        self.state = None
        self.csi_params = ""
        self.reset()

    def reset(self):
        self.grid = [[(" ", 39, False) for _ in range(self.cols)] for _ in range(self.rows)]
        self.x = 0
        self.y = 0
        self.fg = 39
        self.bold = False
        self.dim = False

    def put(self, ch):
        if 0 <= self.y < self.rows and 0 <= self.x < self.cols:
            self.grid[self.y][self.x] = (ch, self.fg, self.bold)
        self.x += 1
        if self.x >= self.cols:
            self.x = 0
            if self.y + 1 < self.rows:
                self.y += 1

    def feed(self, data):
        # A read can split a UTF-8 char or an escape sequence, so buffer
        # across calls and only emit complete characters.
        self.buf += data
        try:
            text = self.buf.decode("utf-8")
            self.buf = b""
        except UnicodeDecodeError:
            # Hold the trailing partial character (at most 3 bytes).
            for cut in (1, 2, 3):
                try:
                    text = self.buf[:-cut].decode("utf-8")
                    self.buf = self.buf[-cut:]
                    break
                except UnicodeDecodeError:
                    continue
            else:
                text = self.buf.decode("utf-8", "replace")
                self.buf = b""

        i = 0
        n = len(text)
        while i < n:
            c = text[i]
            if self.state == "csi":
                if 0x40 <= ord(c) <= 0x7E:
                    self.csi(self.csi_params, c)
                    self.state = None
                else:
                    self.csi_params += c
                i += 1
            elif self.state == "osc":
                if c in ("\x07", "\x1b"):
                    self.state = None
                i += 1
            elif self.state == "esc":
                self.state = None
                if c == "[":
                    self.state = "csi"
                    self.csi_params = ""
                elif c == "]":
                    self.state = "osc"
                elif c == "M":
                    self.y = max(0, self.y - 1)
                i += 1
            elif c == "\x1b":
                self.state = "esc"
                i += 1
            elif c == "\r":
                self.x = 0
                i += 1
            elif c == "\n":
                self.x = 0
                if self.y + 1 < self.rows:
                    self.y += 1
                i += 1
            elif c == "\x08":
                self.x = max(0, self.x - 1)
                i += 1
            elif c == "\x7f":
                i += 1
            else:
                self.put(c)
                i += 1

    def csi(self, params, final):
        p = [int(x) if x.isdigit() else 0 for x in params.split(";") if x]
        if final == "H":
            self.y = (p[0] - 1) if len(p) > 0 and p[0] else 0
            self.x = (p[1] - 1) if len(p) > 1 and p[1] else 0
            self.y = max(0, min(self.y, self.rows - 1))
            self.x = max(0, min(self.x, self.cols - 1))
        elif final == "J":
            if not p or p[0] == 2:
                self.reset()
        elif final == "K":
            for x in range(self.x, self.cols):
                self.grid[self.y][x] = (" ", self.fg, self.bold)
        elif final == "A":
            self.y = max(0, self.y - (p[0] or 1))
        elif final == "B":
            self.y = min(self.rows - 1, self.y + (p[0] or 1))
        elif final == "C":
            self.x = min(self.cols - 1, self.x + (p[0] or 1))
        elif final == "D":
            self.x = max(0, self.x - (p[0] or 1))
        elif final == "m":
            vals = [int(x) if x else 39 for x in params.split(";")]
            if params == "":
                vals = [0]
            k = 0
            while k < len(vals):
                v = vals[k]
                if v == 0:
                    self.fg, self.bold, self.dim = 39, False, False
                elif v == 1:
                    self.bold = True
                elif v == 2:
                    self.dim = True
                elif v == 22:
                    self.bold = False
                    self.dim = False
                elif v == 39:
                    self.fg = 39
                elif 30 <= v <= 37:
                    self.fg = v - 30
                elif 90 <= v <= 97:
                    self.fg = v - 90 + 8
                elif v in (38, 48):
                    if k + 4 < len(vals) and vals[k + 1] == 2:
                        # truecolor r;g;b: mark it out of the 16-color range
                        if v == 38:
                            self.fg = 100000 + vals[k + 2] * 65536 + vals[k + 3] * 256 + vals[k + 4]
                        k += 5
                        continue
                    elif k + 2 < len(vals) and vals[k + 1] == 5:
                        if v == 38:
                            self.fg = 1000 + vals[k + 2]
                        k += 3
                        continue
                    k += 1
                    continue
                k += 1

    def ring_cells(self):
        out = []
        for y in range(self.rows):
            for x in range(self.cols):
                ch, fg, bold = self.grid[y][x]
                # cyan bold: SGR 36 (fg 6), 96 (fg 14), or 38;5;6/38;5;14
                if bold and fg in (6, 14, 1006, 1014):
                    out.append((x, y))
        return out

    def report(self, tag):
        cells = self.ring_cells()
        if not cells:
            print(f"[{tag}] no cyan-bold cells")
            return
        by_row = {}
        for x, y in cells:
            by_row.setdefault(y, []).append(x)
        for y in sorted(by_row):
            xs = sorted(by_row[y])
            # group contiguous runs
            runs = []
            start = prev = xs[0]
            for x in xs[1:]:
                if x == prev + 1:
                    prev = x
                else:
                    runs.append((start, prev))
                    start = prev = x
            runs.append((start, prev))
            row_text = "".join(ch for ch, _, _ in self.grid[y])
            for a, b in runs:
                snippet = row_text[a : b + 1]
                print(f"[{tag}] row {y}: cyan-bold cols {a}..{b}  {snippet!r}")


def main():
    cols = int(sys.argv[1])
    rows = int(sys.argv[2])
    script = sys.argv[3]
    argv = sys.argv[4:]

    pid, fd = pty.fork()
    if pid == 0:
        os.execvp(argv[0], argv)
        os._exit(1)

    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
    screen = Screen(cols, rows)

    def drain(timeout, settle=0.0):
        """Read until `timeout` elapses. With `settle`, a frame is one burst:
        stop early once the stream has been quiet for that long. The startup
        drain must not settle: the capability query leaves a quiet gap before
        the first frame."""
        end = time.time() + timeout
        quiet = 0.0
        last = time.time()
        while time.time() < end:
            r, _, _ = select.select([fd], [], [], 0.05)
            if r:
                try:
                    data = os.read(fd, 65536)
                except OSError:
                    return
                if not data:
                    return
                screen.feed(data)
                quiet = 0.0
            else:
                now = time.time()
                quiet += now - last
                last = now
                if settle > 0 and quiet >= settle:
                    break

    drain(3.0)  # startup: capability query, alt screen, first frame

    for step in script.split(":"):
        if not step:
            continue
        op = step[0]
        arg = step[1:]
        if op == "t":
            for _ in range(int(arg or 1)):
                os.write(fd, b"\t")
                time.sleep(0.15)
        elif op == "s":
            for _ in range(int(arg or 1)):
                os.write(fd, b"\x1b[Z")
                time.sleep(0.15)
        elif op == "e":
            os.write(fd, b"\r")
        elif op == "esc":
            os.write(fd, b"\x1b")
        elif op == "q":
            os.write(fd, b"q")
        elif op == "w":
            pass
        elif op == "k":
            for c in arg.encode():
                os.write(fd, bytes([c]))
            time.sleep(0.1)
        elif op in ("d", "g"):
            pass
        else:
            raise ValueError(step)
        # A key step must settle: the app processes one key per 50ms poll and
        # redraws per key, so keys written faster than that queue up and the
        # reports drift. Settle waits for the redraw burst to end.
        settle = 0.5 if op in ("t", "s", "e", "esc", "k") else 0.0
        drain(3.0, settle)
        if op == "d":
            for y in range(screen.rows):
                line = "".join(ch for ch, _, _ in screen.grid[y]).rstrip()
                if line:
                    print(f"[dump] {line!r}")
        elif op == "g":
            from collections import Counter

            hist = Counter()
            for y in range(screen.rows):
                for x in range(screen.cols):
                    ch, fg, bold = screen.grid[y][x]
                    if ch != " ":
                        hist[(fg, bold)] += 1
            print(f"[styles] {dict(hist)}")
            for y in range(screen.rows):
                line = "".join(ch for ch, _, _ in screen.grid[y])
                if "GitHub" in line:
                    x0 = line.index("GitHub")
                    cells = [
                        (x, screen.grid[y][x])
                        for x in range(x0, x0 + 6)
                    ]
                    print(f"[github] row {y}: {cells}")
        elif op in ("t", "s", "e", "esc"):
            screen.report(step)
    os.write(fd, b"q")
    time.sleep(0.3)
    try:
        os.kill(pid, 9)
    except ProcessLookupError:
        pass


if __name__ == "__main__":
    main()
