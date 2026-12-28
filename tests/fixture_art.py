"""Original fictional cinematic artwork for actual-browser media fixtures.

No external downloads or personal media. The generated WebP demo assets are
test-only source images. The real server loads resized adjacent PNG sidecars.
"""
import pathlib
import subprocess

SOURCE=pathlib.Path(__file__).resolve().parent/"fixtures"

def artwork(path,width,height,variant=0):
    # Asset dimensions are rendered to the exact sidecar dimensions used in
    # browser layout and image-natural-size assertions. This also exercises
    # the local FFmpeg executable without a proprietary real-media dependency.
    if width>height:
        source=SOURCE/("hero.webp" if variant%2==0 else "afterlight.webp")
    else:
        source=SOURCE/("last-meridian.webp" if variant%2==0 else "beneath-quiet.webp")
    subprocess.run(["ffmpeg","-v","error","-y","-i",str(source),"-vf",
        f"scale={width}:{height}:force_original_aspect_ratio=increase,crop={width}:{height}",
        "-frames:v","1","-threads","1",str(path)],check=True)
