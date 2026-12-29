"""Makes the overlay's map and list of countries from Natural Earth, which is in the public domain.

Get these from https://github.com/nvkelso/natural-earth-vector (geojson folder) into one folder:
ne_10m_land, ne_10m_minor_islands, ne_10m_lakes, ne_10m_admin_0_countries,
ne_10m_admin_0_map_subunits and ne_10m_populated_places_simple. Then, with numpy and Pillow:
python tools/world.py <that folder>
"""

import json
import sys

import numpy
from PIL import Image, ImageDraw

sys.stdout.reconfigure(encoding="utf-8")
FINE = 12  # Drawn at this many pixels for each degree, then counted.
CELL = FINE // 2  # A cell is half a degree.
NAMES = ["NAME_EN", "NAME_ES", "NAME_PT", "NAME_DE", "NAME_FR", "NAME_PL", "NAME_TR", "NAME_RU", "NAME_JA", "NAME_KO", "NAME_ZH"]

# Everyday names where Natural Earth has the official one. In the order of NAMES.
EVERYDAY = {
    "CN": "China|China|China|China|Chine|Chiny|Çin|Китай|中国|중국|中国",
    "IE": "Ireland|Irlanda|Irlanda|Irland|Irlande|Irlandia|İrlanda|Ирландия|アイルランド|아일랜드|爱尔兰",
    "KP": "North Korea|Corea del Norte|Coreia do Norte|Nordkorea|Corée du Nord|Korea Północna|Kuzey Kore|КНДР|北朝鮮|북한|朝鲜",
    "TW": "Taiwan|Taiwán|Taiwan|Taiwan|Taïwan|Tajwan|Tayvan|Тайвань|台湾|대만|台湾",
    "US": "United States|Estados Unidos|Estados Unidos|USA|États-Unis|USA|ABD|США|アメリカ|미국|美国",
}
# Natural Earth writes Portuguese as in Portugal.
BRAZIL = {
    "AM": "Armênia", "BH": "Bahrein", "BY": "Belarus", "CZ": "Tchéquia", "EE": "Estônia", "FO": "Ilhas Faroé", "IR": "Irã", "KE": "Quênia",
    "KY": "Ilhas Cayman", "LV": "Letônia", "MC": "Mônaco", "MG": "Madagascar", "MK": "Macedônia do Norte", "MU": "Maurício",
    "NC": "Nova Caledônia", "PL": "Polônia", "RO": "Romênia", "SI": "Eslovênia", "VN": "Vietnã", "YE": "Iêmen",
}


def read(name):
    return json.load(open(f"{sys.argv[1]}/{name}.json", encoding="utf-8"))["features"]


def polygons(shape):
    return [shape["coordinates"]] if shape["type"] == "Polygon" else shape["coordinates"]


picture = Image.new("1", (360 * FINE, 180 * FINE))
pen = ImageDraw.Draw(picture)


def fill(name, value, wanted=lambda about: True):
    for feature in read(name):
        if not wanted(feature["properties"]):
            continue
        for rings in polygons(feature["geometry"]):
            for i, ring in enumerate(rings):
                pen.polygon([((p[0] + 180) * FINE, (90 - p[1]) * FINE) for p in ring], fill=value if i == 0 else 1 - value)


fill("ne_10m_land", 1)
fill("ne_10m_minor_islands", 1)
# Only lakes large enough to see.
fill("ne_10m_lakes", 0, lambda about: (about.get("scalerank") or 9) <= 1)
share = numpy.asarray(picture, dtype=float).reshape(360, CELL, 720, CELL).mean(axis=(1, 3))
land = share >= 0.4
# Every town stands on land, also on an island too small to count otherwise.
for town in read("ne_10m_populated_places_simple"):
    lon, lat = town["geometry"]["coordinates"][:2]
    land[min(359, int((90 - lat) * 2)), int((lon + 180) * 2) % 720] = True
open("assets/stage/land.bin", "wb").write(numpy.packbits(land).tobytes())

countries = {}
# The parts of a country that have a code of their own, such as Réunion, only stand in the second file.
for name in ["ne_10m_admin_0_countries", "ne_10m_admin_0_map_subunits"]:
    for feature in read(name):
        about = feature["properties"]
        code = about["ISO_A2_EH"] if about["ISO_A2_EH"] not in ("-99", None) else about["ISO_A2"]
        if code and len(code) == 2 and code.isalpha() and code not in countries and about["NAME_EN"]:
            where = [f"{about['LABEL_Y']:.1f}", f"{about['LABEL_X']:.1f}"]
            countries[code] = [code, *where, *[about.get(n) or about["NAME_EN"] for n in NAMES]]
for code, names in EVERYDAY.items():
    countries[code][3:] = names.split("|")
for code, name in BRAZIL.items():
    countries[code][3 + NAMES.index("NAME_PT")] = name
# Not a country but the United Nations' zone on the Golan Heights.
countries.pop("XD", None)
rows = ["\t".join(countries[code]) for code in sorted(countries)]
open("assets/stage/countries.tsv", "w", encoding="utf-8", newline="\n").write("\n".join(rows) + "\n")
print(len(countries), "countries,", int(land.sum()), "cells of land")
