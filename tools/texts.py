"""Writes lang/fastrap.pot, the list of every text to translate, and says what each language misses.

The texts come from the settings list, from @tr(...) in the .slint files and from lang/messages.txt.
Run it from the project folder: python tools/texts.py
"""

import glob
import json
import re
import subprocess
import sys

sys.stdout.reconfigure(encoding="utf-8")
texts = {}


def add(text, where, plural=None):
    seen = texts.setdefault(text, {"where": [], "plural": plural})
    if where not in seen["where"]:
        seen["where"].append(where)


def quote(text):
    return '"' + text.replace("\\", "\\\\").replace('"', '\\"').replace("\n", "\\n") + '"'


def unquote(text):
    return re.sub(r"\\(.)", lambda m: "\n" if m[1] == "n" else m[1], text)


def entries(path):
    """Ids in a .po file. The files keep every text on one line."""
    return [unquote(m) for m in re.findall(r'^msgid "(.+)"$', open(path, encoding="utf-8").read(), re.M)]


listed = subprocess.run(
    ["cargo", "test", "-q", "-p", "fastrap-core", "lang::tests::list_setting_texts", "--", "--ignored", "--nocapture"],
    capture_output=True, encoding="utf-8", check=True,
).stdout
for line in listed.splitlines():
    if "TEXT " in line:
        add(*json.loads(line.split("TEXT ", 1)[1]))

for path in sorted(glob.glob("crates/app/ui/*.slint")):
    source = open(path, encoding="utf-8").read()
    name = path.replace("\\", "/").split("/")[-1]
    for one, many in re.findall(r'@tr\("((?:[^"\\]|\\.)*)"(?:\s*\|\s*"((?:[^"\\]|\\.)*)")?', source):
        add(unquote(one), f"In the window ({name})", unquote(many) or None)

where = ""
for line in open("lang/messages.txt", encoding="utf-8").read().splitlines():
    if line.startswith("#"):
        where = line[2:]
    elif line:
        one, _, many = line.partition("|")
        add(one, where, many or None)

out = ['msgid ""', 'msgstr ""', '"Content-Type: text/plain; charset=UTF-8\\n"', ""]
for text, about in texts.items():
    out += [f"#. {w}" for w in about["where"][:3]]
    out.append(f"msgid {quote(text)}")
    if about["plural"]:
        out += [f"msgid_plural {quote(about['plural'])}", 'msgstr[0] ""', 'msgstr[1] ""', ""]
    else:
        out += ['msgstr ""', ""]
open("lang/fastrap.pot", "w", encoding="utf-8", newline="\n").write("\n".join(out))
print(len(texts), "texts")

for path in sorted(glob.glob("lang/*/LC_MESSAGES/fastrap.po")):
    have = set(entries(path))
    for text in texts:
        if text not in have:
            print(path.split("lang")[1].replace("\\", "/").split("/")[1], "misses", quote(text)[:140])
    for text in have - set(texts):
        print(path.split("lang")[1].replace("\\", "/").split("/")[1], "no longer needs", quote(text)[:140])
