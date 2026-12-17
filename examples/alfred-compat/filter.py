#!/usr/bin/env python3
"""Tiny Alfred Script Filter used by the compatibility sample."""

import json
import sys


FRUITS = [
    ("Apple", "Crisp and sweet"),
    ("Apricot", "Small, golden stone fruit"),
    ("Banana", "A portable energy snack"),
    ("Blueberry", "A handful of antioxidants"),
    ("Cherry", "Sweet with a tart edge"),
    ("Dragon fruit", "Dramatic and mild"),
    ("Kiwi", "Bright green and tangy"),
    ("Lychee", "Floral and juicy"),
    ("Mango", "Tropical and fragrant"),
    ("Orange", "Citrus sunshine"),
    ("Strawberry", "Sweet, bright and fragrant"),
    ("Watermelon", "Summer in a slice"),
]


def main() -> None:
    query = " ".join(sys.argv[1:]).strip().lower()
    items = []
    for name, note in FRUITS:
        if query and query not in name.lower() and not all(
            part in name.lower() for part in query.split()
        ):
            continue
        items.append(
            {
                "uid": name.lower().replace(" ", "-"),
                "title": name,
                "subtitle": note,
                "arg": name,
                "valid": True,
                "autocomplete": name,
            }
        )
    print(json.dumps({"items": items}, ensure_ascii=False))


if __name__ == "__main__":
    main()
