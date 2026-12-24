"""Components and occurrences for the fake API, so that several components can be built and
placed. Bodies have a `shape` in their component's coordinates, and a body seen through an
occurrence stands where the composed matrices put it."""
import itertools
import types

import fake_adsk

# cm, as Fusion holds lengths.
PLAIN = {'volume': 0.02, 'area': 0.88, 'low': (-0.2, -0.2, 0.0), 'high': (0.2, 0.2, 0.5),
         'com': (0.0, 0.0, 0.0), 'faces': 3}



def set_with_array(matrix, cells):
    matrix.cells = [[float(v) for v in cells[i:i + 4]] for i in range(0, 16, 4)]
    return True




def shape_of(body):
    return getattr(body, 'shape', None) or PLAIN


def physical(body, accuracy):
    shape = shape_of(body)
    return fake_adsk.PhysicalProperties(volume=shape['volume'], area=shape['area'],
                                        centerOfMass=fake_adsk.Point3D.create(*shape['com']))


def placed(matrix, shape):
    corners = [matrix.apply(corner) for corner in
               itertools.product(*zip(shape['low'], shape['high']))]
    return dict(shape, com=matrix.apply(shape['com']),
                low=tuple(min(c[i] for c in corners) for i in range(3)),
                high=tuple(max(c[i] for c in corners) for i in range(3)))


class Proxy:
    """A body as an occurrence shows it."""

    def __init__(self, native, matrices):
        self.nativeObject, self.matrices = native, matrices
        shape = shape_of(native)
        for matrix in reversed(matrices):
            shape = placed(matrix, shape)
        self.shape = shape
        self.isSolid = native.isSolid
        self.entityToken = 'proxy %s %s' % (native.entityToken, [m.cells for m in matrices])

    @property
    def isLightBulbOn(self):
        return self.nativeObject.isLightBulbOn

    @isLightBulbOn.setter
    def isLightBulbOn(self, value):
        self.nativeObject.isLightBulbOn = value

    @property
    def faces(self):
        return fake_adsk.Faces([None] * self.shape['faces'])

    getPhysicalProperties = physical

    @property
    def preciseBoundingBox(self):
        return fake_adsk.BoundingBox(
            minPoint=fake_adsk.Point3D.create(*self.shape['low']),
            maxPoint=fake_adsk.Point3D.create(*self.shape['high']))


class Occurrence:
    def __init__(self, component, transform):
        self.component, self.transform2 = component, transform
        self.isLightBulbOn = True

    @property
    def bRepBodies(self):
        return [Proxy(body, [self.transform2]) for body in self.component.bRepBodies]


class Nested:
    """`allOccurrences`: every occurrence below a component, through any depth."""

    def __init__(self, component):
        self.component = component

    def __iter__(self):
        def below(component, above):
            for occurrence in component.occurrences:
                matrices = above + [occurrence.transform2]
                # An imported occurrence stands at its holder's origin.
                if occurrence.transform2 is None:
                    matrices = above
                proxy = types.SimpleNamespace(
                    component=occurrence.component,
                    bRepBodies=[Proxy(body, matrices)
                                for body in occurrence.component.bRepBodies])
                yield proxy
                yield from below(occurrence.component, matrices)
        return below(self.component, [])


class Occurrences(list):
    def __init__(self, design, world):
        super().__init__()
        self.design, self.world = design, world

    def addNewComponent(self, transform):
        self.world.log('addNewComponent', transform)
        component = make_component(self.design, self.world)
        self.append(Occurrence(component, transform))
        return self[-1]

    def addExistingComponent(self, component, transform):
        self.world.log('addExistingComponent', component.name, transform)
        self.append(Occurrence(component, transform))
        return self[-1]


def equip(component, design, world):
    component.occurrences = Occurrences(design, world)
    component.allOccurrences = Nested(component)
    component.world = world
    component.name = ''
    return component


def set_name(component, name):
    """Fusion numbers a name another component has: "Frame (1)"."""
    if name is None:
        return
    taken = component.world.names
    taken.pop(id(component), None)
    free, number = name, 1
    while free and free in taken.values():
        free, number = '%s (%d)' % (name, number), number + 1
    taken[id(component)] = free


NAME = property(lambda component: component.world.names.get(id(component)), set_name)


def make_component(design, world):
    component = PLAIN_DESIGN().rootComponent
    view = types.SimpleNamespace(rootComponent=component, timeline=design.timeline,
                                 userParameters=design.userParameters)
    for part in [component.sketches, component.constructionPlanes, component.constructionAxes] \
            + [getattr(component.features, name) for name in fake_adsk.FEATURES]:
        part.design = view
    return equip(component, design, world)


PLAIN_DESIGN = fake_adsk.make_design

# What the fake classes get while components are in play, and lose afterwards, so that the
# other tests see them as they were.
PATCHES = [
    (fake_adsk.Component, '_fields', fake_adsk.Component._fields + ('world',)),
    (fake_adsk.Component, 'name', NAME),
    (fake_adsk.Body, '_fields', fake_adsk.Body._fields + ('shape', 'nativeObject')),
    (fake_adsk.Body, 'getPhysicalProperties', physical),
    (fake_adsk.Matrix3D, 'setWithArray', set_with_array),
    (fake_adsk.Matrix3D, 'asArray', lambda matrix: [v for row in matrix.cells for v in row]),
    (fake_adsk.Documents, 'add', None),
]


def install(test):
    """Fresh fake modules whose designs hold components, until `test` ends; returns the
    world."""
    world = fake_adsk.install()

    def add(documents, kind):
        design = PLAIN_DESIGN()
        equip(design.rootComponent, design, world)
        documents.application.activeProduct = design

    for owner, name, value in PATCHES:
        if name in vars(owner):
            test.addCleanup(setattr, owner, name, vars(owner)[name])
        else:
            test.addCleanup(delattr, owner, name)
        setattr(owner, name, add if value is None else value)
    world.measures = {key: (lambda body, key=key: shape_of(body)[key])
                      for key in ('volume', 'area', 'low', 'high', 'faces')}
    return world
