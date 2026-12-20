"""Bake the icon's stationary light and distance fields, not animation frames."""

from pathlib import Path
from xml.etree import ElementTree

import numpy as np
from PIL import Image, ImageDraw
from scipy.ndimage import distance_transform_edt, gaussian_filter


HERE = Path(__file__).resolve().parent
ICON = ElementTree.parse(HERE.parent / 'assets/icon.svg')


def polygons(name):
    path = ICON.find(f".//*[@id='{name}']").attrib['d']
    for contour in path.strip().removesuffix('Z').split('Z'):
        yield np.asarray(contour.strip().removeprefix('M').split(), float).reshape(-1, 2)


def mask(name, centre, scale, side):
    image = Image.new('L', (side, side))
    draw = ImageDraw.Draw(image)
    for index, polygon in enumerate(polygons(name)):
        points = (polygon - centre) * scale + side / 2
        draw.polygon(points.flatten().tolist(), fill=0 if name == 'letter' and index else 255)
    return np.asarray(image, dtype=np.float32) / 255


def save(name, *channels):
    data = np.stack(channels, axis=2).clip(0, 255).round().astype('uint8')
    Image.fromarray(data).save(HERE / f'{name}.png')


def frame():
    # Trace each half by distance from the centre of the top edge, not polar angle.
    points = [(0, -181), (143, -181)]
    for controls, end in [
        ([(178, -181), (201, -158), (201, -123)], (201, 75)),
        ([(201, 145), (165, 181), (95, 181)], (-143, 181)),
        ([(-178, 181), (-201, 158), (-201, 123)], (-201, -75)),
        ([(-201, -145), (-165, -181), (-95, -181)], (0, -181)),
    ]:
        t = np.linspace(0, 1, 128)[1:, None]
        v = 1 - t
        a, b, c = np.asarray(controls)
        points.extend(v**3 * points[-1] + 3 * v**2 * t * a + 3 * v * t**2 * b + t**3 * c)
        points.append(end)
    points = np.asarray(points) * .97
    distances = np.r_[0, np.cumsum(np.linalg.norm(np.diff(points, axis=0), axis=1))]
    arc = np.linspace(0, distances[-1], 16000)
    x, y = [np.round(640 + 2 * np.interp(arc, distances, axis)).astype(int) for axis in points.T]
    seed = np.zeros((1280, 1280), dtype=np.float32)
    seed[y, x] = 1
    distance, indices = distance_transform_edt(1 - seed, return_indices=True)
    seed[y, x] = 1 - abs(2 * arc / distances[-1] - 1)
    progress = seed[tuple(indices)]
    face = (7.3 - distance).clip(0, 1)
    shape = Image.new('L', (1280, 1280))
    ImageDraw.Draw(shape).polygon((640 + 2 * points).flatten().tolist(), fill=255)
    inside = np.asarray(shape, dtype=np.float32) / 255
    narrow = 1.65 * gaussian_filter(face, 7 * 2)
    broad = sum(weight * gaussian_filter(face, sigma * 2) for weight, sigma in
                [(1.49, 18), (3.65, 34)])
    glow = narrow + (1 - 0.4 * inside) * broad
    save('frame', 255 * face, 255 * glow, 255 * progress)


def letter():
    face = mask('letter', (256, 256), 2 * .97 / 1.185, 640)
    glow = 0.54 * gaussian_filter(face, 12 * 2)
    save('letter', 255 * face, 255 * glow, 255 * gaussian_filter(face, 4))


def weave():
    face = mask('weave', (352, 335), 512 / 94, 1152)
    distance = distance_transform_edt(face) - distance_transform_edt(1 - face)
    # The sign carries the open crossings through minification and magnification.
    distance -= .5 * np.sign(distance)
    glow = sum(weight * gaussian_filter(face, sigma) for weight, sigma in
               [(.32, 4), (.89, 12), (.21, 27), (.69, 45)])
    save('weave', 128 + distance * 2, 255 * glow, 255 * gaussian_filter(face, 2))


if __name__ == '__main__':
    frame()
    letter()
    weave()
