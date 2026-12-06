#!/usr/bin/env python3
"""V4L2 controls without v4l2-ctl: list | get <name> | set <name>=<v> ...
Names are the driver's, lower-cased with spaces as underscores."""
import fcntl, os, struct, sys

DEV = os.environ.get("CAM", "/dev/video0")
QUERYCTRL, G_CTRL, S_CTRL = 0xC0445624, 0xC008561B, 0xC008561C
NEXT = 0x80000000
FMT = "II32siiiiI8x"  # id type name min max step default flags reserved[2]


def controls(fd):
    found, cid = {}, NEXT
    while True:
        buf = bytearray(struct.pack(FMT, cid, 0, b"", 0, 0, 0, 0, 0))
        try:
            fcntl.ioctl(fd, QUERYCTRL, buf)
        except OSError:
            break
        i, typ, name, lo, hi, step, default, flags = struct.unpack(FMT, buf)
        name = name.split(b"\0")[0].decode().lower().replace(" ", "_").replace(",", "")
        if typ != 6:  # not a class heading
            found[name] = (i, typ, lo, hi, step, default, flags)
        cid = i | NEXT
    return found


def get(fd, cid):
    buf = bytearray(struct.pack("Ii", cid, 0))
    fcntl.ioctl(fd, G_CTRL, buf)
    return struct.unpack("Ii", buf)[1]


def main():
    fd = os.open(DEV, os.O_RDWR)
    ctl = controls(fd)
    cmd = sys.argv[1] if len(sys.argv) > 1 else "list"
    if cmd == "list":
        for n, (i, typ, lo, hi, step, default, flags) in ctl.items():
            try:
                v = get(fd, i)
            except OSError as e:
                v = f"? ({e.strerror})"
            print(f"{n:40s} = {v!s:8s} [{lo}..{hi} step {step} default {default}]{' inactive' if flags & 0x10 else ''}")
    elif cmd == "get":
        for n in sys.argv[2:]:
            print(n, get(fd, ctl[n][0]))
    elif cmd == "set":
        for kv in sys.argv[2:]:
            n, v = kv.split("=")
            fcntl.ioctl(fd, S_CTRL, bytearray(struct.pack("Ii", ctl[n][0], int(v))))
            print(n, "=", get(fd, ctl[n][0]))


if __name__ == "__main__":
    main()
