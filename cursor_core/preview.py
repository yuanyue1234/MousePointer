from __future__ import annotations

from collections import Counter

from PIL import Image, ImageChops


def _prepare_content(source: Image.Image) -> tuple[Image.Image, tuple[int, int, int, int] | None]:
    alpha = source.getchannel("A")
    alpha_min, alpha_max = alpha.getextrema()
    if alpha_min < alpha_max or alpha_min < 255:
        return source, alpha.getbbox()

    width, height = source.size
    corners = [
        source.getpixel((0, 0)),
        source.getpixel((max(0, width - 1), 0)),
        source.getpixel((0, max(0, height - 1))),
        source.getpixel((max(0, width - 1), max(0, height - 1))),
    ]
    background = Counter(corners).most_common(1)[0][0]
    flat = Image.new("RGBA", source.size, background)
    difference = ImageChops.difference(source, flat).convert("RGB")
    red, green, blue = difference.split()
    mask = ImageChops.lighter(ImageChops.lighter(red, green), blue)
    mask = mask.point(lambda value: 0 if value == 0 else 255)
    prepared = source.copy()
    prepared.putalpha(mask)
    return prepared, mask.getbbox()


def fit_alpha_to_canvas(image: Image.Image, canvas_size: int, padding: int = 18) -> Image.Image:
    source = image.convert("RGBA")
    size = max(1, int(canvas_size))
    inset = max(0, min(int(padding), size // 3))
    source, bounds = _prepare_content(source)
    if not bounds:
        return Image.new("RGBA", (size, size), (0, 0, 0, 0))

    content = source.crop(bounds)
    available = max(1, size - inset * 2)
    scale = min(available / max(1, content.width), available / max(1, content.height))
    target = (
        max(1, round(content.width * scale)),
        max(1, round(content.height * scale)),
    )
    if content.size != target:
        content = content.resize(target, Image.Resampling.LANCZOS)

    canvas = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    position = ((size - content.width) // 2, (size - content.height) // 2)
    canvas.alpha_composite(content, position)
    return canvas
