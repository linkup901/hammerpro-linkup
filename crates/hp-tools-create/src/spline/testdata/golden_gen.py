"""Golden data for the CSEET Combine cable port.

Runs Isa's reference functions (rounded_floor, fillet, lift_crossings, dense, mesh) unchanged, extracted
by source from the reference modules (read only), on cp_cable_routes.json, exactly as cp_cables.py
chains them. Writes golden.json.
Usage: py -V:3.13 golden_gen.py <routing.py> <build_network.py> <build.py> <routes.json> <out.json>
"""
import ast, json, math, sys, tempfile
from pathlib import Path
import numpy as np
from scipy.spatial import cKDTree
from scipy.ndimage import maximum_filter1d, gaussian_filter1d


def extract(path, names, env):
    tree = ast.parse(Path(path).read_text())
    code = [n for n in tree.body if isinstance(n, ast.FunctionDef) and n.name in names]
    assert {n.name for n in code} == set(names), (path, names)
    exec(compile(ast.Module(body=code, type_ignores=[]), str(path), 'exec'), env)


routing, network, build, routes_path, out = sys.argv[1:6]
env = dict(np=np, math=math, cKDTree=cKDTree, maximum_filter1d=maximum_filter1d, gaussian_filter1d=gaussian_filter1d)
extract(routing, ['crosses', 'rounded_floor'], env)
extract(network, ['dense', 'fillet', 'lift_crossings'], env)
tmp = Path(tempfile.mkdtemp(prefix='cable_golden_'))
env.update(R=tmp, NS='golden')
extract(build, ['mesh'], env)

routes = json.loads(Path(routes_path).read_text())
previous = {}
result = []
air_meshed = 0
air = [r for r in routes if r['surface'] != 'floor']
SHORT_AIR = min(air, key=lambda r: sum(np.linalg.norm(np.diff(np.array(r['guides'], float), axis=0), axis=1)))['name']
for k, r in enumerate(routes):
    g = np.array(r['guides'], float); O = np.array(r['origin'], float)
    entry = dict(name=r['name'], surface=r['surface'])
    if r['surface'] == 'floor':
        fz = r['floor_z']; rr = dict(r); rr['guides'] = (g - [0, 0, fz]).tolist()
        p0, stats = env['rounded_floor'](rr)
        entry['floor'] = (p0 + [0, 0, fz]).tolist()
        entry['wave_used'] = stats['wave_amplitude']
        prev = previous.setdefault(fz, [])
        p = env['lift_crossings'](p0, r['radius'], prev); prev.append((p, r['radius']))
        p = p + [0, 0, fz]
    else:
        p = env['fillet'](r['guides'], r.get('sag', 10))
    entry['path'] = np.asarray(p).tolist()
    want = k < 3 or r['name'] == SHORT_AIR
    if want:
        if r['surface'] != 'floor': air_meshed += 1
        tris = env['mesh'](r['name'], p - O, r['radius'])
        lines = (tmp / (r['name'] + '.smd')).read_text().splitlines()
        i = lines.index('triangles') + 1; verts = []
        while lines[i] != 'end':
            for j in range(1, 4):
                f = lines[i + j].split(); verts.append([float(x) for x in f[1:9]])
            i += 4
        entry['tris'] = tris; entry['mesh'] = verts
    result.append(entry)
def rnd(x):
    return [rnd(v) for v in x] if isinstance(x, list) else (round(x, 5) if isinstance(x, float) else x)
Path(out).write_text(json.dumps([{k: rnd(v) for k, v in e.items()} for e in result], separators=(',', ':')))
print('golden', len(result), sum('mesh' in e for e in result))

