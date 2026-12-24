"""What patterns and mirrors repeat: where it is, and which steps it is, held against the fake
API with both runtime files loaded."""
import math
import os
import unittest

from test_core import CORE, Run, circle_sketch, extrude, fake_adsk  # noqa: F401
from test_settings import BOX

MORE = os.path.join(os.path.dirname(CORE), 'more.py')


class Loaded(Run):
    def setUp(self):
        super().setUp()
        with open(MORE, encoding='utf-8') as stream:
            exec(compile(stream.read(), MORE, 'exec'), self.core)

    def ctx(self, *rows):
        """A design with `rows` built in it."""
        app = fake_adsk.Application.current
        app.documents.add(None)
        design = app.activeProduct
        ctx = self.core['Ctx'](fake_adsk.sys.modules['adsk'], app, design, design.rootComponent)
        for row in rows:
            ctx.rows[row['id']] = row
            before = ctx.body_tokens()
            ctx.finish(row, self.core['HANDLERS'][row['type']](ctx, row), before)
        return ctx

    def refused(self, text, call, *args):
        with self.assertRaises(self.core['Unsupported']) as caught:
            call(*args)
        self.assertIn(text, str(caught.exception))


class SeedPlace(Loaded):
    """Feature.faces holds whole merged walls after a join (measured on 2707.1.38), so the
    repeated feature is measured by building it once more on its own."""

    def setUp(self):
        super().setUp()
        # The first body is the plate; each later new body is the boss alone.
        self.boxes = {}

        def corner(which):
            def measure(body):
                first = fake_adsk.Application.current.activeProduct.rootComponent.bRepBodies[0]
                plate = ((-2.0, -1.5, 0.0), (2.0, 1.5, 1.0))
                alone = ((-2.0, -1.5, 1.0), (-1.0, -0.5, 1.5))
                return (plate if body is first else alone)[which]
            return measure
        self.world.measures['low'], self.world.measures['high'] = corner(0), corner(1)

    def design(self):
        return self.ctx(circle_sketch(), extrude(), extrude(ident=3, name='Boss',
                                                            operation='join'))

    def near(self, found, wanted):
        for one, two in zip(found, wanted):
            self.assertAlmostEqual(one, two, 6, '%s != %s' % (found, wanted))

    def test_the_seed_is_measured_alone_and_the_trial_removed(self):
        ctx = self.design()
        entries = list(ctx.design.timeline.entries)
        bodies = list(ctx.root.bRepBodies)
        for reference in ('Boss', 3):
            found = self.core['_more_seed_center'](ctx, {'features': [reference]})
            self.near(found, (-15.0, -10.0, 12.5))
        self.assertEqual(ctx.design.timeline.entries, entries)
        self.assertEqual(list(ctx.root.bRepBodies), bodies)
        self.assertEqual(self.world.named('extrude.add')[-1][0].operation,
                         ctx.adsk.fusion.FeatureOperations.NewBodyFeatureOperation)

    def test_a_primitive_takes_its_helper_sketch_out_again(self):
        pin = {'id': 3, 'name': 'Boss', 'type': 'cylinder', 'base': [0, 0, 7], 'radius': '2',
               'height': '5', 'operation': 'join'}
        ctx = self.ctx(circle_sketch(), extrude(), pin)
        entries, planes = list(ctx.design.timeline.entries), dict(ctx.planes)
        self.near(self.core['_more_seed_center'](ctx, {'features': ['Boss']}),
                  (-15.0, -10.0, 12.5))
        self.assertEqual(ctx.design.timeline.entries, entries)
        self.assertEqual(ctx.planes, planes)

    def test_what_cannot_be_measured_is_refused(self):
        ctx = self.design()
        center = self.core['_more_seed_center']
        ctx.rows[3] = dict(ctx.rows[3], extent={'through_all': True})
        self.refused('cannot be told for this kind of step', center, ctx, {'features': [3]})
        ctx.rows[3] = {'id': 3, 'name': 'Boss', 'type': 'hole'}
        self.refused('cannot be told', center, ctx, {'features': ['Boss']})
        ctx.rows[3] = extrude(ident=3, name='Boss')
        ctx.rows[4] = {'id': 4, 'name': 'Shift', 'type': 'move'}
        self.refused('cannot be told', center, ctx, {'features': ['Boss']})

    def test_a_fillet_says_nothing_about_the_place(self):
        ctx = self.design()
        ctx.rows[4] = {'id': 4, 'name': 'Round', 'type': 'fillet'}
        self.near(self.core['_more_seed_center'](ctx, {'features': ['Boss', 'Round']}),
                  (-15.0, -10.0, 12.5))
        self.refused('cannot be told', self.core['_more_seed_center'], ctx,
                     {'features': ['Round']})


class MergedWalls(Loaded):
    """A list of faces that holds a whole merged wall, as measured, matches no copy."""

    def pattern(self, **layout):
        rows = (circle_sketch(), extrude(), extrude(ident=3, name='Boss', operation='join'))
        ctx = self.ctx(*rows)
        # The wall stays where it is, however far a copy is moved.
        wall = fake_adsk.Face(centroid=fake_adsk.Point3D.create(0.0, -1.5, 1.05), area=4.0)
        plain = fake_adsk.PatternFeatures.add

        def add(features, spec):
            made = plain(features, spec)
            # As measured: the original's element lists the wall three times, the third copy's
            # once, and the second's not at all.
            for element, times in zip(made.patternElements, (3, 0, 1)):
                element.faces = fake_adsk.FaceVector(list(element.faces) + [wall] * times)
            self.made = made
            return made
        fake_adsk.PatternFeatures.add = add
        self.addCleanup(setattr, fake_adsk.PatternFeatures, 'add', plain)
        base = dict(type='rectangular', dir1=[1, 0, 0], count1='3', spacing1='8')
        base.update(layout)
        row = {'id': 4, 'name': 'Row', 'type': 'pattern', 'features': [3], 'pattern': base}
        return self.core['HANDLERS']['pattern'], ctx, row

    def test_a_copy_that_cannot_be_placed_from_its_faces_is_never_guessed(self):
        step, ctx, row = self.pattern(alignment='center')
        self.refused('could not be matched', step, ctx, row)

    def test_with_nothing_to_tell_apart_the_measurements_decide(self):
        step, ctx, row = self.pattern()
        self.assertIsNotNone(step(ctx, row))


def grid(features, ident=9, **more):
    return dict({'id': ident, 'name': 'Row', 'type': 'pattern', 'features': features,
                 'pattern': {'type': 'rectangular', 'dir1': [1, 0, 0], 'count1': '3',
                             'spacing1': '8'}}, **more)


class Groups(Loaded):
    """Several steps repeated by one pattern or mirror."""

    def rows(self, *after):
        return [circle_sketch(), extrude(),
                extrude(ident=3, name='Boss', operation='join'),
                extrude(ident=4, name='Off', operation='join', suppressed=True),
                extrude(ident=5, name='Pin', operation='join')] + list(after)

    def repeated(self):
        """The names of the features the last pattern or mirror was given."""
        calls = (self.world.named('rectangular.add') + self.world.named('mirror.add'))
        return [one.name for one in calls[-1][0].entities.items]

    def test_a_suppressed_step_is_left_out(self):
        for features in ([3, 4, 5], ['Boss', 'Off', 'Pin']):
            with self.subTest(features):
                self.world, self.core = self.fresh()
                self.built(self.rows(grid(features)))
                self.assertEqual(self.repeated(), ['Boss', 'Pin'])

    def test_a_mirror_leaves_it_out_too(self):
        self.built(self.rows({'id': 9, 'name': 'Twin', 'type': 'mirror', 'features': [4, 5],
                              'plane': {'type': 'origin', 'name': 'YZ'}}))
        self.assertEqual(self.repeated(), ['Pin'])

    def test_nothing_but_suppressed_steps_is_refused(self):
        stopped = self.stopped(self.rows(grid([4])))
        self.assertIn('every step it repeats is suppressed', stopped['why'])

    def test_the_steps_go_in_timeline_order_and_once(self):
        self.built(self.rows(grid([5, 3, 'Boss'])))
        self.assertEqual(self.repeated(), ['Boss', 'Pin'])

    def test_a_sketch_picked_with_its_feature_is_carried_along(self):
        self.built(self.rows(grid([1, 3])))
        self.assertEqual(self.repeated(), ['Boss'])

    def test_sketches_alone_are_refused(self):
        stopped = self.stopped(self.rows(grid([1])))
        self.assertIn('only sketches are picked', stopped['why'])

    PLANE = {'type': 'origin', 'name': 'YZ'}

    def twin(self, features, **more):
        return dict({'id': 10, 'name': 'Twin', 'type': 'mirror', 'features': features,
                     'plane': self.PLANE}, **more)

    def stated(self, *idents, **other):
        """What the fake measures, stated as the original's after the steps `idents`."""
        step = dict({'bodies': 1, 'volume_mm3': 20.0, 'bbox_mm': BOX, 'center_mm': [0, 0, 0]},
                    **other)
        return dict(step, area_mm2=88.0, faces=3,
                    steps=[dict(step, id=ident, name='Row') for ident in idents])

    def places(self, kind):
        """Where the copies the `kind` patterns or mirrors make take the point (1, 0, 0) mm."""
        made = [e for e in self.design.timeline.entries
                if getattr(e, 'places', None) and e.name.startswith(kind)]
        return sorted(tuple(round(v * 10, 6) for v in place((0.1, 0.0, 0.0))[:2])
                      for one in made for place in one.places)

    def given(self, kind):
        """What the last pattern or mirror of `kind` was given."""
        entities = self.world.named(kind + '.add')[-1][0].entities.items
        return [one.name for one in entities]

    def test_a_mirror_of_features_and_their_pattern_takes_the_pattern_itself(self):
        row = grid([3, 5], name='Row')
        self.built(self.rows(row, self.twin([3, 5, 9])), expected=self.stated(9, 10))
        self.assertEqual(self.given('mirror'), ['Boss', 'Pin', 'Row'])
        # The inner pattern stays one pattern, which follows its spacing.
        self.assertEqual(len(self.world.named('rectangular.add')), 1)
        # SolidCraft mirrors the two features, and what the pattern copied.
        self.assertEqual(self.places('Twin'), sorted([(-1.0, 0.0), (-9.0, 0.0),
                                                      (-17.0, 0.0)] * 2))

    def test_a_pattern_of_a_pattern_repeats_what_it_copied_and_not_its_original(self):
        inner = grid([3], name='Row')
        outer = grid(['Row'], ident=10, name='Down')
        outer['pattern'].update(dir1=[0, 1, 0], count1='2', spacing1='10', reversed=True)
        self.built(self.rows(inner, outer), expected=self.stated(9, 10))
        self.assertEqual(self.given('rectangular'), ['Row'])
        self.assertEqual(self.places('Down'), [(9.0, -10.0), (17.0, -10.0)])

    def test_circular_two_way_and_mirrored_patterns_repeat_a_pattern_or_mirror(self):
        ring = {'id': 10, 'name': 'Ring', 'type': 'pattern', 'features': [3, 9], 'pattern': {
            'type': 'circular', 'origin': [0, 0, 0], 'axis': [0, 0, 1], 'count': '4',
            'angle': '360 deg'}}
        square = grid([9], ident=10, name='Square')
        square['pattern'].update(dir2=[0, 1, 0], count2='2', spacing2='5')
        row = grid([3], name='Row')
        mirror = {'id': 9, 'name': 'Row', 'type': 'mirror', 'features': [3], 'plane': self.PLANE}
        for first, outer, kind, entities in (
                (row, ring, 'circular', ['Boss', 'Row']), (row, square, 'rectangular', ['Row']),
                (mirror, self.twin([9]), 'mirror', ['Row']),
                (mirror, grid([9], ident=10), 'rectangular', ['Row'])):
            with self.subTest((first['type'], kind)):
                self.world, self.core = self.fresh()
                self.built(self.rows(first, outer), expected=self.stated(9, 10))
                self.assertEqual(self.given(kind), entities)

    def test_three_levels_take_the_middle_pattern(self):
        down = grid([9], ident=10, name='Down')
        down['pattern'].update(dir1=[0, 1, 0], count1='2', spacing1='10')
        self.built(self.rows(grid([3], name='Row'), down, self.twin([10], id=11)),
                   expected=self.stated(9, 10, 11))
        self.assertEqual(self.places('Twin'), [(-17.0, 10.0), (-9.0, 10.0)])

    def test_a_pattern_built_from_several_is_repeated_with_all_of_them(self):
        row = grid([3], name='Row')
        row['pattern'].update(count1='4', skip=[[[0, 2, 0]]])
        self.built(self.rows(row, self.twin([9])), expected=self.stated(9, 10))
        self.assertGreater(len(self.given('mirror')), 1)
        self.assertEqual(self.places('Twin'), [(-25.0, 0.0), (-9.0, 0.0)])

    def test_a_pattern_runs_along_its_direction_either_way(self):
        # Measured on 2707.1.38: along a line drawn for it, a pattern runs the way it was drawn.
        for way in (1, -1):
            with self.subTest(way):
                self.world, self.core = self.fresh()
                row = grid([3], name='Row')
                row['pattern'].update(dir1=[way, way, 0], count1='2', spacing1='10')
                self.built(self.rows(row))
                self.assertEqual(self.places('Row'), [(round(1 + way * 50 ** 0.5, 6),
                                                       round(way * 50 ** 0.5, 6))])

    def test_without_the_originals_measures_a_pattern_is_not_repeated(self):
        stopped = self.stopped(self.rows(grid([3], name='Row'), self.twin(['Row'])))
        self.assertIn('can only be checked', stopped['why'])

    def test_a_repeated_pattern_that_measures_wrong_is_refused(self):
        stopped = self.stopped(self.rows(grid([3], name='Row'), self.twin(['Row'])),
                               expected=self.stated(10, center_mm=[1, 0, 0]))
        self.assertIn('do not measure', stopped['why'])

    def fresh(self):
        self.setUp()
        return self.world, self.core


if __name__ == '__main__':
    unittest.main()
