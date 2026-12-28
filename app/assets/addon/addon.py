import aninim

# What the addon holds. AniNim reads this without running the file: plain values only.
addon = {
    "id": "ADDON_ID",
    "name": "ADDON_NAME",
    "version": "1.0",
    "author": "",
    "description": "What it does, in a sentence.",
    "effects": [
        {
            "id": "stripes",
            "name": "Stripes",
            "file": "effect.wgsl",
            "hint": "Darkens the drawing in slanted stripes.",
            "reach": {},
            "params": [
                {"id": "size", "name": "Size", "default": 12, "min": 2, "max": 100},
                {"id": "angle", "name": "Angle", "default": 45, "min": -180, "max": 180},
                {"id": "amount", "name": "Amount", "default": 0.4, "min": 0, "max": 1},
            ],
        },
    ],
    "commands": [
        {
            "id": "slide-in",
            "name": "Slide in",
            "run": "slide_in",
            "hint": "The selected layers arrive from the left, one after the other.",
            "params": [
                {"id": "distance", "name": "Distance", "default": 600, "min": 0, "max": 3000},
                {"id": "frames", "name": "Frames", "default": 12, "min": 1, "max": 120, "whole": True},
                {"id": "delay", "name": "Delay between layers", "default": 3, "min": 0, "max": 48, "whole": True},
            ],
        },
    ],
}


# Runs once, on the layers selected in the timeline. One Ctrl+Z takes it all back.
def slide_in(param):
    start = aninim.frame()
    layers = aninim.selected()
    for layer in layers:
        x = aninim.get(layer, "X", start)
        aninim.key(layer, "X", start, x - param.distance, "cubic", "out")
        aninim.key(layer, "X", start + param.frames, x)
        start += param.delay
    print(len(layers), "layer(s) slide in")
