#!/usr/bin/env python3
"""Writes the CAD reference corpus: tests/cad-corpus/NN-name.json timelines and
tests/cad-corpus/expected.json with each part's hand-computed volume (mm³, all
bodies), one edit of an early feature (a parameter driving the first sketch or
the first extrude) and the volume after it. Run from the repository root."""
import json
import math
import os

PI = math.pi
OUT = 'tests/cad-corpus'


class Sk:
    """A sketch on `plane` built from parametric rectangles and circles."""

    def __init__(self, plane='xy'):
        self.plane, self.points, self.curves, self.cons, self.dims, self.constr = plane, [], [], [], {}, []

    def _p(self, x, y):
        self.points.append([x, y])
        return len(self.points) - 1

    def _dim(self, c, expr):
        if isinstance(expr, str):
            self.dims[str(len(self.cons))] = expr
        self.cons.append(c)

    def rect(self, x0, y0, w, h, wv, hv):
        """Corner fixed at (x0, y0); width and height are `w`/`h` (an expression or a
        number), `wv`/`hv` their nominal values. Curves: 0 bottom, 1 right, 2 top, 3 left."""
        p = [self._p(x0, y0), self._p(x0 + wv, y0), self._p(x0 + wv, y0 + hv), self._p(x0, y0 + hv)]
        c0 = len(self.curves)
        for i in range(4):
            self.curves.append({'kind': 'line', 'a': p[i], 'b': p[(i + 1) % 4]})
        self.cons += [{'kind': 'fix', 'p': p[0], 'x': x0, 'y': y0},
                      {'kind': 'horizontal', 'line': c0}, {'kind': 'vertical', 'line': c0 + 1},
                      {'kind': 'horizontal', 'line': c0 + 2}, {'kind': 'vertical', 'line': c0 + 3}]
        self._dim({'kind': 'distance', 'p': p[0], 'q': p[1], 'd': wv}, w)
        self._dim({'kind': 'distance', 'p': p[1], 'q': p[2], 'd': hv}, h)
        return self

    def circle(self, x, y, r):
        c = self._p(x, y)
        self.curves.append({'kind': 'circle', 'center': c, 'r': r})
        self.cons += [{'kind': 'fix', 'p': c, 'x': x, 'y': y}, {'kind': 'radius', 'curve': len(self.curves) - 1, 'r': r}]
        return self

    def axis_y(self):
        """A construction line on the sketch's v axis (curve index for revolves)."""
        a, b = self._p(0, -50), self._p(0, 50)
        self.cons += [{'kind': 'fix', 'p': a, 'x': 0, 'y': -50}, {'kind': 'fix', 'p': b, 'x': 0, 'y': 50}]
        self.constr.append(len(self.curves))
        self.curves.append({'kind': 'line', 'a': a, 'b': b})
        return self

    def json(self):
        return {'kind': 'sketch', 'plane': self.plane, 'dims': self.dims,
                'sketch': {'points': self.points, 'curves': self.curves, 'constraints': self.cons, 'construction': self.constr}}


def ext(profile, d, op='new', sym=False):
    return {'kind': 'extrude', 'profile': profile, 'distance': d, 'symmetric': sym, 'op': op}


def rev(profile, axis, angle, op='new'):
    return {'kind': 'revolve', 'profile': profile, 'axis': axis, 'angle': angle, 'op': op}


def lat(f, curve, at):
    return {'feature': f, 'generator': {'kind': 'lateral', 'curve': curve}, 'centroid': at}


def cap(f, curve, end, at=None):
    r = {'feature': f, 'generator': {'kind': 'cap_edge', 'curve': curve, 'end': end}}
    if at:
        r['centroid'] = at
    return r


def datum(offset, base='xy'):
    return {'kind': 'datum_plane', 'base': base, 'offset': offset}


F = (4 - PI) / 4  # a fillet of radius r takes F·r² per unit length (r² − πr²/4)
parts = []


def part(name, params, features, volume, edit):
    """`volume(**params)` in mm³; `edit` = (param, new value in mm or deg)."""
    parts.append((name, params, features, volume, edit))


def block(w='w', d='d'):
    return Sk().rect(0, 0, w, d, 40, 20).json()


P = {'w': 40, 'd': 20, 'h': 10}
part('block', P, [('s1', block()), ('pad', ext('s1', 'h'))], lambda w, d, h: w * d * h, ('w', 50))
part('plate-hole', P, [('s1', block()), ('pad', ext('s1', 'h')), ('s2', Sk().circle(10, 10, 4).json()), ('hole', ext('s2', 'h', 'cut'))],
     lambda w, d, h: w * d * h - PI * 16 * h, ('h', 12))
part('hole-row', {'w': 100, 'd': 20, 'h': 5},
     [('s1', Sk().rect(0, 0, 'w', 'd', 100, 20).json()), ('pad', ext('s1', 'h')), ('s2', Sk().circle(10, 10, 2).json()),
      ('hole', ext('s2', 'h', 'cut')), ('row', {'kind': 'linear_pattern', 'features': ['hole'], 'dir': [1, 0, 0], 'count': 4, 'spacing': '20 mm'})],
     lambda w, d, h: w * d * h - 4 * PI * 4 * h, ('h', 8))
part('blind-hole', P, [('s1', block()), ('pad', ext('s1', 'h')), ('s2', Sk().circle(10, 10, 3).json()), ('hole', ext('s2', '4 mm', 'cut'))],
     lambda w, d, h: w * d * h - PI * 9 * 4, ('w', 48))
part('symmetric-pad', P, [('s1', block()), ('pad', ext('s1', 'h', sym=True))], lambda w, d, h: w * d * h, ('h', 14))
part('negative-pad', P, [('s1', block()), ('pad', ext('s1', '-h'))], lambda w, d, h: w * d * h, ('d', 25))
part('boss-on-datum', P,
     [('s1', block()), ('pad', ext('s1', 'h')), ('top', datum('h')), ('s2', Sk({'datum': 'top'}).circle(20, 10, 5).json()), ('boss', ext('s2', '6 mm', 'fuse'))],
     lambda w, d, h: w * d * h + PI * 25 * 6, ('h', 15))
part('pocket-on-datum', P,
     [('s1', block()), ('pad', ext('s1', 'h')), ('top', datum('h')), ('s2', Sk({'datum': 'top'}).rect(5, 5, 10, 6, 10, 6).json()), ('pocket', ext('s2', '-3 mm', 'cut'))],
     lambda w, d, h: w * d * h - 180, ('h', 8))
R = {'w': 5, 'd': 8}
part('ring', R, [('s1', Sk().rect(5, 0, 'w', 'd', 5, 8).axis_y().json()), ('ring', rev('s1', 4, '360 deg'))],
     lambda w, d: PI * ((5 + w) ** 2 - 25) * d, ('w', 7))
part('quarter-ring', R, [('s1', Sk().rect(5, 0, 'w', 'd', 5, 8).axis_y().json()), ('ring', rev('s1', 4, '90 deg'))],
     lambda w, d: PI * ((5 + w) ** 2 - 25) * d / 4, ('d', 12))
part('ring-angle', {'w': 5, 'd': 8, 'a': 180}, [('s1', Sk().rect(5, 0, 'w', 'd', 5, 8).axis_y().json()), ('ring', rev('s1', 4, 'a'))],
     lambda w, d, a: PI * ((5 + w) ** 2 - 25) * d * a / 360, ('a', 270))
part('disk-holes', {'h': 5},
     [('s1', Sk().circle(0, 0, 30).json()), ('disk', ext('s1', 'h')), ('s2', Sk().circle(20, 0, 3).json()), ('hole', ext('s2', 'h', 'cut')),
      ('ring', {'kind': 'circular_pattern', 'features': ['hole'], 'origin': [0, 0, 0], 'axis': [0, 0, 1], 'count': 6, 'angle': '360 deg'})],
     lambda h: PI * 900 * h - 6 * PI * 9 * h, ('h', 7))
part('fillet-corner', P, [('s1', block()), ('pad', ext('s1', 'h')), ('round', {'kind': 'fillet', 'radius': '2 mm', 'edges': [lat('pad', 1, [40, 0, 5])]})],
     lambda w, d, h: w * d * h - F * 4 * h, ('w', 46))
part('fillet-four', P,
     [('s1', block()), ('pad', ext('s1', 'h')),
      ('round', {'kind': 'fillet', 'radius': '2 mm', 'edges': [lat('pad', 0, [0, 0, 5]), lat('pad', 1, [40, 0, 5]), lat('pad', 2, [40, 20, 5]), lat('pad', 3, [0, 20, 5])]})],
     lambda w, d, h: w * d * h - 4 * F * 4 * h, ('d', 24))
part('fillet-top-edge', P, [('s1', block()), ('pad', ext('s1', 'h')), ('round', {'kind': 'fillet', 'radius': '2 mm', 'edges': [cap('pad', 0, True)]})],
     lambda w, d, h: w * d * h - F * 4 * w, ('w', 55))
part('chamfer-top-edge', P, [('s1', block()), ('pad', ext('s1', 'h')), ('bevel', {'kind': 'chamfer', 'distance': '1 mm', 'edges': [cap('pad', 2, True)]})],
     lambda w, d, h: w * d * h - 0.5 * w, ('w', 52))
part('chamfer-bottom-edge', P, [('s1', block()), ('pad', ext('s1', 'h')), ('bevel', {'kind': 'chamfer', 'distance': '1.5 mm', 'edges': [cap('pad', 1, False)]})],
     lambda w, d, h: w * d * h - 1.125 * d, ('d', 26))
part('chamfer-vertical', P, [('s1', block()), ('pad', ext('s1', 'h')), ('bevel', {'kind': 'chamfer', 'distance': '1 mm', 'edges': [lat('pad', 3, [0, 20, 5])]})],
     lambda w, d, h: w * d * h - 0.5 * h, ('h', 13))
part('fillet-after-hole', P,
     [('s1', block()), ('pad', ext('s1', 'h')), ('s2', Sk().circle(10, 10, 3).json()), ('hole', ext('s2', 'h', 'cut')),
      ('round', {'kind': 'fillet', 'radius': '2 mm', 'edges': [lat('pad', 2, [40, 20, 5])]})],
     lambda w, d, h: w * d * h - PI * 9 * h - F * 4 * h, ('w', 45))
part('fillet-split-edge', P,
     [('s1', block()), ('pad', ext('s1', 'h')), ('top', datum('h')), ('s2', Sk({'datum': 'top'}).rect(18, 0, 4, 'd', 4, 20).json()), ('slot', ext('s2', '-3 mm', 'cut')),
      ('round', {'kind': 'fillet', 'radius': '2 mm', 'edges': [cap('pad', 0, True, [32, 0, 10])]})],
     lambda w, d, h: w * d * h - 4 * d * 3 - F * 4 * (w - 22), ('w', 50))
M = {'w': 60, 'd': 30, 'h': 5}
part('mirror-boss', M,
     [('s1', Sk().rect(-30, -15, 'w', 'd', 60, 30).json()), ('pad', ext('s1', 'h')), ('top', datum('h')), ('s2', Sk({'datum': 'top'}).circle(20, 0, 4).json()),
      ('boss', ext('s2', '8 mm', 'fuse')), ('twin', {'kind': 'mirror', 'features': ['boss'], 'plane': 'yz'})],
     lambda w, d, h: w * d * h + 2 * PI * 16 * 8, ('w', 70))
part('mirror-hole', M,
     [('s1', Sk().rect(-30, -15, 'w', 'd', 60, 30).json()), ('pad', ext('s1', 'h')), ('s2', Sk().circle(15, 0, 3).json()),
      ('hole', ext('s2', 'h', 'cut')), ('twin', {'kind': 'mirror', 'features': ['hole'], 'plane': 'yz'})],
     lambda w, d, h: w * d * h - 2 * PI * 9 * h, ('h', 9))
part('boss-row', {'w': 60, 'd': 20, 'h': 4},
     [('s1', Sk().rect(0, 0, 'w', 'd', 60, 20).json()), ('pad', ext('s1', 'h')), ('top', datum('h')), ('s2', Sk({'datum': 'top'}).circle(10, 10, 3).json()),
      ('boss', ext('s2', '5 mm', 'fuse')), ('row', {'kind': 'linear_pattern', 'features': ['boss'], 'dir': [1, 0, 0], 'count': 3, 'spacing': '15 mm'})],
     lambda w, d, h: w * d * h + 3 * PI * 9 * 5, ('h', 6))
part('fuse-disjoint', P,
     [('s1', block()), ('a', ext('s1', 'h')), ('s2', Sk().rect(50, 0, 20, 20, 20, 20).json()), ('b', ext('s2', '10 mm')),
      ('join', {'kind': 'boolean', 'target': 'a', 'tools': ['b'], 'op': 'fuse'})],
     lambda w, d, h: w * d * h + 4000, ('w', 45))
part('fuse-overlap', P,
     [('s1', block()), ('a', ext('s1', 'h')), ('s2', Sk().rect(30, 5, 20, 10, 20, 10).json()), ('b', ext('s2', '10 mm')),
      ('join', {'kind': 'boolean', 'target': 'a', 'tools': ['b'], 'op': 'fuse'})],
     lambda w, d, h: w * d * h + 2000 - (w - 30) * 10 * min(h, 10), ('w', 45))
part('cut-body', P,
     [('s1', block()), ('a', ext('s1', 'h')), ('s2', Sk().circle(20, 10, 5).json()), ('b', ext('s2', 'h')),
      ('drill', {'kind': 'boolean', 'target': 'a', 'tools': ['b'], 'op': 'cut'})],
     lambda w, d, h: w * d * h - PI * 25 * h, ('h', 12))
part('param-expressions', {'t': 5},
     [('s1', Sk().rect(0, 0, '2 * t + 30 mm', '20 mm', 40, 20).json()), ('pad', ext('s1', 't'))],
     lambda t: (2 * t + 30) * 20 * t, ('t', 6))
part('grooved-shaft', {'d': 20},
     [('s1', Sk().rect(0, 0, '10 mm', 'd', 10, 20).axis_y().json()), ('shaft', rev('s1', 4, '360 deg')),
      ('s2', Sk().rect(8, 8, 2, 4, 2, 4).axis_y().json()), ('groove', rev('s2', 4, '360 deg', 'cut'))],
     lambda d: PI * 100 * d - PI * (100 - 64) * 4, ('d', 25))
part('island-in-hole', {'w': 40, 'd': 30, 'h': 6},
     [('s1', Sk().rect(0, 0, 'w', 'd', 40, 30).circle(20, 15, 8).circle(20, 15, 3).json()), ('pad', ext('s1', 'h'))],
     lambda w, d, h: w * d * h - PI * 64 * h + PI * 9 * h, ('h', 9))
part('fillet-and-chamfer', P,
     [('s1', block()), ('pad', ext('s1', 'h')),
      ('round', {'kind': 'fillet', 'radius': '2 mm', 'edges': [lat('pad', 1, [40, 0, 5])]}),
      ('bevel', {'kind': 'chamfer', 'distance': '1 mm', 'edges': [cap('pad', 3, True)]})],
     lambda w, d, h: w * d * h - F * 4 * h - 0.5 * d, ('w', 47))

assert len(parts) == 30, len(parts)
os.makedirs(OUT, exist_ok=True)
expected = {}
for i, (name, params, features, volume, (ep, ev)) in enumerate(parts, 1):
    unit = lambda k, v: f'{v} deg' if k == 'a' else f'{v} mm'
    timeline = {'params': {'exprs': {k: unit(k, v) for k, v in params.items()}},
                'features': [dict(f, id=fid) for fid, f in features]}
    file = f'{i:02d}-{name}.json'
    with open(f'{OUT}/{file}', 'w') as f:
        json.dump(timeline, f, indent=1)
        f.write('\n')
    expected[file] = {'volume': round(volume(**params), 6), 'edit': {ep: unit(ep, ev)},
                      'edited_volume': round(volume(**dict(params, **{ep: ev})), 6)}
with open(f'{OUT}/expected.json', 'w') as f:
    json.dump(expected, f, indent=1)
    f.write('\n')
print(f'wrote {len(parts)} parts to {OUT}')
