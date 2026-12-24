# --- components ----------------------------------------------------------------------------
# A design with several components. Each history is built inside a Fusion component of its own,
# in that component's coordinates, and compared with its own finished shape; a component that
# fails comes in as that shape, alone. The component is placed wherever the design has it.
# The calls that place components, build in them, and read their bodies, and an import into a
# component, were measured on Fusion 2707.1.38. Calls marked "unverified" have not been run.

# How far a placement read back may be off: in a rotation's cells, and in cm.
PLACE_TOLERANCE = 1e-6

# What the design's one Ctx made that every component's Ctx reads: parameters are design-wide.
SHARED = ('parameters', 'renames', 'values', 'parameter_names')

WORSE = {'rebuilt': 0, 'not_run': 1, 'failed': 2}


def matrix_cells(transform):
    """Rows of a rotation and a translation in mm, as the 16 numbers of a Fusion matrix,
    row by row, in cm."""
    cells = []
    for row in transform:
        cells.extend([float(row[0]), float(row[1]), float(row[2]), float(row[3]) / 10.0])
    return cells + [0.0, 0.0, 0.0, 1.0]


def matrix3d(adsk_module, transform):
    matrix = adsk_module.core.Matrix3D.create()
    if not matrix.setWithArray(matrix_cells(transform)):
        raise RuntimeError('Fusion did not accept the placement')
    return matrix


def placed_wrong(occurrence, transform):
    """Whether the occurrence reads back somewhere else; None when it cannot be read."""
    for name in ('transform2', 'transform'):
        try:
            found = list(getattr(occurrence, name).asArray())
        except (RuntimeError, AttributeError):
            continue
        return any(abs(a - b) > PLACE_TOLERANCE
                   for a, b in zip(found, matrix_cells(transform)))
    return None


def component_context(main, component):
    """A Ctx that builds inside `component`, with the design's parameters."""
    ctx = Ctx(main.adsk, main.app, main.design, component)
    for key in SHARED:
        setattr(ctx, key, getattr(main, key))
    return ctx


class Assembly:
    """What building the components has found so far."""

    def __init__(self, main, design, steps):
        self.main = main
        self.design = design
        self.steps = steps  # the finished shape of each part, or None
        self.outcomes = [['not_run', None] for _ in design['rows']]
        self.recorded = set()  # rows a component has reported
        self.parts = []  # one summary for each component built
        self.replaced = []  # components whose finished shape was brought in
        self.notes = []
        self.built = []
        self.wrong = []  # placements that read back elsewhere

    def record(self, index, outcome, reason):
        """A sketch two components use is one step; its worst outcome counts."""
        known = self.outcomes[index]
        if index not in self.recorded or WORSE[outcome] > WORSE[known[0]]:
            self.outcomes[index] = [outcome, reason]
        self.recorded.add(index)

    def fail(self, indices, why):
        """Put a failure on a step, so that the result cannot read as a match. False without
        a step to put it on."""
        if any(self.outcomes[i][0] == 'failed' for i in indices):
            return True
        waiting = [i for i in indices if self.outcomes[i][0] == 'not_run']
        if not indices:
            return False
        self.outcomes[waiting[0] if waiting else indices[-1]] = ['failed', why]
        return True

    def build(self, number, component):
        part = self.design['parts'][number]
        ctx = component_context(self.main, component)
        indices = [i for i in part['rows'] if not self.design['rows'][i].get('suppressed')]
        data = {'name': self.design['name'], 'stop': part.get('stop'),
                'rows': [self.design['rows'][i] for i in part['rows']]}
        summary = {'name': part['name'], 'component': part['component'], 'ok': False,
                   'finished_shape': False, 'stopped': None, 'differs': None,
                   'shape_differs': [], 'import_failed': None, 'leftovers': False,
                   'kept_as_numbers': 0, 'dropped_constraints': 0, 'indices': indices}
        self.parts.append(summary)
        try:
            run = finish_run(ctx, data, self.steps[number], part.get('expected'))
        except Exception as error:
            why = '%s: %s' % (type(error).__name__, error)
            summary['stopped'] = {'step': part['name'], 'why': why}
            self.notes.append('component "%s": %s' % (part['name'], why))
            self.fail(indices, why)
            return
        for index, step in zip(indices, run['steps']):
            self.record(index, step['outcome'], step['reason'])
        for key in ('finished_shape', 'stopped', 'differs', 'shape_differs', 'import_failed',
                    'leftovers', 'kept_as_numbers', 'dropped_constraints'):
            summary[key] = run[key]
        self.built.extend(run['built'])
        self.notes.extend('component "%s": %s' % (part['name'], note) for note in run['notes'])
        matches = None if part.get('expected') is None else run['differs'] == []
        summary['ok'] = False if run['stopped'] or run['leftovers'] else matches
        if run['finished_shape']:
            self.replaced.append(component)
        elif summary['ok'] is False:
            why = run['stopped']['why'] if run['stopped'] else \
                'the component "%s" differs from the original in: %s' % (
                    part['name'], ', '.join(run['differs'] or ['what was left over']))
            summary['unreplaced'] = why

    def place(self, root):
        """Build each component's history and put the component everywhere it stands."""
        numbers = {part['component']: n for n, part in enumerate(self.design['parts'])}
        made = {0: root}
        # The design's own history first, while no component stands in it to be measured.
        if 0 in numbers:
            self.build(numbers[0], root)
        for entry in self.design['components']:
            component = None
            for place in entry['occurrences']:
                occurrences = made[place['parent']].occurrences
                transform = matrix3d(self.main.adsk, place['transform'])
                if component is None:
                    occurrence = occurrences.addNewComponent(transform)
                else:
                    occurrence = occurrences.addExistingComponent(component, transform)
                if not occurrence:
                    raise RuntimeError('Fusion did not place the component "%s"' % entry['name'])
                if placed_wrong(occurrence, place['transform']):
                    self.wrong.append(entry['name'])
                if component is None:
                    component = made[entry['id']] = occurrence.component
                    try:
                        component.name = entry['name']
                        # Fusion numbers a name that is taken: "Frame (1)".
                        if component.name != entry['name']:
                            self.notes.append('the component "%s" is named "%s" in Fusion'
                                              % (entry['name'], component.name))
                    except (RuntimeError, AttributeError):
                        self.notes.append('could not name the component "%s"' % entry['name'])
                    if entry['id'] in numbers:
                        # Built before the second placement, and before any component in it.
                        self.build(numbers[entry['id']], component)


def shown_bodies(root, replaced):
    """Every body of the design where it stands, without the rebuilt bodies that a finished
    shape replaced."""
    bodies = [body for body in root.bRepBodies
              if root not in replaced or body.isLightBulbOn]
    # A body seen through an occurrence shows its own light bulb, not the occurrence's.
    for occurrence in root.allOccurrences:
        hidden = occurrence.component in replaced
        for body in occurrence.bRepBodies:
            source = getattr(body, 'nativeObject', None)
            if not hidden or (body if source is None else source).isLightBulbOn:
                bodies.append(body)
    return bodies


def finish_assembly(main, design, steps, step, expected):
    work = Assembly(main, design, steps)
    root = main.root
    failed = None
    try:
        work.place(root)
    except Exception as error:
        failed = 'the components could not be placed: %s: %s' % (type(error).__name__, error)
        work.notes.insert(0, failed)
    measured, differs = None, None
    try:
        measured = measure(main.adsk, shown_bodies(root, work.replaced))
        if expected is not None:
            differs = differences(measured, expected)
    except Exception as error:
        failed = failed or 'the design could not be measured: %s: %s' % (
            type(error).__name__, error)
        work.notes.insert(0, failed)
    if work.wrong:
        failed = failed or 'the component "%s" was not placed where the design has it' \
            % work.wrong[0]
        work.notes.insert(0, failed)
    if differs:
        work.notes.insert(0, 'the design differed from the original in: %s' % ', '.join(differs))
    unreplaced = [part for part in work.parts if part.get('unreplaced')]
    everything = [i for part in design['parts'] for i in part['rows']
                  if not design['rows'][i].get('suppressed')]
    everything = sorted(set(everything))
    imported, import_failed, shape_differs, no_step = None, None, [], None
    if (failed or differs or unreplaced) and step is not None:
        # The components cannot be trusted together: the whole finished shape comes in.
        try:
            for occurrence in root.occurrences:
                occurrence.isLightBulbOn = False
            imported, import_failed = bring_in(main, step)
            if imported is not None:
                measured = measure(main.adsk, imported)
                if expected is not None:
                    shape_differs = differences(measured, expected)
        except Exception as error:
            import_failed = str(error)
    if imported is None:
        for part in unreplaced:
            if not work.fail(part['indices'], part['unreplaced']):
                no_step = part['unreplaced']
        if (failed or differs) and not unreplaced:
            why = failed or 'the design differs from the original in: %s' % ', '.join(differs)
            if not work.fail(everything, why):
                no_step = why
    stopped = next((part['stopped'] for part in work.parts if part['stopped']), None)
    if failed and not stopped:
        stopped = {'step': design['name'], 'why': failed}
    leftovers = any(part['leftovers'] for part in work.parts)
    finished_shape = imported is not None or bool(work.replaced)
    result = report({'name': design['name'], 'rows': design['rows']}, [], None,
                    finished_shape, measured)
    steps_out = []
    for row, (outcome, reason) in zip(design['rows'], work.outcomes):
        if not row.get('suppressed'):
            steps_out.append({'id': row.get('id'), 'name': step_name(row), 'outcome': outcome,
                              'reason': reason})
    for part in work.parts:
        part.pop('indices')
        part.pop('unreplaced', None)
    notes = main.notes + work.notes
    result.update({
        'steps': steps_out, 'built': work.built, 'stopped': stopped, 'leftovers': leftovers,
        'components': work.parts, 'notes': notes[:200], 'differs': differs,
        'shape_differs': shape_differs, 'import_failed': import_failed,
        'whole_shape': imported is not None,
        'kept_as_numbers': main.kept + sum(p['kept_as_numbers'] for p in work.parts),
        'dropped_constraints': sum(p['dropped_constraints'] for p in work.parts),
        'ok': (differs == [] and not stopped and not leftovers and not failed
               and imported is None and len(work.parts) == len(design['parts'])
               and all(p['ok'] for p in work.parts))})
    if no_step:
        result['error'] = no_step
    return result


def assembly_message(result):
    lines = ['%s: %d components.' % (result['design'], len(result['components']))]
    for part in result['components']:
        if part['ok']:
            state = 'matches'
        elif part['finished_shape']:
            state = 'came in as its finished shape'
        elif part['ok'] is None and not part['stopped']:
            state = 'was built, with nothing to compare it with'
        else:
            state = 'DIFFERS from the original'
        if part['stopped']:
            state += ' (stopped at "%s": %s)' % (part['stopped']['step'], part['stopped']['why'])
        lines.append('"%s" %s.' % (part['name'], state))
    if result['ok']:
        lines.append('The design matches: volume, area, box, center of mass, and body count.')
    elif result['differs'] is None and not result['stopped'] and not result['finished_shape']:
        lines.append('There is nothing to compare the whole design with.')
    else:
        missed = result['shape_differs'] if result['whole_shape'] else result['differs']
        if result['finished_shape'] and not missed and not result['import_failed']:
            lines.append('Finished shapes stand for what could not be rebuilt; the rebuilt '
                         'bodies are hidden.')
        else:
            lines.append('The design DIFFERS from the original. Do not use it as is.')
    if result['import_failed']:
        lines.append('The finished shape could not be brought in: %s.' % result['import_failed'])
    if result['leftovers']:
        lines.append('Some parts that should have been removed are still in the design.')
    return '\n'.join(lines)


def run_assembly(context, data, steps, step, expected):
    app = adsk.core.Application.get()
    ui = app.userInterface
    try:
        app.documents.add(adsk.core.DocumentTypes.FusionDesignDocumentType)
        design = adsk.fusion.Design.cast(app.activeProduct)
        design.designType = adsk.fusion.DesignTypes.ParametricDesignType
        design.unitsManager.distanceDisplayUnits = adsk.fusion.DistanceUnits.MillimeterDistanceUnits
        main = Ctx(adsk, app, design, design.rootComponent)
        main.create_parameters(data.get('parameters') or [])
        result = finish_assembly(main, data, steps, step, expected)
        if isinstance(context, dict) and context.get('design'):
            result['design'] = context['design']
        write_result(context, result)
        # An unattended run has a result file and no one to close a message.
        if not result_path(context):
            ui.messageBox(assembly_message(result))
    except Exception:
        text = traceback.format_exc()
        result = report(data, [], None, False, None)
        if isinstance(context, dict) and context.get('design'):
            result['design'] = context['design']
        result.update({'ok': False, 'error': text})
        write_result(context, result)
        if not result_path(context):
            ui.messageBox('The rebuild did not finish:\n' + text)
