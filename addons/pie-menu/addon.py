# Three pies. The items are the names of shortcuts, "brush:Name" or "addon/command"; the list
# is in guide.html. AniNim reads this without running the file: plain values only.
addon = {
    "id": "pie-menu",
    "name": "Pies",
    "version": "1.0",
    "author": "AniNim",
    "description": "Hold a key, move towards a command and let go. Tools on Q, view and playback on W, drawings and layers on Shift Q. Every pie can be changed.",
    "menus": [
        {
            "id": "tools",
            "name": "Tools",
            "key": "Q",
            "hint": "The tools used most",
            "items": ["ToolBrush", "ToolFill", "ToolSelect", "ToolRgbPicker", "ToolAnimate", "ToolGeometric", "ToolPaintBrush", "ToolEraser"],
        },
        {
            "id": "view",
            "name": "View and playback",
            "key": "W",
            "hint": "What the viewport shows, and playback",
            "items": ["Play", "Onion", "NextKey", "Effects", "Fit", "Flip", "PrevKey", "CameraView"],
        },
        {
            "id": "drawings",
            "name": "Drawings and layers",
            "key": "Shift + Q",
            "hint": "What is done most in the timeline",
            "items": ["NewDrawing", "Duplicate", "Loop", "Reverse", "Delete", "NewLayer", "GroupLayers", "NewVectorLayer"],
        },
    ],
}
