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
    """The measures the coverage script compares, from `solidcraft-cli eval`."""
    total = report['total']
    bodies = report['bodies']
    boxes = [body['bbox'] for body in bodies]
    volume = sum(body['volume_mm3'] for body in bodies)
    return {'volume_mm3': total['volume_mm3'], 'area_mm2': total['area_mm2'],
            'bbox_mm': [[min(box_['min'][axis] for box_ in boxes) for axis in range(3)],
                        [max(box_['max'][axis] for box_ in boxes) for axis in range(3)]],
            'center_mm': composite(*((b['volume_mm3'], b['center_of_mass']) for b in bodies))
            if volume else None,
            'bodies': sum(1 for body in bodies if body['closed']),
            'faces': sum(body['faces'] for body in bodies)}


def build(cli, out, name, commands, expected, relative, center, compare_faces):
    """Saves one design and returns `(name, measurement or None, problem or None)`."""
    script = out / f'{name}.json'
    design = out / f'{name}.sc'
    measured = out / f'{name}.measure.json'
    script.write_text(json.dumps(commands, indent=1) + '\n', encoding='utf-8')
    design.unlink(missing_ok=True)
    measured.unlink(missing_ok=True)
    try:
        code, _, stderr = run_tool(
            [cli, 'run', str(script), '--save', str(design), '--quiet'], TIMEOUT_SECONDS)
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
    parser.add_argument('--jobs', type=int, default=MAX_JOBS, help='designs built at once, 1 to 4')
    parser.add_argument('--only', action='append', help='build only this design (repeatable)')
    args = parser.parse_args(argv)
    if not args.solidcraft_cli:
        parser.error('no solidcraft-cli on PATH; give --solidcraft-cli')
    if not 1 <= args.jobs <= MAX_JOBS:
        parser.error(f'--jobs must be 1 to {MAX_JOBS}')
    wanted = designs()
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
