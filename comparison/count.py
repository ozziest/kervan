"""Line counts per project and part: total lines and code lines (no blanks, no comments).
Rust `#[cfg(test)]` modules are left out (golden keeps unit tests in its source files)."""
import glob, json, re, sys

def lines(path):
    text = open(path).read().splitlines()
    if path.endswith('.rs'):
        for i, line in enumerate(text):
            if line.strip() == '#[cfg(test)]':
                text = text[:i]
                break
    code = [l for l in text if l.strip() and not re.match(r'\s*(//|/\*|\*)', l)]
    return len(text), len(code)

GOLDEN = 'kervan/src'
parts = {
    'kervan': {
        'app': [f for f in glob.glob(f'{GOLDEN}/**/*.rs', recursive=True) if '/schema/' not in f],
        'schema': glob.glob(f'{GOLDEN}/schema/*.rs'),
    },
    'node': {
        'app': [f for f in glob.glob('node/src/**/*.ts', recursive=True) if '/lib/' not in f and not f.endswith('schema.ts')],
        'schema': ['node/src/schema.ts'],
        'kit': glob.glob('node/src/lib/*.ts'),
    },
    'rust': {
        'app': [f for f in glob.glob('rust/src/**/*.rs', recursive=True) if '/kit/' not in f and not f.endswith('schema.rs')],
        'schema': ['rust/src/schema.rs'],
        'kit': glob.glob('rust/src/kit/*.rs'),
    },
}
out = {}
for project, groups in parts.items():
    for part, files in groups.items():
        total = code = 0
        for f in sorted(files):
            t, c = lines(f)
            total += t; code += c
            if '-v' in sys.argv: print(f'{project:7} {part:7} {t:5} {c:5}  {f}')
        out.setdefault(project, {})[part] = {'files': len(files), 'total': total, 'code': code}
print(json.dumps(out, indent=1))
