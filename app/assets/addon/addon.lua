-- What the addon holds.
addon = {
    id = "ADDON_ID",
    name = "ADDON_NAME",
    version = "1.0",
    author = "",
    description = "What it does, in a sentence.",
    effects = {
        {
            id = "stripes",
            name = "Stripes",
            file = "effect.wgsl",
            hint = "Darkens the drawing in slanted stripes.",
            reach = {},
            params = {
                { id = "size", name = "Size", default = 12, min = 2, max = 100 },
                { id = "angle", name = "Angle", default = 45, min = -180, max = 180 },
                { id = "amount", name = "Amount", default = 0.4, min = 0, max = 1 },
            },
        },
    },
    commands = {
        {
            id = "slide-in",
            name = "Slide in",
            run = "slide_in",
            hint = "The selected layers arrive from the left, one after the other.",
            params = {
                { id = "distance", name = "Distance", default = 600, min = 0, max = 3000 },
                { id = "frames", name = "Frames", default = 12, min = 1, max = 120, whole = true },
                { id = "delay", name = "Delay between layers", default = 3, min = 0, max = 48, whole = true },
            },
        },
    },
}

-- Runs once, on the layers selected in the timeline. One Ctrl+Z takes it all back.
function slide_in(param)
    local start = aninim.frame()
    local layers = aninim.selected()
    for _, layer in ipairs(layers) do
        local x = aninim.get(layer, "X", start)
        aninim.key(layer, "X", start, x - param.distance, "cubic", "out")
        aninim.key(layer, "X", start + param.frames, x)
        start = start + param.delay
    end
    print(#layers .. " layer(s) slide in")
end
