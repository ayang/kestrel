#!/usr/bin/env python3
"""Example Kestrel Script Filter.

The engine runs this file once per keyword activation, then filters the returned
items locally as the user types. Output uses the Alfred Script Filter JSON shape.
"""

import json


def build_items():
    return [
        {
            "uid": "world",
            "title": "Hello, world!",
            "subtitle": "A classic greeting",
            "arg": "Hello, world!",
        },
        {
            "uid": "kestrel",
            "title": "Hello from Kestrel",
            "subtitle": "A fast, local-first launcher",
            "arg": "Hello from Kestrel!",
        },
        {
            "uid": "chinese",
            "title": "你好，世界！",
            "subtitle": "Unicode results and CJK fonts are first-class",
            "arg": "你好，世界！",
        },
        {
            "uid": "morning",
            "title": "Good morning",
            "subtitle": "A cheerful start to the day",
            "arg": "Good morning!",
        },
        {
            "uid": "thanks",
            "title": "Thank you",
            "subtitle": "Say it like you mean it",
            "arg": "Thank you!",
        },
    ]


print(
    json.dumps(
        {
            "items": build_items(),
            "variables": {"hello_plugin": "1"},
        },
        ensure_ascii=False,
    )
)
