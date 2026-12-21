"""Check the actual offscreen images and the mapping from model addresses to frames."""

from collections import defaultdict
from concurrent.futures import ThreadPoolExecutor

from PIL import Image, ImageChops, ImageStat


def check_image(path, isolated):
    with Image.open(path) as source:
        image = source.convert("L")
    w, h = image.size
    histogram = image.histogram()
    if (sum(histogram[10:]) < w * h * .002 or sum(histogram[250:]) > w * h * .75
            or ImageStat.Stat(image).stddev[0] < 2):
        raise ValueError(f"Blank or washed-out frame: {path}")
    if isolated:
        # Isolate hides the floor. A real silhouette with a dark margin must
        # remain when there are no neighbors, labels or selection outlines.
        x0, y0, x1, y1 = image.point(lambda p: 255 if p > 10 else 0).getbbox()
        if (x0 == 0 or y0 == 0 or x1 == w or y1 == h or x1 - x0 < .02 * w
                or y1 - y0 < .02 * h or sum(histogram[:4]) < .08 * w * h):
            raise ValueError(f"Clipped or undersized isolated component: {path}")
    else:
        # The floor alone has lighting gradients and a horizon. Require
        # horizontal contrast as well, so an empty floor cannot pass.
        delta = ImageChops.difference(image.crop((1, 0, w, h)), image.crop((0, 0, w - 1, h)))
        if sum(delta.histogram()[15:]) < 100:
            raise ValueError(f"No discernible assembly in {path}")


def verify(directory, cases):
    expected = {c["design"].replace("/", "--") + ".jsonl": c["windows"] for c in cases}
    windows = defaultdict(set)
    singles = set()
    rows = (directory / "frames.tsv").read_text().splitlines()
    for row in rows:
        name, assembly, single, scope, offset, role, address = row.split("\t")
        if not address or int(offset) < 0:
            raise ValueError(f"Invalid component mapping: {row}")
        windows[name].add(int(assembly))
        singles.add(int(single))
    if {k: len(v) for k, v in windows.items()} != expected:
        raise ValueError(f"Missing or unexpected design windows in {directory}")
    assemblies = set.union(*windows.values())
    if assemblies & singles or len(assemblies) != sum(expected.values()):
        raise ValueError(f"Reused assembly image in {directory}")
    images = {directory / f"{i:05d}.png": i in singles for i in assemblies | singles}
    if set(directory.glob("*.png")) != images.keys():
        raise ValueError(f"Missing or unexpected GPU capture in {directory}")
    with ThreadPoolExecutor(max_workers=8) as pool:
        list(pool.map(check_image, images.keys(), images.values()))
    print(f"Verified {len(assemblies)} assemblies and {len(singles)} isolated views "
          f"for {len(rows)} component appearances.")
