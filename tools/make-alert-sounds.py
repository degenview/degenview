#!/usr/bin/env python3
"""Synthesises the three price-alert sounds in `assets/sounds/`.

The sounds are made from scratch here so their provenance is the repository itself: no sample,
no recording and no third-party material goes into them, and the files can be regenerated
byte for byte at any time.

    tools/make-alert-sounds.py            rewrite the three WAVs
    tools/make-alert-sounds.py --check    fail if the committed WAVs differ from what it makes

Each one is PCM 16-bit mono at 22 050 Hz, peak-normalised, with an attack and a release ramp so
that starting and ending never click. Python's standard library only: wave and math are enough.
"""

import argparse
import io
import math
import sys
import wave
from array import array
from pathlib import Path

SAMPLE_RATE = 22_050
PEAK = 0.80  # of full scale, leaving headroom for the player's own volume
ATTACK = 0.006  # seconds of raised-cosine fade in
RELEASE = 0.030  # seconds of fade out, so the file ends on silence
ROOT = Path(__file__).resolve().parent.parent  # the repository this script lives in

# `(frequency, amplitude, decay in seconds)` partials. The chime is harmonic and dies quickly;
# the bell keeps its inharmonic partials longer, which is what makes it read as a bell.
SOUNDS = {
    "chime": {
        "seconds": 0.70,
        "partials": [(880.0, 1.0, 0.22), (1760.0, 0.30, 0.14), (2640.0, 0.10, 0.09)],
    },
    "bell": {
        "seconds": 0.90,
        "partials": [
            (660.0, 1.0, 0.38),
            (1320.0, 0.38, 0.30),
            (1584.0, 0.22, 0.24),  # 2.4 x the fundamental: a bell's inharmonic ring
            (1980.0, 0.16, 0.20),
            (2970.0, 0.08, 0.14),
        ],
    },
    "tick": {
        "seconds": 0.30,
        "partials": [(1760.0, 1.0, 0.025), (3520.0, 0.25, 0.015)],
    },
}


def envelope(index: int, total: int) -> float:
    """The amplitude at sample `index`: a short fade in and a fade out over silence."""
    attack = max(1, int(ATTACK * SAMPLE_RATE))
    release = max(1, int(RELEASE * SAMPLE_RATE))
    if index < attack:
        return 0.5 - 0.5 * math.cos(math.pi * index / attack)
    remaining = total - index
    if remaining <= release:
        return 0.5 - 0.5 * math.cos(math.pi * remaining / release)
    return 1.0


def samples(spec: dict) -> array:
    total = int(spec["seconds"] * SAMPLE_RATE)
    values = []
    for index in range(total):
        t = index / SAMPLE_RATE
        value = 0.0
        for frequency, amplitude, decay in spec["partials"]:
            value += amplitude * math.exp(-t / decay) * math.sin(2.0 * math.pi * frequency * t)
        values.append(value * envelope(index, total))
    peak = max(abs(value) for value in values) or 1.0
    samples = array("h", (int(round(value / peak * PEAK * 32767)) for value in values))
    if sys.byteorder == "big":
        # `array("h")` is in the host's byte order; a WAV's samples are little-endian.
        samples.byteswap()
    return samples


def write_wav(path: Path, values: array) -> None:
    # `wave` writes the canonical 44-byte RIFF/WAVE header the player expects.
    with wave.open(str(path), "wb") as out:
        out.setnchannels(1)
        out.setsampwidth(2)
        out.setframerate(SAMPLE_RATE)
        out.writeframes(values.tobytes())


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--check",
        action="store_true",
        help="write nothing; fail if the committed files differ",
    )
    parser.add_argument(
        "--out",
        type=Path,
        default=ROOT / "assets" / "sounds",
        help="where the WAVs live (default: assets/sounds beside tools/)",
    )
    options = parser.parse_args()

    stale = []
    for name, spec in SOUNDS.items():
        path = options.out / f"{name}.wav"
        values = samples(spec)
        if options.check:
            committed = path.read_bytes() if path.exists() else b""
            if committed != _as_wav(values):
                stale.append(path)
            continue
        path.parent.mkdir(parents=True, exist_ok=True)
        write_wav(path, values)
        frames = len(values) * 2
        # A directory outside the repository has no repository-relative name to show.
        try:
            shown = path.relative_to(ROOT)
        except ValueError:
            shown = path
        print(f"{shown}: {frames} bytes, {len(values) / SAMPLE_RATE:.2f} s")

    if stale:
        print("sound files are stale: " + ", ".join(str(path) for path in stale), file=sys.stderr)
        return 1
    return 0


def _as_wav(values: array) -> bytes:
    """`write_wav` without touching the disk, for --check."""
    buffer = io.BytesIO()
    with wave.open(buffer, "wb") as out:
        out.setnchannels(1)
        out.setsampwidth(2)
        out.setframerate(SAMPLE_RATE)
        out.writeframes(values.tobytes())
    return buffer.getvalue()


if __name__ == "__main__":
    raise SystemExit(main())
