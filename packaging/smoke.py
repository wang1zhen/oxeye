#!/usr/bin/env python3
"""Opens a picture in Oxeye and checks that it really appears on the screen.

A viewer that cannot render still runs, with an empty window, so a live process
proves nothing. Needs Pillow and a display (Xvfb will do). The last screenshot
is kept for people to look at.

usage: smoke.py SCREENSHOT.png PROGRAM [ARGUMENT...]
"""

import subprocess
import sys
import tempfile
import time
from pathlib import Path

from PIL import Image, ImageGrab

COLOR = (255, 0, 255)


def seen(screen):
    """Pixels close to COLOR; a display profile may shift it a little."""
    pixels = screen.convert("RGB").resize((400, 300), Image.Resampling.NEAREST)
    return sum(
        all(abs(a - b) < 70 for a, b in zip(pixel, COLOR))
        for pixel in zip(*[iter(pixels.tobytes())] * 3)
    )


def main():
    shot, *command = sys.argv[1:]
    with tempfile.TemporaryDirectory() as folder:
        picture = Path(folder) / "smoke.png"
        Image.new("RGB", (640, 400), COLOR).save(picture)
        viewer = subprocess.Popen([*command, str(picture)])
        try:
            for _ in range(40):
                time.sleep(1)
                if viewer.poll() is not None:
                    sys.exit(f"smoke: the viewer quit with {viewer.returncode}")
                screen = ImageGrab.grab()
                screen.save(shot)
                if (count := seen(screen)) > 1000:
                    # Let the toolbar and thumbnails settle for the screenshot.
                    time.sleep(2)
                    ImageGrab.grab().save(shot)
                    print(f"smoke: the picture is on screen ({count} samples)")
                    return
            sys.exit("smoke: the picture never appeared")
        finally:
            viewer.terminate()
            viewer.wait(10)


main()
