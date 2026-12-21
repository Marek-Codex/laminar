"""Minimal zero-dependency Python Laminar sender example.

Run:
    python python_sender.py
"""

import math
import struct
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "bindings" / "python"))
import laminar  # noqa: E402


def main() -> None:
    width, height = 320, 180
    buf = bytearray(width * height * 4)
    sample_rate = 48_000
    audio_frames = sample_rate // 60
    phase = 0.0
    step = math.tau * 440.0 / sample_rate

    print(f"Laminar SDK v{laminar.version()} — broadcasting 'Laminar Python Example'...")
    with laminar.Sender("Laminar Python Example", mode=laminar.BroadcastMode.DUAL) as sender:
        for frame in range(180):
            pulse = (frame * 5) & 0xFF
            for i in range(0, len(buf), 4):
                buf[i] = 255       # B (#3CA0FF)
                buf[i + 1] = 160   # G
                buf[i + 2] = pulse # R animated
                buf[i + 3] = 255   # A

            ts = laminar.now_ns()
            sender.submit_pixels(buf, width, height, width * 4, timestamp_ns=ts)

            samples = bytearray()
            for _ in range(audio_frames):
                s = 0.1 * math.sin(phase)
                samples += struct.pack("<ff", s, s)
                phase += step
            sender.submit_audio(samples, audio_frames, channels=2, sample_rate=sample_rate, timestamp_ns=ts)

            time.sleep(1.0 / 60.0)


if __name__ == "__main__":
    main()
