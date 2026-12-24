#!/usr/bin/env python3
"""Build the public design set that scripts/rebuild-coverage.py measures.

Each design is a SolidCraft command script written here, saved as `.sc` with `solidcraft-cli`,
and checked against a volume worked out by hand. The designs are synthetic, and nothing they
produce is stored in the repository.

    python3 scripts/rebuild-coverage-designs.py --out DIR --solidcraft-cli PATH

`DIR` receives `<name>.sc`, `<name>.json` (the command script), and `expected.json` (volume,
area, box, center of mass, body count, and face count as SolidCraft measures them), which the
coverage script compares real runs with.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
import json
import math
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys

PI = math.pi
RELATIVE = 1e-6
CENTER_MM = 1e-3
MAX_JOBS = 4
TIMEOUT_SECONDS = 120


def cmd(command, **params):
    return {'command': command, 'params': params}


def param(name, expression, unit=None):
    extra = {} if unit is None else {'unit': unit}
    return cmd('parameters.add', name=name, expression=expression, **extra)


def box(length=40, width=30, height=10, name='Block', **extra):
    """A block centred on X and Y and standing on Z 0, unless a center is given."""
    top = height / 2 if isinstance(height, (int, float)) else f'{height} / 2'
    extra.setdefault('center', [0, 0, top])
    return cmd('solid.box', length=length, width=width, height=height, name=name, **extra)


def sketch(name, plane='XY', *draw, **extra):
    """One finished sketch: create, the drawing commands, finish."""
    return [cmd('sketch.create', plane=plane, name=name, **extra), *draw, cmd('sketch.finish')]


def rect(x0, y0, x1, y1):
    return cmd('sketch.rectangle.two_point', p0=[x0, y0], p1=[x1, y1])


def circle(x, y, radius):
    return cmd('sketch.circle.center', center=[x, y], radius=radius)


def extrude(sketch_name, distance, name='Pull', **extra):
    return cmd('solid.extrude', sketch=sketch_name, distance=distance, name=name, **extra)


def frustum(height, lower, upper):
    """A frustum between two similar parallel areas."""
    return height / 3 * (lower + upper + math.sqrt(lower * upper))


def cylinder_volume(radius, height):
    return PI * radius * radius * height


BOX = 40 * 30 * 10
# The quarter circle a fillet of radius 1 leaves out of a square corner.
CORNER = 1 - PI / 4


def composite(*parts):
    """The center of mass of parts given as `(volume, center)`; a removed part is negative."""
    total = sum(volume for volume, _ in parts)
    return [sum(volume * center[axis] for volume, center in parts) / total for axis in range(3)]


def spandrel(radius):
    """The area a fillet takes off a square corner, and its centroid's distance from each side."""
    return CORNER * radius * radius, radius * (10 - 3 * PI) / (12 - 3 * PI)


def variable_round(start_radius, end_radius, length, steps=20000):
    """What a variable round takes off a square edge: `(volume, inset, along)`.

    A ball whose radius grows evenly while touching both faces sweeps out a cone, not a stack
    of quarter circles. With k the growth per mm, the cone through a plane at height h above its
    apex is one shape scaled by h: from each face at 0 to k, the part taken lies below
    y = k(kx + 1) - sqrt(k^2 (kx + 1)^2 - (x - k)^2). `inset` is the centroid's distance from
    each face, and `along` its distance from the start end.
    """
    k = (end_radius - start_radius) / length
    area = moment = 0.0
    for step in range(steps):
        x = (step + 0.5) * k / steps
        rise = k * (k * x + 1)
        y = rise - math.sqrt(max(0.0, rise * rise - (x - k) ** 2))
        area += y * k / steps
        moment += x * y * k / steps
    low, high = start_radius / k, end_radius / k
    volume = area * (high ** 3 - low ** 3) / 3
    height = 0.75 * (high ** 4 - low ** 4) / (high ** 3 - low ** 3)
    return volume, moment / area * height, height - low


def designs():
    """Every design: name to `(commands, volume, relative, center, compare_faces)`.

    The volume in mm3 is worked out by hand: a number, or `(low, high)` where no closed form is
    practical. The center of mass is given where a wrong rebuild could keep the volume, area,
    and box. `compare_faces` marks designs where only the face count shows a missed step.
    """
    out = {}

    def add(name, commands, volume, relative=RELATIVE, center=None, compare_faces=False):
        assert name not in out, name
        out[name] = (commands, volume, relative, center, compare_faces)

    # Sketches, each proven by one extrude.
    add('sketch-constraints', [
        param('L', '40 mm'), param('W', '25 mm'),
        *sketch('Outline', 'XY',
                cmd('sketch.line', points=[[0, 0], [40, 0], [40, 25], [0, 25]], closed=True),
                cmd('sketch.constraint.horizontal', line='l1'),
                cmd('sketch.constraint.vertical', line='l2'),
                cmd('sketch.constraint.horizontal', line='l3'),
                cmd('sketch.constraint.vertical', line='l4'),
                cmd('sketch.dimension', entities=['l1'], value='L'),
                cmd('sketch.dimension', entities=['l2'], value='W'),
                circle(10, 10, 4),
                cmd('sketch.dimension', entities=['c1'], type='diameter', value='8')),
        extrude('Outline', 6),
    ], 40 * 25 * 6 - cylinder_volume(4, 6))
    add('sketch-slot', [
        *sketch('Outline', 'XY',
                cmd('sketch.slot.center_to_center', p0=[0, 0], p1=[20, 0], width=8)),
        extrude('Outline', 5),
    ], (20 * 8 + PI * 4 * 4) * 5)
    add('sketch-ellipse', [
        *sketch('Outline', 'XY', cmd('sketch.ellipse', center=[0, 0], major=[12, 0], minor_radius=7)),
        extrude('Outline', 5),
    ], PI * 12 * 7 * 5)
    add('sketch-spline', [
        *sketch('Outline', 'XY', cmd('sketch.spline.fit_point', periodic=True,
                                     points=[[10, 0], [0, 8], [-10, 0], [0, -8]])),
        extrude('Outline', 5),
        # Each quarter is a cubic with handles halfway along the axes: 0.7625 of 10 by 8.
    ], 4 * 0.7625 * 10 * 8 * 5)
    add('sketch-offset-plane', [
        param('Z', '7 mm'),
        *sketch('Outline', 'XY', circle(0, 0, 9), offset='Z'),
        extrude('Outline', 4),
    ], cylinder_volume(9, 4))
    add('sketch-xz-plane', [
        *sketch('Outline', 'XZ', rect(0, 0, 20, -12)),
        extrude('Outline', 5),
    ], 20 * 12 * 5)
    add('sketch-yz-plane', [
        *sketch('Outline', 'YZ', rect(0, 0, 20, 12)),
        extrude('Outline', 5),
    ], 20 * 12 * 5)
    add('sketch-custom-plane', [
        *sketch('Outline', {'origin': [5, 5, 5], 'x_dir': [1, 0, 0], 'y_dir': [0, 0.6, 0.8]},
                rect(0, 0, 20, 12)),
        extrude('Outline', 5),
    ], 20 * 12 * 5)
    add('plane-construction', [
        cmd('construct.plane.offset', base='XY', offset=8, name='Raised'),
        *sketch('Outline', 'Raised', rect(0, 0, 16, 10)),
        extrude('Outline', 4),
    ], 16 * 10 * 4)

    # Extrude ends and operations.
    square = sketch('Outline', 'XY', rect(0, 0, 20, 20))
    add('extrude-distance', [param('H', '12 mm'), *square, extrude('Outline', 'H')], 400 * 12)
    add('extrude-negative', [*square, extrude('Outline', 7, direction='negative')], 400 * 7)
    add('extrude-symmetric', [
        *square,
        extrude('Outline', 12, direction='symmetric', convention='total_distance'),
    ], 400 * 12)
    add('extrude-two-sides', [*square, extrude('Outline', 8, distance2=3)], 400 * 11)
    add('extrude-start-offset', [*square, extrude('Outline', 6, start_offset=4)], 400 * 6)
    add('extrude-taper', [*square, extrude('Outline', 10, taper=5)],
        frustum(10, 400, (20 + 2 * 10 * math.tan(math.radians(5))) ** 2))
    add('extrude-through-all', [
        box(),
        *sketch('Drill', 'XY', circle(0, 0, 6), offset=10),
        extrude('Drill', 1, operation='cut', direction='negative', through_all=True),
    ], BOX - cylinder_volume(6, 10))
    add('extrude-to-face', [
        box(40, 40, 5, name='Lid', center=[0, 0, 22.5]),
        *sketch('Post', 'XY', circle(0, 0, 6)),
        cmd('solid.extrude', sketch='Post', to=[0, 0, 20], operation='join', name='Post up'),
    ], 40 * 40 * 5 + cylinder_volume(6, 20))
    add('extrude-from-object', [
        box(),
        *sketch('Boss', 'XY', circle(8, 4, 5)),
        cmd('solid.extrude', sketch='Boss', distance=6, operation='join', name='Raise',
            **{'from': [0, 0, 10]}),
    ], BOX + cylinder_volume(5, 6),
        center=composite((BOX, (0, 0, 5)), (cylinder_volume(5, 6), (8, 4, 13))))
    add('extrude-join', [
        box(),
        *sketch('Boss', 'XY', circle(0, 0, 5), offset=10),
        extrude('Boss', 8, operation='join'),
    ], BOX + cylinder_volume(5, 8))
    add('extrude-cut', [
        box(),
        *sketch('Pocket', 'XY', rect(-5, -5, 5, 5), offset=10),
        extrude('Pocket', 4, operation='cut', direction='negative'),
    ], BOX - 10 * 10 * 4)
    add('extrude-intersect', [
        box(),
        *sketch('Keep', 'XY', circle(0, 0, 12)),
        extrude('Keep', 10, operation='intersect'),
    ], cylinder_volume(12, 10))
    add('extrude-thin', [
        *sketch('Ring', 'XY', circle(0, 0, 10)),
        extrude('Ring', 8, thin=True, thickness=1, side='inside'),
    ], (cylinder_volume(10, 8) - cylinder_volume(9, 8)))

    # Revolve.
    profile = sketch('Section', 'XZ', rect(5, 0, 10, -4))
    ring = PI * (10 * 10 - 5 * 5) * 4
    add('revolve-full', [*profile, cmd('solid.revolve', sketch='Section', axis='Z', angle=360,
                                       name='Turn')], ring)
    add('revolve-partial', [*profile, cmd('solid.revolve', sketch='Section', axis='Z', angle=90,
                                          name='Turn')], ring / 4)
    add('revolve-symmetric', [*profile, cmd('solid.revolve', sketch='Section', axis='Z',
                                            angle=120, symmetric=True, name='Turn')], ring / 3)
    add('revolve-two-sides', [*profile, cmd('solid.revolve', sketch='Section', axis='Z',
                                            angle=90, angle2=45, name='Turn')], ring * 135 / 360)

    # Primitives.
    add('box-new', [param('L', '40 mm'), box('L', 30, 10)], BOX)
    add('cylinder-new', [cmd('solid.cylinder', radius=8, height=15, name='Rod')],
        cylinder_volume(8, 15))
    add('cylinder-sideways', [cmd('solid.cylinder', diameter=10, height=20, axis='X',
                                  base=[2, 3, 4], name='Rod')], cylinder_volume(5, 20))
    add('sphere-new', [cmd('solid.sphere', radius=9, center=[1, 2, 3], name='Ball')],
        4 / 3 * PI * 9 ** 3)
    add('torus-new', [cmd('solid.torus', major=20, minor=4, name='Ring')], 2 * PI * PI * 20 * 16)

    # Combine: two boxes that overlap by 10 x 30 x 10.
    pair = [box(), box(name='Other', center=[30, 0, 5], operation='new', body_name='Tool')]
    overlap = 10 * 30 * 10
    for operation, volume in (('join', 2 * BOX - overlap), ('cut', BOX - overlap),
                              ('intersect', overlap)):
        add(f'combine-{operation}', [
            *pair, cmd('solid.combine', target='Body1', tools=['Tool'], operation=operation,
                       name='Merge')], volume)
    add('combine-keep-tools', [
        *pair, cmd('solid.combine', target='Body1', tools=['Tool'], operation='cut',
                   keep_tools=True, name='Merge')], 2 * BOX - overlap)

    # Fillet and chamfer on the four upright edges and a top edge of the block.
    upright = [[20, 15, 5], [-20, 15, 5], [20, -15, 5], [-20, -15, 5]]
    add('fillet-constant', [param('R', '3 mm'), box(),
                            cmd('solid.fillet', edges=upright, radius='R', name='Round')],
        BOX - 4 * CORNER * 9 * 10)
    small, large = spandrel(2), spandrel(4)
    add('fillet-per-edge', [box(), cmd('solid.fillet', edges=upright[:2], radius=2,
                                       edge_radii=[2, 4], tangent_chain=False, name='Round')],
        BOX - (small[0] + large[0]) * 10,
        center=composite((BOX, (0, 0, 5)),
                         (-small[0] * 10, (20 - small[1], 15 - small[1], 5)),
                         (-large[0] * 10, (large[1] - 20, 15 - large[1], 5))))
    # Radii 1 to 9 take 1 mm3 more than the constant radius 5 halfway between them, and the
    # center of mass shows which end is which.
    taken, inset, along = variable_round(1, 9, 10)
    add('fillet-variable', [box(), cmd('solid.fillet', type='variable', edges=upright[:1],
                                       radius=1, radius2=9,
                                       start=[20, 15, 0], name='Round')],
        BOX - taken, center=composite((BOX, (0, 0, 5)),
                                      (-taken, (20 - inset, 15 - inset, along))))
    add('chamfer-equal', [box(), cmd('solid.chamfer', edges=upright, distance=3, name='Bevel')],
        BOX - 4 * 9 / 2 * 10)
    add('chamfer-two-distances', [box(), cmd('solid.chamfer', edges=upright[:1], distance=2,
                                             distance2=5, name='Bevel')], BOX - 2 * 5 / 2 * 10)
    add('chamfer-distance-angle', [box(), cmd('solid.chamfer', edges=upright[:1], distance=3,
                                              angle=30, name='Bevel')],
        BOX - 3 * 3 * math.tan(math.radians(30)) / 2 * 10)

    # Shell and draft.
    add('shell-open-top', [param('T', '2 mm'), box(),
                           cmd('solid.shell', faces=[[0, 0, 10]], thickness='T', name='Hollow')],
        BOX - 36 * 26 * 8)
    add('shell-outside', [box(), cmd('solid.shell', faces=[[0, 0, 10]], thickness=2,
                                     direction='outside', name='Hollow')],
        44 * 34 * 12 - BOX)
    lean = math.tan(math.radians(5))
    # A face leaning about its bottom edge takes a wedge off; two that meet share a pyramid.
    add('draft-one-face', [box(), cmd('solid.draft', faces=[[20, 0, 5]], angle=5, neutral='XY',
                                      name='Lean')], BOX - 30 * 10 * 10 * lean / 2)
    add('draft-four-faces', [
        box(), cmd('solid.draft', faces=[[20, 0, 5], [-20, 0, 5], [0, 15, 5], [0, -15, 5]],
                   angle=5, neutral='XY', name='Lean')],
        BOX - (40 + 30) * 100 * lean + 4 / 3 * 1000 * lean * lean)

    # Holes, all in the top face of the block and away from its middle.
    top = [9, 6, 10]
    bore = cylinder_volume(3, 1)

    def drilled_block(*removed):
        """The center of the block less `(volume, x, y, z)` parts."""
        return composite((BOX, (0, 0, 5)), *((-v, (x, y, z)) for v, x, y, z in removed))

    through = drilled_block((bore * 10, 9, 6, 5))
    add('hole-simple-through', [box(), cmd('solid.hole', position=top, diameter=6, name='Bore')],
        BOX - bore * 10, center=through)
    add('hole-blind', [box(), cmd('solid.hole', position=top, diameter=6, depth=7, name='Bore')],
        BOX - bore * 7, center=drilled_block((bore * 7, 9, 6, 6.5)))
    tip = 3 / math.tan(math.radians(59))
    add('hole-drilled', [box(), cmd('solid.hole', position=top, diameter=6, depth=6,
                                    type='drilled', tip_angle=118, name='Bore')],
        BOX - bore * 6 - bore * tip / 3,
        center=drilled_block((bore * 6, 9, 6, 7), (bore * tip / 3, 9, 6, 4 - tip / 4)))
    add('hole-counterbore', [box(), cmd('solid.hole', position=top, diameter=4,
                                        type='counterbore', cb_diameter=9, cb_depth=3,
                                        name='Bore')],
        BOX - cylinder_volume(4.5, 3) - cylinder_volume(2, 7),
        center=drilled_block((cylinder_volume(4.5, 3), 9, 6, 8.5),
                             (cylinder_volume(2, 7), 9, 6, 3.5)))
    sink = (10 - 4) / 2 / math.tan(math.radians(45))
    cone = frustum(sink, PI * 4, PI * 25)
    depth = sink * (25 + 2 * 5 * 2 + 3 * 4) / (4 * (25 + 5 * 2 + 4))
    add('hole-countersink', [box(), cmd('solid.hole', position=top, diameter=4,
                                        type='countersink', cs_diameter=10, cs_angle=90,
                                        name='Bore')],
        BOX - cone - cylinder_volume(2, 10 - sink),
        center=drilled_block((cone, 9, 6, 10 - depth),
                             (cylinder_volume(2, 10 - sink), 9, 6, (10 - sink) / 2)))
    spot = cylinder_volume(2.5, 10)
    add('hole-sketch-points', [
        box(),
        *sketch('Spots', 'XY', cmd('sketch.point', point=[-10, 3]),
                cmd('sketch.point', point=[12, -6]), offset=10),
        cmd('solid.hole', sketch='Spots', diameter=5, name='Bore'),
    ], BOX - 2 * spot, center=drilled_block((spot, -10, 3, 5), (spot, 12, -6, 5)))
    add('hole-to-face', [box(), cmd('solid.hole', position=top, diameter=6,
                                    to=[0, 0, 0], name='Bore')], BOX - bore * 10,
        center=through)

    # Patterns and mirror of one hole or one boss.
    def pin(x, y):
        return cmd('solid.cylinder', radius=2, height=6, base=[x, y, 10], operation='join',
                   name='Pin')

    post = cylinder_volume(2, 6)

    def pinned_block(*places):
        """The center of the block with a pin standing at each `(x, y)`."""
        return composite((BOX, (0, 0, 5)), *((post, (x, y, 13)) for x, y in places))

    add('pattern-rectangular-one', [
        param('n', '3', ''), box(), pin(-12, 6),
        cmd('solid.pattern.rectangular', features=['Pin'], dir1=[1, 0, 0], count1='n',
            spacing1=12, name='Row')], BOX + 3 * post,
        center=pinned_block((-12, 6), (0, 6), (12, 6)))
    add('pattern-rectangular-two', [
        box(), pin(-12, -8),
        cmd('solid.pattern.rectangular', features=['Pin'], dir1=[1, 0, 0], count1=3,
            spacing1=12, dir2=[0, 1, 0], count2=2, spacing2=16, name='Grid')], BOX + 6 * post)
    add('pattern-rectangular-skip', [
        box(), pin(-14, 5),
        cmd('solid.pattern.rectangular', features=['Pin'], dir1=[1, 0, 0], count1=4,
            spacing1=8, skip=[2], name='Row')], BOX + 3 * post,
        center=pinned_block((-14, 5), (2, 5), (10, 5)))
    add('pattern-circular', [
        box(), pin(10, 0),
        cmd('solid.pattern.circular', features=['Pin'], axis='Z', count=5, name='Ring')],
        BOX + 5 * post)
    add('pattern-circular-partial', [
        box(), pin(10, 0),
        cmd('solid.pattern.circular', features=['Pin'], axis='Z', count=3, angle=120,
            name='Ring')], BOX + 3 * post,
        center=pinned_block(*((10 * math.cos(math.radians(a)), 10 * math.sin(math.radians(a)))
                              for a in (0, 60, 120))))
    add('pattern-path', [
        box(), pin(-12, 6),
        *sketch('Rail', 'XY', cmd('sketch.line', points=[[-12, 6], [12, 6]]), offset=10),
        cmd('solid.pattern.path', features=['Pin'], path_sketch='Rail', path=['l1'], count=3,
            distance=24, name='Row')], BOX + 3 * post,
        center=pinned_block((-12, 6), (0, 6), (12, 6)))
    add('pattern-bodies', [
        box(10, 10, 10),
        cmd('solid.pattern.rectangular', bodies=['Body1'], dir1=[1, 0, 0], count1=3,
            spacing1=20, name='Row')], 3000)
    add('mirror-feature', [
        box(), pin(12, 6),
        cmd('solid.mirror', features=['Pin'], plane='YZ', combine=True, name='Twin')],
        BOX + 2 * post, center=pinned_block((12, 6), (-12, 6)))
    add('mirror-body', [
        box(10, 8, 6, center=[12, 6, 5]),
        cmd('solid.mirror', bodies=['Body1'], plane='YZ', name='Twin')], 2 * 10 * 8 * 6,
        center=[0, 6, 5])

    # Move, split, offset face, delete face.
    add('move-translate', [box(), cmd('solid.move', bodies=['Body1'], translate=[15, 5, 2],
                                      name='Shift')], BOX)
    c, s = math.cos(math.radians(30)), math.sin(math.radians(30))
    add('move-rotate', [box(center=[12, 5, 5]),
                        cmd('solid.move', bodies=['Body1'], axis=[0, 0, 1], angle=30,
                            name='Turn')], BOX, center=[12 * c - 5 * s, 12 * s + 5 * c, 5])
    add('move-copy', [box(), cmd('solid.move', bodies=['Body1'], translate=[50, 0, 0],
                                 copy=True, name='Twin')], 2 * BOX)
    add('split-plane', [box(), cmd('solid.split_body', body='Body1', plane='YZ', name='Halve')],
        BOX)
    add('split-face', [box(), cmd('solid.split_face', faces=[[0, 0, 10]],
                                  plane={'origin': [7, 0, 0], 'normal': [1, 0, 0]},
                                  name='Mark')], BOX, center=[0, 0, 5], compare_faces=True)
    add('offset-face', [box(), cmd('solid.offset_face', faces=[[0, 0, 10]], distance=3,
                                   name='Raise')], 40 * 30 * 13)
    # One of two bevels is healed, so the other shows which face went.
    add('delete-face', [
        box(), cmd('solid.chamfer', edges=upright[:2], distance=3, name='Bevel'),
        cmd('face.delete', faces=[[18.5, 13.5, 5]], name='Heal')], BOX - 3 * 3 / 2 * 10,
        center=composite((BOX, (0, 0, 5)), (-45, (-19, 14, 5))), compare_faces=True)

    # Loft, sweep, coil, thread.
    add('loft-circles', [
        *sketch('Low', 'XY', circle(0, 0, 10)),
        *sketch('High', 'XY', circle(0, 0, 5), offset=12),
        cmd('solid.loft', sections=[{'sketch': 'Low'}, {'sketch': 'High'}], name='Blend')],
        frustum(12, PI * 100, PI * 25))
    add('loft-squares', [
        *sketch('Low', 'XY', rect(-10, -10, 10, 10)),
        *sketch('High', 'XY', rect(-6, -6, 6, 6), offset=9),
        cmd('solid.loft', sections=[{'sketch': 'Low'}, {'sketch': 'High'}], name='Blend')],
        frustum(9, 400, 144))
    add('sweep-straight', [
        *sketch('Section', 'XY', circle(0, 0, 4)),
        *sketch('Path', 'XZ', cmd('sketch.line', points=[[0, 0], [0, -25]])),
        cmd('solid.sweep', sketch='Section', path_sketch='Path', path=['l1'], name='Run')],
        cylinder_volume(4, 25))
    add('sweep-arc', [
        *sketch('Section', 'XY', circle(0, 0, 3)),
        *sketch('Path', 'XZ', cmd('sketch.arc.center_point', center=[20, 0], start=[0, 0],
                                  end=[20, -20], clockwise=False)),
        cmd('solid.sweep', sketch='Section', path_sketch='Path', path=['a1'], name='Run')],
        PI * 9 * (20 * PI / 2))
    add('coil-circular', [
        cmd('solid.coil', diameter=30, pitch=8, revolutions=3, section='circular',
            section_size=3, name='Spring')],
        # Pappus: the section's area times the path of its center, 15 mm from the axis.
        PI * 1.5 ** 2 * 2 * PI * 15 * 3)
    add('coil-square', [
        cmd('solid.coil', diameter=30, pitch=8, revolutions=3, section='square',
            section_size=3, name='Spring')],
        3 * 3 * 2 * PI * 15 * 3)
    add('thread-cosmetic', [
        cmd('solid.cylinder', diameter=10, height=20, name='Rod'),
        cmd('solid.thread', face=[5, 0, 10], designation='M10x1.5', name='Cut')],
        cylinder_volume(5, 20))
    add('thread-modeled', [
        cmd('solid.cylinder', diameter=10, height=20, name='Rod'),
        cmd('solid.thread', face=[5, 0, 10], designation='M10x1.5', modeled=True, name='Cut')],
        # No closed form: near a plain rod of the pitch diameter, 9.026 mm.
        (0.99 * cylinder_volume(4.513, 20), 1.03 * cylinder_volume(4.513, 20)))

    # Mixed parts: several kinds in one timeline, some sharing parameters.
    add('mixed-bracket', [
        param('L', '60 mm'), param('T', '6 mm'),
        *sketch('Base', 'XY', cmd('sketch.rectangle.center', center=[0, 0], corner=[30, 20]),
                cmd('sketch.dimension', entities=['l1'], value='L')),
        extrude('Base', 'T', name='Plate'),
        cmd('solid.fillet', edges=[[30, 20, 3], [-30, 20, 3], [30, -20, 3], [-30, -20, 3]],
            radius=5, name='Corners'),
        cmd('solid.hole', position=[-20, 8, 6], diameter=6, name='Bore'),
        cmd('solid.mirror', features=['Bore'], plane='YZ', name='Twin'),
    ], 60 * 40 * 6 - 4 * CORNER * 25 * 6 - 2 * cylinder_volume(3, 6),
        center=composite((60 * 40 * 6 - 4 * CORNER * 25 * 6, (0, 0, 3)),
                         (-2 * cylinder_volume(3, 6), (0, 8, 3))))
    add('mixed-enclosure', [
        param('H', '20 mm'),
        box(50, 40, 'H'),
        cmd('solid.shell', faces=[[0, 0, 20]], thickness=2, name='Hollow'),
        cmd('solid.cylinder', radius=4, height=12, base=[8, 5, 2], operation='join', name='Boss'),
        cmd('solid.hole', position=[8, 5, 14], diameter=3, depth=8, name='Pilot'),
    ], 50 * 40 * 20 - 46 * 36 * 18 + cylinder_volume(4, 12) - cylinder_volume(1.5, 8),
        center=composite((50 * 40 * 20, (0, 0, 10)), (-46 * 36 * 18, (0, 0, 11)),
                         (cylinder_volume(4, 12), (8, 5, 8)),
                         (-cylinder_volume(1.5, 8), (8, 5, 10))))
    add('mixed-spindle', [
        *sketch('Section', 'XZ', rect(0, 0, 8, -30)),
        cmd('solid.revolve', sketch='Section', axis='Z', angle=360, name='Shaft'),
        cmd('solid.cylinder', radius=15, height=5, operation='join', name='Flange'),
        cmd('solid.cylinder', radius=2, height=5, base=[11, 0, 0], operation='cut', name='Bore'),
        cmd('solid.pattern.circular', features=['Bore'], axis='Z', count=4, name='Ring'),
    ], cylinder_volume(8, 30) + cylinder_volume(15, 5) - cylinder_volume(8, 5)
        - 4 * cylinder_volume(2, 5))

    return out


def curve(command, **params):
    """A sketch drawing command."""
    return cmd(f'sketch.{command}', **params)


def relation(kind, **params):
    return cmd(f'sketch.constraint.{kind}', **params)


def dimension(*entities, value, **extra):
    return cmd('sketch.dimension', entities=list(entities), value=value, **extra)


def outline(points, closed=True):
    return cmd('sketch.line', points=points, closed=closed)


def upright_edges(x0, y0, x1, y1, z):
    """The points at height `z` on the four upright edges of a block."""
    return [[x0, y0, z], [x1, y0, z], [x1, y1, z], [x0, y1, z]]


def ring_volume(area, radius):
    """Pappus: a section of `area` whose centroid runs a full turn at `radius`."""
    return 2 * PI * radius * area


def cap(radius, height):
    """A spherical cap on a circle of `radius`."""
    return PI * height * (3 * radius * radius + height * height) / 6


class Designs(dict):
    """Collects designs by name, in the shape `build` takes."""

    def add(self, name, commands, volume, relative=RELATIVE, center=None, compare_faces=False,
            files=None):
        assert name not in self, name
        self[name] = (commands, volume, relative, center, compare_faces, files or {})


def parameter_designs(out):
    """Parameters with units and formulas that drive several steps."""
    length, width, thick = 2 * 25.4, 25.4, 0.25 * 25.4
    round_, third = thick / 2, length / 4
    out.add('params-units-formulas', [
        param('L', '2 in'), param('W', 'L / 2'), param('T', '0.25 in'), param('R', 'T / 2'),
        param('n', '1 + 2', ''), param('P', 'L / 4'),
        *sketch('Outline', 'XY', rect(0, 0, 10, 10),
                relation('fix', entity='l1.start'),
                dimension('l1', value='L'), dimension('l2', value='W')),
        extrude('Outline', 'T', name='Plate'),
        cmd('solid.fillet', edges=upright_edges(0, 0, length, width, thick / 2), radius='R',
            name='Corners'),
        cmd('solid.hole', position=[10, width / 2, thick], diameter='T', name='Bore'),
        cmd('solid.pattern.rectangular', features=['Bore'], dir1=[1, 0, 0], count1='n',
            spacing1='P', name='Row'),
    ], length * width * thick - 4 * CORNER * round_ ** 2 * thick
        - 3 * cylinder_volume(thick / 2, thick))
    # D = 12, H = min(20, 2^3) = 8, a = 30 mm * cos(60) = 15, m = 2 mm, n = 3.
    out.add('params-functions', [
        param('D', 'sqrt(144) * 1 mm'), param('H', 'min(20 mm, 2 ^ 3 * 1 mm)'),
        param('a', '30 mm * cos(60 deg)'), param('q', 'mod(17, 5) * 1 mm'),
        param('n', 'floor(3.9)', ''),
        cmd('solid.box', length='2 * a', width='a + D', height='H', center=[0, 0, 'H / 2'],
            name='Block'),
        cmd('solid.cylinder', diameter='D', height='H - q', base=['-a / 2', 0, 'H'],
            operation='join', name='Boss'),
        cmd('solid.hole', position=['a / 2', 0, 'H'], diameter='q * 3', depth='H / q', name='Bore'),
        cmd('solid.chamfer', edges=upright_edges(-15, -13.5, 15, 13.5, 4), distance='n * 1 mm',
            name='Bevel'),
    ], 30 * 27 * 8 + cylinder_volume(6, 6) - cylinder_volume(3, 4) - 4 * 9 / 2 * 8)
    out.add('params-document-inches', [
        cmd('document.units', units='in'),
        param('S', '1.5'), param('T', '0.2'),
        cmd('solid.box', length='S', width='S', height='T', center=[0, 0, '0.1 in'], name='Tile'),
        cmd('solid.hole', position=[0, 0, 0.2 * 25.4], diameter='S / 3', name='Bore'),
    ], (1.5 * 25.4) ** 2 * (0.2 * 25.4) - cylinder_volume(0.25 * 25.4, 0.2 * 25.4))
    # One angle drives a revolve and a circular pattern.
    out.add('params-angles', [
        param('A', '360 deg / 8'), param('k', '360 deg / A', ''),
        *sketch('Section', 'XZ', rect(10, 0, 20, -4)),
        cmd('solid.revolve', sketch='Section', axis='Z', angle='6 * A', name='Turn'),
        cmd('solid.cylinder', radius=2, height=5, base=[15, 0, 4], operation='join', name='Pin'),
        cmd('solid.pattern.circular', features=['Pin'], axis='Z', count='k - 2', angle='5 * A',
            name='Ring'),
    ], PI * 300 * 4 * 0.75 + 6 * cylinder_volume(2, 5))


def sketch_designs(out):
    """Sketch constraints, dimensions, shapes, and edits, each proven by an extrude."""
    # An L of legs 30 by 10 and 10 by 25, held by relations and dimensions.
    out.add('sketch-relations', [
        *sketch('Outline', 'XY',
                outline([[0, 0], [31, 0], [31, 9], [11, 9], [11, 26], [0, 26]]),
                relation('fix', entity='l1.start'),
                relation('horizontal', line='l1'),
                relation('perpendicular', a='l1', b='l2'),
                relation('parallel', a='l1', b='l3'),
                relation('parallel', a='l2', b='l4'),
                relation('parallel', a='l3', b='l5'),
                relation('parallel', a='l4', b='l6'),
                dimension('l1', value='30'), dimension('l2', value='10'),
                dimension('l6', value='25'), dimension('l5', value='10'),
                circle(5, 5, 2), circle(20, 5, 3),
                relation('equal', a='c1', b='c2'),
                relation('horizontal', points=['c1.center', 'c2.center']),
                dimension('c1', value='2', type='radius'),
                dimension('origin', 'c1.center', value='5', type='distance_x'),
                dimension('origin', 'c1.center', value='5', type='distance_y'),
                dimension('c1.center', 'c2.center', value='17')),
        extrude('Outline', 4),
    ], (30 * 10 + 10 * 15 - 2 * PI * 4) * 4)
    # A square of side 24 with a hole at its middle, held to the middle of a diagonal.
    out.add('sketch-midpoint-symmetry', [
        *sketch('Outline', 'XY',
                cmd('sketch.line', points=[[0, -14], [0, 14]], construction=True),
                cmd('sketch.rectangle.two_point', p0=[-13, -12], p1=[11, 12]),
                relation('symmetry', a='l2.start', b='l2.end', line='l1'),
                dimension('l2', value='24'), dimension('l3', value='24'),
                cmd('sketch.line', points=['l2.start', 'l3.end'], construction=True),
                circle(1, 1, 3),
                relation('midpoint', point='c1.center', line='l6'),
                circle(2, 2, 6),
                relation('concentric', a='c2', b='c1'),
                dimension('c1', value='6', type='diameter'),
                dimension('c2', value='12', type='diameter')),
        extrude('Outline', 5),
    ], (24 * 24 - PI * 36 + PI * 9) * 5)
    # A 20 by 30 by 36.06 right triangle from an angle and a point-to-line distance.
    out.add('sketch-angle-dimension', [
        *sketch('Outline', 'XY',
                outline([[0, 0], [30, 0], [0, 18]]),
                relation('fix', entity='l1.start'),
                relation('horizontal', line='l1'),
                relation('vertical', line='l3'),
                dimension('l1', value='30'),
                dimension('l1', 'l2', value='30 deg')),
        extrude('Outline', 8),
    ], 30 * 30 * math.tan(math.radians(30)) / 2 * 8)
    # Two circles joined by their outer tangents: equal radii 8, centers 25 apart.
    out.add('sketch-tangent-collinear', [
        *sketch('Outline', 'XY',
                cmd('sketch.line', points=[[0, 8], [25, 8]]),
                cmd('sketch.arc.tangent', start='l1.end', end=[25, -8]),
                cmd('sketch.line', points=['a1.end', [0, -8]]),
                cmd('sketch.arc.tangent', start='l2.end', end='l1.start'),
                relation('horizontal', line='l1'), relation('parallel', a='l1', b='l2'),
                relation('equal', a='a1', b='a2'), relation('tangent', a='l2', b='a2'),
                dimension('a1', value='8', type='radius'), dimension('l1', value='25')),
        extrude('Outline', 6),
    ], (25 * 16 + PI * 64) * 6)
    # A hexagon across 20, a square across 16, a triangle of side 12, a 20 by 5 rectangle
    # along (3, 4), and a 30 by 20 rectangle with corners of radius 4.
    out.add('sketch-polygons', [
        *sketch('Shapes', 'XY', cmd('sketch.polygon.inscribed', center=[0, 0], radius=10, sides=6),
                cmd('sketch.polygon.circumscribed', center=[30, 0], radius=8, sides=4),
                cmd('sketch.polygon.edge', p0=[50, 0], p1=[62, 0], sides=3),
                cmd('sketch.rectangle.three_point', p0=[0, 20], p1=[12, 36], p2=[-4, 23]),
                cmd('sketch.rectangle.rounded', p0=[30, 20], p1=[60, 40], radius=4)),
        extrude('Shapes', 5),
    ], (3 * math.sqrt(3) / 2 * 100 + 16 * 16 + math.sqrt(3) / 4 * 144
        + 20 * 5 + 30 * 20 - 4 * CORNER * 16) * 5)
    # A straight slot, a quarter turn of an arc slot, two circles by points, and a half disc.
    out.add('sketch-slots-arcs', [
        *sketch('Shapes', 'XY',
                cmd('sketch.slot.overall', p0=[0, 0], p1=[28, 0], width=8),
                cmd('sketch.slot.arc_center', center=[60, 0], start=[80, 0], sweep=90, width=8),
                cmd('sketch.circle.two_point', p0=[0, 20], p1=[10, 20]),
                cmd('sketch.circle.three_point', p0=[20, 20], p1=[26, 26], p2=[32, 20]),
                cmd('sketch.line', points=[[30, 40], [50, 40]]),
                cmd('sketch.arc.three_point', start=[50, 40], end=[30, 40], through=[40, 50])),
        extrude('Shapes', 5),
    ], (20 * 8 + PI * 16 + 20 * PI / 2 * 8 + PI * 16 + PI * 25 + PI * 36 + PI * 50) * 5)
    # A rounded and a cut corner, an offset ring, a mirrored circle, and both sketch patterns.
    out.add('sketch-edits', [
        *sketch('Plate', 'XY', rect(0, 0, 30, 20),
                cmd('sketch.fillet', point='l1.end', radius=5),
                cmd('sketch.chamfer.equal_distance', point='l3.end', distance=4)),
        extrude('Plate', 6, name='Plate pull'),
        *sketch('Ring', 'XY', circle(60, 0, 10),
                cmd('sketch.offset', curves=['c1'], distance=3, side=[80, 0])),
        extrude('Ring', 6, name='Ring pull'),
        *sketch('Twins', 'XY', circle(12, -30, 4), cmd('sketch.mirror', entities=['c1'], line='y')),
        extrude('Twins', 6, name='Twin pull'),
        *sketch('Copies', 'XY', circle(0, 50, 2),
                cmd('sketch.pattern.rectangular', entities=['c1'], count=4, spacing=8,
                    count2=2, spacing2=10),
                circle(70, 50, 2),
                cmd('sketch.pattern.circular', entities=['c9'], center=[60, 50], count=5)),
        extrude('Copies', 6, name='Copy pull'),
    ], (600 - CORNER * 25 - 8 + PI * 69 + 2 * PI * 16 + 13 * PI * 4) * 6)
    # The area under a parabola is two thirds of its box: y = 10 - x^2/10, x from -10 to 10.
    out.add('sketch-equation-curve', [
        *sketch('Outline', 'XY',
                cmd('sketch.equation_curve', explicit=True, y='10 - x * x / 10', start=-10,
                    end=10, tolerance=0.001),
                cmd('sketch.line', points=['origin', [10, 0]], construction=True),
                cmd('sketch.line', points=[[-10, 0], [10, 0]])),
        extrude('Outline', 5),
    ], 2 / 3 * 20 * 10 * 5, 1e-3)
    # A conic with rho 0.5 is a parabola: two thirds of the box over the chord. The cubic with
    # control points (0, 0), (0, 12), (20, 12), and (20, 0) holds 0.6 of its box.
    out.add('sketch-conic-spline', [
        *sketch('Conic', 'XY', cmd('sketch.line', points=[[-10, 0], [10, 0]]),
                cmd('sketch.conic', start='l1.start', end='l1.end', apex=[0, 24], rho=0.5)),
        extrude('Conic', 5, name='Conic pull'),
        *sketch('Cubic', 'XY',
                cmd('sketch.spline.control_point', points=[[30, 0], [30, 12], [50, 12], [50, 0]]),
                cmd('sketch.line', points=[[50, 0], [30, 0]])),
        extrude('Cubic', 5, name='Cubic pull'),
    ], (2 / 3 * 20 * 12 + 0.6 * 20 * 12) * 5)
    # The letter I of the built-in font is one bar; only the range can be stated.
    out.add('sketch-text', [
        box(40, 20, 5),
        *sketch('Words', 'XY', cmd('sketch.text', text='HI', at=[-10, -5], height=10),
                offset=5),
        extrude('Words', 2, operation='join', name='Letters'),
    ], (40 * 20 * 5 + 40, 40 * 20 * 5 + 200))
    drawing = ('<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="30mm" '
               'viewBox="0 0 40 30"><rect x="0" y="0" width="40" height="30"/>'
               '<circle cx="12" cy="15" r="5"/></svg>')
    out.add('sketch-imported-svg', [
        cmd('sketch.create', plane='XY', name='Drawing'),
        cmd('sketch.insert_svg', text=drawing),
        cmd('sketch.finish'),
        extrude('Drawing', 4),
    ], (40 * 30 - PI * 25) * 4)
    # A pocket drawn by projecting the top face of a boss onto a higher plane.
    out.add('sketch-projected', [
        box(),
        cmd('solid.cylinder', radius=6, height=5, base=[0, 0, 10], operation='join', name='Boss'),
        *sketch('Copy', 'XY', cmd('sketch.project', refs=[{'edge': [6, 0, 15]}]), offset=20),
        extrude('Copy', 8, operation='cut', direction='negative'),
    ], BOX + cylinder_volume(6, 5) - cylinder_volume(6, 3))


def extent_designs(out):
    """Extrude, revolve, fillet, shell, draft, and hole settings."""
    # A post up to the next face, a wall from one open line, two of three squares picked from a
    # sketch, and a boss made from a face.
    out.add('extrude-settings', [
        box(40, 40, 5, name='Lid', center=[0, 0, 22.5]),
        *sketch('Post', 'XY', circle(0, 0, 6)),
        cmd('solid.extrude', sketch='Post', to_next=True, operation='join', name='Post up'),
        *sketch('Wall', 'XY', cmd('sketch.line', points=[[40, 0], [70, 0]])),
        extrude('Wall', 8, name='Fence', thin=True, thickness=2, side='center'),
        *sketch('Tiles', 'XY', rect(0, 40, 10, 50), rect(20, 40, 30, 50), rect(40, 40, 50, 50)),
        extrude('Tiles', 4, name='Two', profiles=[{'point': [5, 45]}, {'point': [45, 45]}]),
        extrude('Tiles', 6, name='Third', profiles=[{'point': [25, 45]}]),
        cmd('solid.extrude', face=[0, 0, 25], distance=3, operation='join', name='Cap'),
    ], 1600 * 8 + cylinder_volume(6, 20) + 30 * 2 * 8 + 2 * 100 * 4 + 100 * 6)
    # A groove turned out of a rod about a construction line in its own sketch.
    out.add('revolve-groove', [
        cmd('solid.cylinder', radius=10, height=30, name='Rod'),
        *sketch('Groove', 'XZ', rect(8, -10, 12, -15),
                cmd('sketch.line', points=[[0, 0], [0, -30]], construction=True)),
        cmd('solid.revolve', sketch='Groove', axis='l5', angle=360, operation='cut',
            name='Turn'),
    ], cylinder_volume(10, 30) - (cylinder_volume(10, 5) - cylinder_volume(8, 5)))
    # A fillet on the round top edge of a rod, a tangent chain around a plate, a chord fillet of
    # radius 3 on a block, a curvature fillet (same section area), and a chamfered bore.
    rod_area, rod_in = spandrel(3)
    plate_area, plate_in = spandrel(2)
    chain = plate_area * (2 * 20 + 2 * 10) + ring_volume(plate_area, 5 - plate_in)
    out.add('round-edges', [
        cmd('solid.cylinder', radius=10, height=10, name='Rod'),
        cmd('solid.fillet', edges=[[10, 0, 10]], radius=3, name='Rim'),
        *sketch('Plate', 'XY', cmd('sketch.rectangle.rounded', p0=[20, 0], p1=[50, 20], radius=5)),
        extrude('Plate', 10),
        cmd('solid.fillet', edges=[[35, 0, 10]], radius=2, name='Around'),
        box(20, 20, 10, name='Cube', center=[0, 40, 5], operation='new'),
        cmd('solid.fillet', type='chord', edges=[[10, 50, 5]], radius=3 * math.sqrt(2),
            name='Chord'),
        cmd('solid.fillet', type='curvature', edges=[[-10, 50, 5]], radius=3, name='Curvature'),
        cmd('solid.hole', position=[0, 40, 10], diameter=8, name='Bore'),
        cmd('solid.chamfer', edges=[[4, 40, 10]], distance=1, name='Countering'),
    ], cylinder_volume(10, 10) - ring_volume(rod_area, 10 - rod_in)
        + (600 - 4 * CORNER * 25) * 10 - chain
        + 4000 - 2 * CORNER * 9 * 10 - cylinder_volume(4, 10) - ring_volume(0.5, 4 + 1 / 3), 1e-4)
    # A conic fillet with setbacks of 3 and 6 has no short closed form: it lies between the
    # flat cut and the sharp corner.
    out.add('fillet-two-distance', [
        box(),
        cmd('solid.fillet', type='two_distance', edges=[[20, 15, 5]], distance=3, distance2=6,
            name='Conic'),
    ], (BOX - 90, BOX))
    # Rounded upright edges, then a shell with two open faces.
    out.add('shell-rounded', [
        box(),
        cmd('solid.fillet', edges=upright_edges(-20, -15, 20, 15, 5), radius=5, name='Corners'),
        cmd('solid.shell', faces=[[0, 0, 10]], thickness=2, name='Hollow'),
        box(30, 20, 10, name='Tray', center=[50, 0, 5], operation='new'),
        cmd('solid.shell', faces=[[50, 0, 10], [65, 0, 5]], thickness=2, body='Body2',
            name='Open'),
        box(10, 10, 10, name='Shut', center=[0, 40, 5], operation='new'),
        cmd('solid.shell', faces=[], thickness=1, body='Body3', name='Closed'),
    ], (1200 - 4 * CORNER * 25) * 10 - (36 * 26 - 4 * CORNER * 9) * 8
        + 6000 - 28 * 16 * 8 + 1000 - 512)
    # Both halves lean in from the middle: each is a prismatoid.
    lean = 5 * math.tan(math.radians(5))
    ends = (40 - 2 * lean) * (30 - 2 * lean)
    middle = (40 - lean) * (30 - lean)
    out.add('draft-parting', [
        box(),
        cmd('solid.parting_draft', plane={'origin': [0, 0, 5], 'normal': [0, 0, 1]}, angle=5,
            method='shrink', name='Parting'),
    ], 2 * 5 / 6 * (1200 + 4 * middle + ends))
    # A hole placed from two edges, one in a side face, one to the far face, and a tapped one.
    out.add('hole-settings', [
        box(),
        cmd('solid.hole', position=[-10, -5, 10], diameter=5, name='Placed',
            references=[{'edge': [-20, 0, 10], 'distance': 8},
                        {'edge': [0, -15, 10], 'distance': 7}]),
        cmd('solid.hole', position=[20, 5, 5], diameter=4, depth=9, name='Side'),
        cmd('solid.hole', position=[8, -7, 10], diameter=4, to=[0, 0, 0], name='Through'),
        cmd('solid.hole', position=[8, 7, 10], thread='M6x1', depth=8, name='Tapped'),
        # The M6 x 1 tap drill is 5 mm.
    ], BOX - cylinder_volume(2.5, 10) - cylinder_volume(2, 9) - cylinder_volume(2, 10)
        - cylinder_volume(2.5, 8))


def pattern_designs(out):
    """Variable spacing, patterns of patterns, steps on copies, and suppressed steps."""
    post = cylinder_volume(2, 6)

    def pin(x, y, z=10, name='Pin'):
        return cmd('solid.cylinder', radius=2, height=6, base=[x, y, z], operation='join',
                   name=name)

    plate = 80 * 60 * 10
    # A list of gaps, a count over a length, a centered row, and a reversed one with a skip.
    out.add('pattern-spacing', [
        box(80, 60, 10),
        pin(-35, -22),
        cmd('solid.pattern.rectangular', features=['Pin'], dir1=[1, 0, 0], count1=4,
            distance1='count_list', spacing_list1=[8, 14], name='Listed'),
        pin(-35, -8, name='Pin2'),
        cmd('solid.pattern.rectangular', features=['Pin2'], dir1=[1, 0, 0], count1=4,
            distance1='count_extent', extent1=45, name='Extent'),
        pin(0, 8, name='Pin3'),
        cmd('solid.pattern.rectangular', features=['Pin3'], dir1=[1, 0, 0], count1=3,
            spacing1=12, alignment='center', name='Centered'),
        pin(30, 22, name='Pin4'),
        cmd('solid.pattern.rectangular', features=['Pin4'], dir1=[1, 0, 0], count1=4,
            spacing1=15, reversed=True, skip=[2], name='Back'),
    ], plate + 14 * post)
    # Two holes repeated as a row, then the row repeated around.
    bore = cylinder_volume(2, 5)
    out.add('pattern-of-pattern', [
        cmd('solid.cylinder', radius=40, height=5, name='Disc'),
        cmd('solid.hole', position=[14, 0, 5], diameter=4, name='Bore'),
        cmd('solid.pattern.rectangular', features=['Bore'], dir1=[1, 0, 0], count1=3,
            spacing1=8, name='Row'),
        cmd('solid.pattern.circular', features=['Bore', 'Row'], axis='Z', count=6, name='Spokes'),
    ], cylinder_volume(40, 5) - 18 * bore)
    # A boss with its pilot hole repeated together, then steps on one copy's faces, and a
    # mirror of all of it.
    boss = cylinder_volume(5, 8) - cylinder_volume(1.5, 6)
    top_area, top_in = spandrel(1)
    out.add('pattern-faces-of-copies', [
        box(80, 60, 10),
        cmd('solid.cylinder', radius=5, height=8, base=[-25, 15, 10], operation='join',
            name='Boss'),
        cmd('solid.hole', position=[-25, 15, 18], diameter=3, depth=6, name='Pilot'),
        cmd('solid.pattern.rectangular', features=['Boss', 'Pilot'], dir1=[1, 0, 0], count1=3,
            spacing1=25, name='Row'),
        cmd('solid.fillet', edges=[[5, 15, 18]], radius=1, name='Soften'),
        cmd('solid.hole', position=[28, 15, 18], diameter=1.5, depth=3, name='Side hole'),
        *sketch('Tab', {'origin': [0, 0, 18], 'x_dir': [1, 0, 0], 'y_dir': [0, 1, 0]},
                circle(-25, 15, 4), circle(-25, 15, 3)),
        extrude('Tab', 2, operation='join', name='Collar'),
        cmd('solid.mirror', features=['Boss', 'Pilot', 'Row'], plane='XZ', name='Across'),
    ], plate + 4 * boss + 2 * boss - ring_volume(top_area, 5 - top_in)
        - cylinder_volume(0.75, 3) + (cylinder_volume(4, 2) - cylinder_volume(3, 2)), 1e-4)
    # Suppressed steps and steps past the timeline marker change nothing.
    out.add('steps-suppressed', [
        box(),
        cmd('solid.hole', position=[-10, 0, 10], diameter=6, name='Kept'),
        cmd('solid.hole', position=[0, 0, 10], diameter=6, name='Off'),
        cmd('solid.fillet', edges=[[20, 15, 5]], radius=4, name='Round'),
        cmd('solid.chamfer', edges=[[-20, 15, 5]], distance=2, name='Bevel'),
        cmd('timeline.suppress', feature='Off'),
        cmd('solid.cylinder', radius=3, height=4, base=[10, 0, 10], operation='join',
            name='Later'),
        cmd('timeline.roll_to', feature='Bevel'),
    ], BOX - cylinder_volume(3, 10) - CORNER * 16 * 10 - 2 * 10)


def line_sketch(name, plane, *points):
    """A sketch holding one open chain of lines."""
    return sketch(name, plane, cmd('sketch.line', points=list(points)))


def solid_kind_designs(out):
    """Solid step kinds the first set does not use. In an XZ sketch, y is -Z."""
    out.add('primitives-cone-wedge', [
        cmd('solid.cone', radius=8, top_radius=4, height=12, name='Cone'),
        cmd('solid.wedge', length=20, width=10, height=8, top_x_min=5, top_x_max=15,
            top_z_min=0, top_z_max=8, corner=[20, 0, 0], name='Wedge'),
    ], PI * 12 / 3 * (64 + 32 + 16) + 10 * 8 * 15)
    out.add('pipe-path', [
        *line_sketch('Run', 'XZ', [0, 0], [0, -30]),
        cmd('solid.pipe', path_sketch='Run', path=['l1'], diameter=10, wall=2, name='Tube'),
        *sketch('Elbow', 'XZ', cmd('sketch.line', points=[[30, 0], [30, -20]]),
                cmd('sketch.arc.tangent', start='l1.end', end=[40, -30])),
        cmd('solid.pipe', path_sketch='Elbow', path=['l1', 'a1'], diameter=6, name='Rod'),
    ], PI * 16 * 30 + PI * 9 * (20 + 5 * PI))
    out.add('dome-ends', [
        cmd('solid.cylinder', radius=10, height=5, name='Knob'),
        cmd('solid.dome', face=[0, 0, 5], height=6, name='Oval'),
        cmd('solid.cylinder', radius=8, height=5, base=[30, 0, 0], name='Pin'),
        cmd('solid.dome', face=[30, 0, 5], height=4, shape='spherical', name='Cap'),
    ], cylinder_volume(10, 5) + 2 / 3 * PI * 100 * 6 + cylinder_volume(8, 5) + cap(8, 4))
    # A gusset under an upright, and two crossing walls in an open tray.
    out.add('rib-web', [
        box(40, 20, 4, name='Base', center=[20, 0, 2]),
        box(4, 20, 30, name='Upright', center=[2, 0, 19], operation='join'),
        *line_sketch('Slope', 'XZ', [24, -4], [4, -24]),
        cmd('solid.rib', sketch='Slope', curves=['l1'], thickness=3, symmetric=False,
            name='Gusset'),
        box(40, 30, 10, name='Tray', center=[70, 0, 5], operation='new'),
        cmd('solid.shell', faces=[[70, 0, 10]], thickness=2, body='Body2', name='Hollow'),
        *sketch('Cross', 'XY', cmd('sketch.line', points=[[52, 0], [88, 0]]),
                cmd('sketch.line', points=[[70, -13], [70, 13]]), offset=10),
        cmd('solid.web', sketch='Cross', curves=['l1', 'l2'], thickness=1.5,
            direction='normal', participants=['Body2'], name='Walls'),
    ], 40 * 20 * 4 + 4 * 20 * 30 + 200 * 3
        + 12000 - 36 * 26 * 8 + (36 * 1.5 + 26 * 1.5 - 1.5 * 1.5) * 8)
    # Raised and sunk shapes on a flat face, and a band wrapped onto a rod.
    out.add('emboss-deboss', [
        box(),
        *sketch('Badge', 'XY', rect(-15, -10, -5, -4), offset=10),
        cmd('solid.emboss', sketch='Badge', face=[0, 0, 10], depth=2, name='Raised'),
        *sketch('Dimple', 'XY', circle(10, 5, 3), offset=10),
        cmd('solid.emboss', sketch='Dimple', face=[0, 0, 10], depth=1.5, mode='deboss',
            name='Sunk'),
        cmd('solid.cylinder', radius=10, height=30, base=[50, 0, 0], name='Rod'),
        *sketch('Label', 'XZ', rect(46, -10, 54, -20), offset=10),
        cmd('solid.emboss', sketch='Label', face=[50, 10, 15], depth=1, name='Band'),
    ], BOX + 10 * 6 * 2 - cylinder_volume(3, 1.5) + cylinder_volume(10, 30)
        + 8 * 10 * 1 * (1 + 1 / 20), 1e-4)
    # One straight rail that leaves the path by 4 mm to 8 mm scales the circle: a frustum.
    out.add('sweep-rail', [
        *sketch('Section', 'XY', circle(0, 0, 4)),
        *line_sketch('Path', 'XZ', [0, 0], [0, -30]),
        *line_sketch('Rail', 'XZ', [4, 0], [8, -30]),
        cmd('solid.sweep', sketch='Section', path_sketch='Path', path=['l1'],
            rails=[{'sketch': 'Rail', 'curves': ['l1']}], name='Run'),
    ], PI * 30 / 3 * (16 + 32 + 64))
    # A twist keeps the section's area, a scale makes a frustum, and Pappus holds on a path of
    # a line and a tangent quarter arc.
    out.add('sweep-twist-scale', [
        *sketch('Square', 'XY', rect(-5, -5, 5, 5)),
        *line_sketch('Up', 'XZ', [0, 0], [0, -40]),
        cmd('solid.sweep', sketch='Square', path_sketch='Up', path=['l1'], twist=90,
            name='Twisted'),
        *sketch('Disc', 'XY', circle(30, 0, 6)),
        *line_sketch('Short', 'XZ', [30, 0], [30, -20]),
        cmd('solid.sweep', sketch='Disc', path_sketch='Short', path=['l1'], scale=0.5,
            name='Tapered'),
        *sketch('Round', 'XY', circle(60, 0, 3)),
        *sketch('Bend', 'XZ', cmd('sketch.line', points=[[60, 0], [60, -20]]),
                cmd('sketch.arc.tangent', start='l1.end', end=[70, -30])),
        cmd('solid.sweep', sketch='Round', path_sketch='Bend', path=['l1', 'a1'], name='Bent'),
    ], 4000 + PI * 20 / 3 * (36 + 18 + 9) + PI * 9 * (20 + 5 * PI), 1e-4)
    # A pyramid to a point, a cone held by two straight rails, and a frustum along a centerline.
    out.add('loft-guides', [
        *sketch('Base', 'XY', rect(-10, -10, 10, 10)),
        *sketch('Tip', 'XY', cmd('sketch.point', point=[0, 0]), offset=15),
        cmd('solid.loft', sections=[{'sketch': 'Base'}, {'sketch': 'Tip', 'point': 'p1'}],
            name='Pyramid'),
        *sketch('Low', 'XY', circle(40, 0, 10)),
        *sketch('High', 'XY', circle(40, 0, 5), offset=12),
        *line_sketch('East', 'XZ', [50, 0], [45, -12]),
        *line_sketch('West', 'XZ', [30, 0], [35, -12]),
        cmd('solid.loft', sections=[{'sketch': 'Low'}, {'sketch': 'High'}],
            rails=[{'sketch': 'East', 'curves': ['l1']}, {'sketch': 'West', 'curves': ['l1']}],
            name='Cone'),
        *sketch('Wide', 'XY', rect(70, -10, 90, 10)),
        *sketch('Narrow', 'XY', rect(75, -5, 85, 5), offset=9),
        *line_sketch('Spine', 'XZ', [80, 0], [80, -9]),
        cmd('solid.loft', sections=[{'sketch': 'Wide'}, {'sketch': 'Narrow'}],
            centerline={'sketch': 'Spine', 'curves': ['l1']}, name='Tower'),
    ], 400 * 15 / 3 + frustum(12, PI * 100, PI * 25) + frustum(9, 400, 100), 1e-4)
    # Scale by one factor and by three, and a corner cut off a block.
    out.add('scale-vertex-chamfer', [
        box(10, 10, 10, name='One'),
        cmd('solid.scale', bodies=['Body1'], factor=2, name='Double'),
        box(10, 10, 10, name='Two', center=[40, 0, 5], operation='new'),
        cmd('solid.scale', bodies=['Body2'], factors=[2, 1, 0.5], origin=[40, 0, 0],
            name='Stretch'),
        box(10, 10, 10, name='Three', center=[80, 0, 5], operation='new'),
        cmd('solid.vertex_chamfer', vertices=[[85, 5, 10]], distance=2, distance2=3,
            distance3=4, name='Corner'),
    ], 8000 + 1000 + 1000 - 4)
    # A round bit of 4 mm relieves the four corners of a pocket 4 mm deep: each relief adds two
    # circular segments, r^2 (pi/2 - 1).
    out.add('dogbone-pocket', [
        box(),
        *sketch('Pocket', 'XY', rect(-10, -6, 10, 6), offset=10),
        extrude('Pocket', 4, operation='cut', direction='negative', name='Cut'),
        cmd('solid.dogbone', faces=[[0, 0, 6]], diameter=4, name='Relief'),
    ], BOX - 20 * 12 * 4 - 4 * 4 * (PI / 2 - 1) * 4)
    # A cut with clearance round its tool, a removed body, and the part of a block under a plane.
    out.add('remove-boundary-fill', [
        box(),
        cmd('solid.cylinder', radius=3, height=30, base=[0, 0, -10], name='Tool'),
        cmd('solid.combine', target='Body1', tools=['Body2'], operation='cut', offset=1,
            name='Clear'),
        box(10, 10, 10, name='Spare', center=[40, 0, 5], operation='new'),
        cmd('solid.remove', bodies=['Body3'], name='Drop'),
        box(10, 10, 10, name='Shell', center=[60, 0, 5], operation='new'),
        cmd('construct.plane.offset', base='XY', offset=4, name='Level'),
        cmd('solid.boundary_fill', tools=['Body4'], planes=['Level'], cells=[[60, 0, 2]],
            remove_tools=True, name='Fill'),
    ], BOX - cylinder_volume(4, 10) + 400)
    out.add('face-edits', [
        box(10, 10, 10, name='One'),
        cmd('solid.replace_face', faces=[[0, 0, 10]],
            target={'origin': [0, 0, 14], 'normal': [0, 0, 1]}, name='Replace'),
        box(10, 10, 10, name='Two', center=[30, 0, 5], operation='new'),
        cmd('solid.transform_face', face=[30, 0, 10], translate=[0, 0, 2], name='Lift'),
        box(10, 10, 10, name='Three', center=[60, 0, 5], operation='new'),
        cmd('solid.press_pull', face=[60, 0, 10], distance=-3, name='Push'),
    ], 100 * (14 + 12 + 7))
    # Planes and an axis built from other things, each proven by what stands on it.
    out.add('construction-geometry', [
        cmd('construct.plane.offset', base='XY', offset=20, name='Upper'),
        cmd('construct.plane.midplane', a='XY', b='Upper', name='Middle'),
        *sketch('On middle', 'Middle', circle(0, 0, 5)),
        extrude('On middle', 4, name='Puck'),
        cmd('construct.plane.at_angle', base='XY', axis='X', angle=30, name='Tilted'),
        *sketch('On tilt', 'Tilted', rect(30, 0, 40, 8)),
        extrude('On tilt', 3, name='Chip'),
        cmd('solid.cylinder', radius=6, height=10, base=[60, 0, 0], name='Rod'),
        cmd('construct.plane.tangent', face={'face': [66, 0, 5]}, at=[66, 0, 5], name='Touch'),
        *sketch('On side', 'Touch', circle(0, 0, 2)),
        extrude('On side', 3, name='Stub'),
    ], cylinder_volume(5, 4) + 10 * 8 * 3 + cylinder_volume(6, 10) + cylinder_volume(2, 3))


def other_workspace_designs(out):
    """Surfaces, sheet metal, frames, plastic features, imported solids, and components."""
    out.add('surface-thicken', [
        *line_sketch('Line', 'XY', [0, 0], [30, 0]),
        cmd('surface.extrude', sketch='Line', curves=['l1'], distance=10, name='Sheet'),
        cmd('surface.thicken', bodies=['Body1'], thickness=2, name='Wall'),
    ], 30 * 10 * 2)
    # A base 40 by 30, 1 mm thick, with one flange 20 mm high on a 1 mm inner radius. The
    # height is measured from the outer corner, so the flat leg is 18 and the bend adds its
    # quarter ring.
    out.add('sheet-flange', [
        cmd('sheet.manage_rules', name='Proof', thickness=1, bend_radius=1, k_factor=0.4),
        *sketch('Flat', 'XY', rect(0, 0, 40, 30)),
        cmd('sheet.flange', sketch='Flat', rule='Proof', name='Base'),
        cmd('sheet.flange', edges=[[40, 15, 1]], height=20, angle=90, radius=1, name='Up'),
    ], (40 * 30 * 1, 40 * 30 * 1 + 30 * 25))
    out.add('frame-members', [
        *sketch('Spine', 'XY', cmd('sketch.line', points=[[0, 0], [100, 0]]),
                cmd('sketch.line', points=[[0, 30], [50, 30]])),
        cmd('frame.member', sketch='Spine', lines=['l1'],
            profile={'kind': 'round_bar', 'diameter': 10}, name='Bar'),
        cmd('frame.member', sketch='Spine', lines=['l2'],
            profile={'kind': 'rect_tube', 'width': 20, 'height': 20, 'wall': 2}, name='Tube'),
        # The tube's corners are rounded: radius 4 outside and 2 inside.
    ], cylinder_volume(5, 100) + (400 - 4 * CORNER * 16 - 256 + 4 * CORNER * 4) * 50)
    out.add('plastic-boss', [
        box(40, 30, 3, name='Panel'),
        cmd('plastic.boss', position=[0, 0, 3], diameter=8, height=10, hole_diameter=3,
            hole_depth=8, name='Post'),
    ], 3600 + cylinder_volume(4, 10) - cylinder_volume(1.5, 8))
    out.add('import-step', [
        cmd('solid.box', length=20, width=10, height=5, center=[0, 0, 2.5], name='Source'),
        cmd('file.export_step', path='import-step.step'),
        cmd('file.new'),
        cmd('file.insert_step', path='import-step.step'),
        cmd('solid.hole', position=[4, 2, 5], diameter=4, name='Bore'),
    ], 1000 - cylinder_volume(2, 5))


def assembly_designs(out):
    """Components with joints, and copies of components."""
    out.add('components-joints', [
        cmd('component.create', name='Base'),
        box(40, 40, 5, name='Slab'),
        cmd('component.create', name='Post', parent=0),
        cmd('solid.cylinder', radius=4, height=20, base=[60, 0, 0], name='Shaft'),
        cmd('component.create', name='Cap', parent=0),
        cmd('solid.cylinder', radius=8, height=4, base=[90, 0, 0], name='Disc'),
        cmd('component.activate', component=0),
        cmd('joint.create', type='rigid', a={'occurrence': 'Post:1', 'face': [60, 0, 0]},
            b={'occurrence': 'Base:1', 'face': [0, 0, 5]}),
        cmd('joint.create', type='revolute', a={'occurrence': 'Cap:1', 'face': [90, 0, 0]},
            b={'occurrence': 'Post:1', 'face': [0, 0, 25]}),
    ], 40 * 40 * 5 + cylinder_volume(4, 20) + cylinder_volume(8, 4))
    out.add('components-copies', [
        cmd('component.create', name='Peg'),
        cmd('solid.cylinder', radius=3, height=10, base=[20, 0, 0], name='Shaft'),
        cmd('solid.chamfer', edges=[[23, 0, 10]], distance=1, name='Lead'),
        cmd('component.activate', component=0),
        cmd('solid.pattern.circular', components=['Peg'], axis='Z', count=4, name='Ring'),
    ], 4 * (cylinder_volume(3, 10) - ring_volume(0.5, 3 - 1 / 3)))


def mixed_designs(out):
    """Parts of 10 to 30 steps that mix the kinds above."""
    # A flange: a turned hub, a bore, a bolt circle, round and flat edge breaks, and a key slot.
    disc, hub, bore = cylinder_volume(40, 8), cylinder_volume(18, 20), cylinder_volume(10, 28)
    root_area, root_in = spandrel(3)
    out.add('mixed-flange', [
        param('OD', '80 mm'), param('T', '8 mm'), param('HUB', '36 mm'), param('BC', '30 mm'),
        param('N', '6', ''),
        *sketch('Face', 'XY', circle(0, 0, 40), dimension('c1', value='OD', type='diameter')),
        extrude('Face', 'T', name='Disc'),
        *sketch('Boss', 'XY', circle(0, 0, 18), dimension('c1', value='HUB', type='diameter'),
                offset='T'),
        extrude('Boss', 20, name='Hub', operation='join'),
        cmd('solid.fillet', edges=[[18, 0, 8]], radius=3, name='Root'),
        cmd('solid.hole', position=[0, 0, 28], diameter=20, name='Bore'),
        cmd('solid.hole', position=['BC', 0, 'T'], diameter=6, type='counterbore',
            cb_diameter=10, cb_depth=3, name='Bolt'),
        cmd('solid.pattern.circular', features=['Bolt'], axis='Z', count='N', name='Circle'),
        cmd('solid.chamfer', edges=[[40, 0, 0]], distance=1, name='Outer break'),
        cmd('solid.chamfer', edges=[[10, 0, 28]], distance=1, name='Bore break'),
        *sketch('Key', 'XY', rect(-2, 12, 2, 16), offset=28),
        extrude('Key', 10, operation='cut', direction='negative', name='Keyway'),
    ], disc + hub - bore + ring_volume(root_area, 18 + root_in)
        - 6 * (cylinder_volume(5, 3) + cylinder_volume(3, 5))
        - ring_volume(0.5, 40 - 1 / 3) - ring_volume(0.5, 10 + 1 / 3) - 4 * 4 * 10)
    # A bearing block: a foot, a tower, a cross bore, mounting slots, mirrored ribs, and
    # pilot holes.
    out.add('mixed-bearing-block', [
        param('L', '100 mm'), param('W', '30 mm'), param('H', '8 mm'),
        *sketch('Foot', 'XY', cmd('sketch.rectangle.center', center=[0, 0], corner=[50, 15]),
                dimension('l1', value='L'), dimension('l2', value='W')),
        extrude('Foot', 'H', name='Base'),
        box(40, 30, 40, name='Tower', center=[0, 0, 28], operation='join'),
        *sketch('Bearing', 'XZ', circle(0, -28, 11), offset=-15),
        extrude('Bearing', 30, operation='cut', direction='positive', through_all=True,
                name='Cross bore'),
        *sketch('Slot', 'XY', cmd('sketch.slot.center_to_center', p0=[35, -4], p1=[35, 4],
                                  width=8), offset='H'),
        extrude('Slot', 'H', operation='cut', direction='negative', name='Slot cut'),
        cmd('solid.mirror', features=['Slot cut'], plane='YZ', name='Other slot'),
        cmd('solid.fillet', edges=upright_edges(-50, -15, 50, 15, 4), radius=6, name='Corners'),
        cmd('solid.hole', position=[-10, 0, 48], diameter=5, depth=8, name='Pilot'),
        cmd('solid.pattern.rectangular', features=['Pilot'], dir1=[1, 0, 0], count1=2,
            spacing1=20, name='Pilots'),
        cmd('solid.chamfer', edges=[[20, 0, 48], [-20, 0, 48]], distance=4, name='Shoulders'),
    ], 100 * 30 * 8 + 40 * 30 * 40 - cylinder_volume(11, 30)
        - 2 * (8 * 8 + PI * 16) * 8 - 4 * CORNER * 36 * 8 - 2 * cylinder_volume(2.5, 8)
        - 2 * 8 * 30)
    # An enclosure: rounded walls, a shell, four bosses with pilots by two patterns, a lip
    # recess, vents by a variable row, a cable hole, and a label.
    inner = (80 - 4, 50 - 4)
    wall = (80 * 50 - 4 * CORNER * 64) * 20 - (inner[0] * inner[1] - 4 * CORNER * 36) * 18
    boss = cylinder_volume(4, 10) - cylinder_volume(1.25, 8)
    out.add('mixed-enclosure-30', [
        param('L', '80 mm'), param('W', '50 mm'), param('H', '20 mm'), param('t', '2 mm'),
        param('r', '8 mm'),
        box('L', 'W', 'H', name='Block'),
        cmd('solid.fillet', edges=upright_edges(-40, -25, 40, 25, 10), radius='r',
            name='Corners'),
        cmd('solid.shell', faces=[[0, 0, 20]], thickness='t', name='Hollow'),
        cmd('solid.cylinder', radius=4, height=10, base=[-28, -15, 't'], operation='join',
            name='Boss'),
        cmd('solid.hole', position=[-28, -15, 12], diameter=2.5, depth=8, name='Pilot'),
        cmd('solid.pattern.rectangular', features=['Boss', 'Pilot'], dir1=[1, 0, 0], count1=2,
            spacing1=56, dir2=[0, 1, 0], count2=2, spacing2=30, name='Posts'),
        cmd('solid.hole', position=[-15, 0, 2], diameter=3, name='Vent'),
        cmd('solid.pattern.rectangular', features=['Vent'], dir1=[1, 0, 0], count1=5,
            distance1='count_list', spacing_list1=[5, 9], name='Vents'),
        *sketch('Port', 'YZ', rect(-6, 8, 6, 14), offset=40),
        extrude('Port', 't', operation='cut', direction='negative', name='Cable port'),
        *sketch('Label', 'XY', rect(-10, -10, 10, -6), offset='t'),
        extrude('Label', 0.6, operation='join', name='Nameplate'),
        cmd('construct.plane.offset', base='XY', offset=2, name='Floor'),
        *sketch('Stops', 'Floor', circle(0, 16, 2)),
        extrude('Stops', 3, operation='join', name='Stop'),
        cmd('solid.mirror', features=['Stop'], plane='XZ', name='Other stop'),
        cmd('solid.chamfer', edges=[[2, 16, 5]], distance=0.5, name='Stop break'),
    ], wall + 4 * boss - 5 * cylinder_volume(1.5, 2) - 12 * 6 * 2 + 20 * 4 * 0.6
        + 2 * cylinder_volume(2, 3) - ring_volume(0.125, 2 - 0.5 / 3))


def more_designs():
    """Designs for the step kinds and settings the first set does not use."""
    out = Designs()
    for part in (parameter_designs, sketch_designs, extent_designs, pattern_designs,
                 solid_kind_designs, other_workspace_designs, assembly_designs, mixed_designs):
        part(out)
    return out


def volume_matches(volume, expected, relative):
    if isinstance(expected, tuple):
        low, high = sorted(expected)
        return low * (1 - relative) <= volume <= high * (1 + relative)
    return math.isclose(volume, expected, rel_tol=relative)


def run_tool(command, timeout):
    """Runs a command in its own process group and stops the whole group on a timeout."""
    with subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
                          start_new_session=True) as process:
        try:
            stdout, stderr = process.communicate(timeout=timeout)
        except subprocess.TimeoutExpired:
            if os.name == 'posix':
                os.killpg(process.pid, signal.SIGKILL)
            else:
                process.kill()
            process.communicate()
            raise
    return process.returncode, stdout, stderr


def measurement(report):
    """The measures the coverage script compares, from `solidcraft-cli eval`, of the solid
    bodies only: a design can keep open sheets, and the rebuild scripts measure solids."""
    bodies = [body for body in report['bodies'] if body['closed']]
    boxes = [body['bbox'] for body in bodies]
    volume = sum(body['volume_mm3'] for body in bodies)
    return {'volume_mm3': volume, 'area_mm2': sum(body['area_mm2'] for body in bodies),
            'bbox_mm': [[min(box_['min'][axis] for box_ in boxes) for axis in range(3)],
                        [max(box_['max'][axis] for box_ in boxes) for axis in range(3)]],
            'center_mm': composite(*((b['volume_mm3'], b['center_of_mass']) for b in bodies))
            if volume else None,
            'bodies': len(bodies),
            'faces': sum(body['faces'] for body in bodies)}


def build(cli, out, name, commands, expected, relative, center, compare_faces, files=None):
    """Saves one design and returns `(name, measurement or None, problem or None)`."""
    script = out / f'{name}.json'
    design = out / f'{name}.sc'
    measured = out / f'{name}.measure.json'
    script.write_text(json.dumps(commands, indent=1) + '\n', encoding='utf-8')
    design.unlink(missing_ok=True)
    measured.unlink(missing_ok=True)
    for file, text in (files or {}).items():
        (out / file).write_text(text, encoding='utf-8')
    try:
        code, _, stderr = run_tool(
            [cli, 'run', str(script), '--script-relative', '--save', str(design), '--quiet'],
            TIMEOUT_SECONDS)
        if code != 0 or not design.is_file():
            return name, None, f'SolidCraft refused it: {stderr.strip()[-600:]}'
        code, _, stderr = run_tool(
            [cli, 'eval', str(design), '--json-out', str(measured), '--quiet'], TIMEOUT_SECONDS)
        if code != 0:
            return name, None, f'SolidCraft could not measure it: {stderr.strip()[-600:]}'
        result = measurement(json.loads(measured.read_text(encoding='utf-8')))
    except (subprocess.TimeoutExpired, OSError, ValueError, KeyError) as error:
        return name, None, f'{type(error).__name__}'
    finally:
        measured.unlink(missing_ok=True)
    if not volume_matches(result['volume_mm3'], expected, relative):
        return name, result, (f"volume {result['volume_mm3']!r} mm3, "
                              f'expected {expected!r} by hand')
    if center is not None and not all(
            abs(found - wanted) <= CENTER_MM
            for found, wanted in zip(result['center_mm'], center)):
        return name, result, (f"center of mass {result['center_mm']!r}, "
                              f'expected {center!r} by hand')
    if compare_faces:
        result['compare_faces'] = True
    return name, result, None


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.split('\n', 1)[0])
    parser.add_argument('--out', type=Path, required=True, help='folder for the designs')
    parser.add_argument('--solidcraft-cli', default=shutil.which('solidcraft-cli'),
                        help='the solidcraft-cli program (default: the one on PATH)')
    parser.add_argument('--set', choices=('basic', 'more', 'all'), default='all', dest='chosen',
                        help='basic: each step kind; more: further kinds and settings; '
                             'default: all')
    parser.add_argument('--jobs', type=int, default=MAX_JOBS, help='designs built at once, 1 to 4')
    parser.add_argument('--only', action='append', help='build only this design (repeatable)')
    args = parser.parse_args(argv)
    if not args.solidcraft_cli:
        parser.error('no solidcraft-cli on PATH; give --solidcraft-cli')
    if not 1 <= args.jobs <= MAX_JOBS:
        parser.error(f'--jobs must be 1 to {MAX_JOBS}')
    wanted = {}
    if args.chosen != 'more':
        wanted.update(designs())
    if args.chosen != 'basic':
        wanted.update(more_designs())
    if args.only:
        unknown = sorted(set(args.only) - set(wanted))
        if unknown:
            parser.error(f'no such design: {", ".join(unknown)}')
        wanted = {name: wanted[name] for name in args.only}
    args.out.mkdir(parents=True, exist_ok=True)
    out = args.out.resolve()
    with ThreadPoolExecutor(args.jobs) as pool:
        built = list(pool.map(
            lambda item: build(args.solidcraft_cli, out, item[0], *item[1]),
            sorted(wanted.items())))
    reference = out / 'expected.json'
    expected = {}
    if args.only and reference.is_file():
        expected = json.loads(reference.read_text(encoding='utf-8'))
    for name, result, problem in built:
        expected.pop(name, None)
        if problem is None:
            expected[name] = result
        else:
            # A design that is not what was meant must not be measured.
            (out / f'{name}.sc').unlink(missing_ok=True)
            print(f'{name}: {problem}', file=sys.stderr)
    reference.write_text(json.dumps(expected, indent=1, sort_keys=True) + '\n', encoding='utf-8')
    failed = sum(problem is not None for _, _, problem in built)
    print(f'{len(built) - failed} of {len(built)} designs built and checked')
    return 1 if failed else 0


if __name__ == '__main__':
    sys.exit(main())
