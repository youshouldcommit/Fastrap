"""Writes THIRD-PARTY.md: every library in Fastrap.exe with its license text. Run after changing dependencies."""
import collections, json, pathlib, re, subprocess

root = pathlib.Path(__file__).resolve().parent.parent
target = 'x86_64-pc-windows-msvc'
meta = json.loads(subprocess.run(['cargo', 'metadata', '--format-version', '1', '--filter-platform', target], cwd=root, capture_output=True, check=True).stdout)
tree = subprocess.run(['cargo', 'tree', '-p', 'fastrap', '-e', 'normal', '--prefix', 'none', '--format', '{p}', '--target', target], cwd=root, capture_output=True, text=True, check=True).stdout
used = {tuple(line.split()[:2]) for line in tree.splitlines() if line}
packages = sorted((p for p in meta['packages'] if (p['name'], 'v' + p['version']) in used and p['source']), key=lambda p: p['name'])

texts, missing = collections.defaultdict(list), []
for p in packages:
    folder = pathlib.Path(p['manifest_path']).parent
    files = sorted(f for f in folder.iterdir() if f.is_file() and re.match(r'(?i)(licen[sc]e|copying|copyright|notice|unlicense)', f.name))
    # Slint is used under its royalty-free license, so the text of its GPL option is not ours to give.
    if not files or 'Slint' in (p['license'] or ''):
        missing.append(p)
    for f in files if 'Slint' not in (p['license'] or '') else []:
        text = '\n'.join(line.rstrip() for line in f.read_text('utf-8', 'replace').strip().splitlines())
        texts[text].append(f"{p['name']} {p['version']}")

# Written by hand, so it is kept.
icons = re.search(r'## Icons\n.*?(?=## Libraries)', (root / 'THIRD-PARTY.md').read_text('utf-8'), re.S)[0].rstrip() + '\n'
out = ['# Third-party software in Fastrap', '',
       'Fastrap is a program of its own. Its ideas come from [Fishstrap](https://github.com/fishstrap/fishstrap) (MIT, Copyright (c) 2025 returnrqt)',
       'and [Bloxstrap](https://github.com/bloxstraplabs/bloxstrap) (MIT, Copyright (c) 2022 pizzaboxer).', '',
       'The interface is made with [Slint](https://slint.dev), used under the Slint Royalty-free Desktop, Mobile, and Web Applications License 2.0.', '',
       icons, '## Libraries', '', '| Library | License |', '|---|---|']
out += [f"| [{p['name']}]({p['repository'] or 'https://crates.io/crates/' + p['name']}) {p['version']} | {p['license'] or 'see below'} |" for p in packages]
out += ['', 'These carry no license file of their own; the name in the table is what they declare: ' + ', '.join(p['name'] for p in missing if 'Slint' not in (p['license'] or '')) + '.', '', '## License texts', '']
for text, names in sorted(texts.items(), key=lambda t: t[1][0]):
    out += ['### ' + ', '.join(names), '', '```text', text.replace('```', "'''"), '```', '']
(root / 'THIRD-PARTY.md').write_text('\n'.join(out), 'utf-8', newline='\n')
print(len(packages), 'libraries,', len(texts), 'texts,', len(missing), 'without a file')
