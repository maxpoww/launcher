#!/usr/bin/env python3
"""The GPU's cost of a screen shader at full redraw: gpucost.py <name=frag|off> ...
Every frame repainted whole (damage tracking off) and frames forced (debug overlay),
so both screens draw at their refresh rate; busy = 1 - RC6 residency / time."""
import subprocess, sys, time

H = "/run/host/run/current-system/sw/bin/hyprctl"
GT = "/sys/class/drm/card2/gt/gt0/"


def ev(lua):
    subprocess.run([H, "eval", lua], check=True, capture_output=True)


def read(f):
    return int(open(GT + f).read())


def measure(seconds=6.0):
    t0, r0 = time.monotonic(), read("rc6_residency_ms")
    freqs = []
    while time.monotonic() - t0 < seconds:
        time.sleep(0.25)
        freqs.append(read("rps_act_freq_mhz"))
    t1, r1 = time.monotonic(), read("rc6_residency_ms")
    busy = 1 - (r1 - r0) / ((t1 - t0) * 1000)
    return max(0.0, busy), sum(freqs) / len(freqs)


def main():
    try:
        time.sleep(1.0)
        for arg in sys.argv[1:]:
            name, frag = arg.split("=", 1)
            ev(f'hl.config({{ ["decoration.screen_shader"] = "{"" if frag == "off" else frag}" }})')
            time.sleep(2.0)
            busy, mhz = measure()
            print(f"{name:10s} GPU busy {busy * 100:5.1f} %  at {mhz:6.0f} MHz average")
    finally:
        pass


if __name__ == "__main__":
    main()
