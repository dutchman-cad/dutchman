# -*- coding: utf-8 -*-
# Dutchman rebuild script for Autodesk Fusion. Run it from Utilities > Scripts and Add-Ins.
# It builds the part step by step in a new design. A step it cannot build is replaced by the
# finished shape, which is embedded below, and named in the closing message.
# Only the public scripting API is used. Measuring, the result file, and the plain forms of the
# common steps were run on Fusion 2707.1.38. Calls marked "unverified" have not been run.
import json
import math
import os
import re
import sys
import tempfile
import traceback

import adsk.core
import adsk.fusion

HANDLERS = {}

# Sizes are in mm and degrees here; Fusion's own lengths are cm.
MAX_ROWS = 10000
MAX_PARAMETERS = 10000
MAX_SKETCH_ITEMS = 100000
MAX_EXPRESSION = 4096
MAX_DEPTH = 64
ON_GEOMETRY = 1e-4  # cm
END_JOIN = 1e-4  # mm; curve ends this close are one corner, as in SolidCraft
RELATIVE_TOLERANCE = 1e-6
BOX_TOLERANCE = 1e-3  # mm
CENTER_TOLERANCE = 1e-3  # mm
SIDE_TOLERANCE = 1e-4  # mm; the center of mass, where it alone tells two shapes apart
# The check after each step: relative for the volume, mm for the box.
STEP_TOLERANCE = {'volume': 1e-6, 'box': 1e-3}
# Fusion 2707.1.38 measured the area inside an exact fixed spline 2.2e-6 small, and so the
# volume pulled from it, the same at every accuracy level. A body whose free-form edges are
# found on the drawn splines may differ by a little over twice that: one curve was measured.
SPLINE_TOLERANCE = 5e-6
CURVE_GAP = 1e-6  # mm; how far an edge may lie from its spline (Fusion held one to 3e-12)
# The edges that have an exact form of their own. Any other has to be a drawn spline.
PLAIN_EDGES = ('Line3D', 'Circle3D', 'Arc3D', 'Ellipse3D', 'EllipticalArc3D')
SPLINE_NOTE = ('Fusion measures a spline slightly small, so a volume or an area here is off by a '
               'few millionths; we checked instead that Fusion\'s edges lie on the spline')


class Unsupported(Exception):
    """This step cannot be built; the message is a plain reason."""


# --- expressions ---------------------------------------------------------------------------
# SolidCraft's expression rules, read the same way: values carry their
# powers of length and angle, held in mm and radians. Nothing is executed. Each value also
# keeps the same expression in Fusion's words, or None when Fusion has none.

FUSION_UNITS = {'mm': 'mm', 'cm': 'cm', 'm': 'm', 'um': 'micron', 'µm': 'micron', 'nm': 'nm',
                'in': 'in', 'inch': 'in', 'ft': 'ft', 'yd': 'yd', 'mil': 'mil', 'deg': 'deg',
                'rad': 'rad'}
LENGTH, ANGLE, MASS, NUMBER = (1, 0, 0), (0, 1, 0), (0, 0, 1), (0, 0, 0)
RADIANS = math.pi / 180.0
# name: (powers, size in mm, radians, or grams)
UNITS = {'mm': (LENGTH, 1.0), 'cm': (LENGTH, 10.0), 'm': (LENGTH, 1000.0),
         'um': (LENGTH, 0.001), 'µm': (LENGTH, 0.001), 'in': (LENGTH, 25.4),
         'inch': (LENGTH, 25.4), 'ft': (LENGTH, 304.8), 'yd': (LENGTH, 914.4),
         'km': (LENGTH, 1e6), 'mil': (LENGTH, 0.0254), 'nm': (LENGTH, 1e-6),
         'deg': (ANGLE, RADIANS), 'rad': (ANGLE, 1.0), 'g': (MASS, 1.0), 'kg': (MASS, 1000.0),
         'lb': (MASS, 453.59237), 'ml': ((3, 0, 0), 1000.0)}
for _name, _size in (('mm', 1.0), ('cm', 10.0), ('m', 1000.0), ('in', 25.4), ('ft', 304.8)):
    UNITS[_name + '²'] = ((2, 0, 0), _size ** 2)
    UNITS[_name + '³'] = ((3, 0, 0), _size ** 3)
FUNCTION_NAMES = ('sin', 'cos', 'tan', 'asin', 'acos', 'atan', 'atan2', 'sqrt', 'abs', 'min',
                  'max', 'floor', 'ceil', 'round', 'if', 'lt', 'le', 'gt', 'ge', 'eq', 'ne',
                  'exp', 'sinh', 'cosh', 'tanh', 'asinh', 'acosh', 'atanh', 'ln', 'log',
                  'log10', 'sign', 'hypot', 'pow', 'trunc', 'mod')
# Functions Fusion's expressions share; any other is written as its value.
FUSION_FUNCTIONS = {'sin', 'cos', 'tan', 'asin', 'acos', 'atan', 'sqrt', 'abs', 'min', 'max',
                    'floor', 'ceil', 'round', 'exp', 'ln', 'sign', 'pow'}
CONSTANTS = {'pi': math.pi, 'PI': math.pi}


def unit_of(name):
    return UNITS.get('µm' if name == '\u03bcm' else name)


def plain(value):
    return '%.15g' % value


def definition_cut(text):
    """The text without a leading `=`, `name =`, or the name in `(name = x) / 2`."""
    stripped = text.lstrip()
    if stripped.startswith('='):
        return stripped[1:]
    found = re.match(r'(\(?)\s*[^\W\d][\w.]*\s*=(?!=)', stripped)
    return found.group(1) + stripped[found.end():] if found else stripped


def lex(text):
    """(kind, value, start, end) tokens; kind is 'num', 'id', or 'op'."""
    text = str(text)
    if len(text.encode('utf-8')) > MAX_EXPRESSION:
        raise Unsupported('an expression is too long')
    text = definition_cut(text)
    s = ''.join(chr(ord(c) - 0xFEE0) if c in '％（）＊＋，－．／０１２３４５６７８９＾' else
                ' ' if c == '\u3000' else c for c in text)
    out, calls, i, size = [], [], 0, len(s)

    def at(k):
        return s[k] if 0 <= k < size else ''

    def digit(k):
        return '0' <= at(k) <= '9'

    while i < size:
        c = s[i]
        in_call = bool(calls) and calls[-1]
        leading = (c == ',' and not in_call and digit(i + 1)
                   and (not out or (out[-1][0] == 'op' and out[-1][1] in '(+-*/^')))
        if c.isspace():
            i += 1
        elif digit(i) or c == '.' or leading:
            start = i
            i += 1 if leading else 0
            while digit(i) or at(i) == '.':
                i += 1
            if (not in_call and not leading and '.' not in s[start:i] and digit(i - 1)
                    and at(i) == ',' and digit(i + 1)):
                i += 1
                while digit(i):
                    i += 1
            if at(i) in ('e', 'E'):
                first = i + (2 if at(i + 1) in ('+', '-') else 1)
                if digit(first):
                    i = first
                    while digit(i):
                        i += 1
            word = s[start:i]
            try:
                value = float(word.replace(',', '.'))
            except ValueError:
                raise Unsupported('"%s" is not a number' % word[:40])
            if re.fullmatch(r'[0-9]+', word):
                mixed = re.compile(r'[ \t]+([0-9]+)/([0-9]+)').match(s, i)
                if mixed:
                    end = mixed.end()
                    goes_on = (at(end) == '.'
                               or (not in_call and at(end) == ',' and digit(end + 1))
                               or (at(end) in ('e', 'E') and (digit(end + 1)
                                                              or at(end + 1) in ('-', '+'))))
                    n, d = int(mixed.group(1)), int(mixed.group(2))
                    if d and n < d and not goes_on:
                        value, i = value + n / d, end
            out.append(('num', value, start, i))
        elif c.isalpha() or c == '_':
            start = i
            while at(i).isalnum() or at(i) == '_':
                i += 1
            while at(i) == '.' and (at(i + 1).isalpha() or at(i + 1) == '_'):
                i += 1
                while at(i).isalnum() or at(i) == '_':
                    i += 1
            # A unit's square or cube sign is not alphanumeric to every reader.
            if at(i) in ('²', '³'):
                i += 1
            out.append(('id', s[start:i], start, i))
        else:
            word = {'°': 'deg', '"': 'in', '″': 'in', "'": 'ft', '′': 'ft'}.get(c)
            op = {'×': '*', '·': '*', '÷': '/', '−': '-', ';': ','}.get(c, c)
            if word:
                out.append(('id', word, i, i + 1))
            elif op in '+-*/^(),%':
                if op == '(':
                    calls.append(bool(out) and out[-1][0] == 'id')
                elif op == ')' and calls:
                    calls.pop()
                out.append(('op', op, i, i + 1))
            else:
                raise Unsupported('the expression "%s" is not supported yet' % text[:80])
            i += 1
    return out


def references(text):
    """The parameter names an expression reads."""
    items = lex(text)
    return [value for at, (kind, value, _, _) in enumerate(items)
            if kind == 'id' and unit_of(value) is None and value not in CONSTANTS
            and not (at + 1 < len(items) and items[at + 1][:2] == ('op', '('))]


class Value:
    def __init__(self, v, dims=NUMBER, text=None, atom=True, literal=False, unit=None):
        self.v = v
        self.dims = dims
        self.text = text  # in Fusion's words, or None
        self.atom = atom  # needs no parentheses as an operand
        self.literal = literal  # a bare written number
        self.unit = unit  # a unit written alone, such as mm or mm^2

    def wrapped(self):
        if self.text is None or self.atom:
            return self.text
        return '(%s)' % self.text


def joined(left, symbol, right):
    if left is None or right is None:
        return None
    return left + symbol + right


class Defaults:
    """What a bare number means next to a value: the parameter's unit, else mm and degrees."""

    def __init__(self, unit_name=''):
        self.length, self.angle = 'mm', 'deg'
        known = unit_of(unit_name)
        if known and known[0] == LENGTH:
            self.length = unit_name
        elif known and known[0] == ANGLE:
            self.angle = unit_name
        self.named = unit_name if known else None

    def scale(self, dims):
        """The size of a bare number with these powers, and how Fusion writes its unit. An area
        or a volume follows its own parameter's unit, else the millimeter the rows are in,
        never a length parameter's unit."""
        if dims == ANGLE:
            return UNITS[self.angle][1], self.angle
        named = self.named and unit_of(self.named)
        if dims == MASS:
            return (named[1] if named and named[0] == MASS else 1000.0), None
        if dims == LENGTH:
            return UNITS[self.length][1], FUSION_UNITS.get(self.length)
        if dims not in ((2, 0, 0), (3, 0, 0)):
            return 1.0, None
        own = self.named if named and named[0] == dims else None
        # Fusion has no milliliter; a cubic centimeter is the same size.
        power = '^%d' % dims[0]
        if own is None:
            return 1.0, 'mm' + power
        word = 'cm' if own == 'ml' else FUSION_UNITS.get(own[:-1])
        return named[1], None if word is None else word + power

    def promote(self, value, dims):
        """A bare number read with the powers of its neighbor."""
        if value.dims != NUMBER or dims == NUMBER:
            return value
        size, word = self.scale(dims)
        text = None
        if value.text is not None and word:
            text = '%s %s' % (value.text, word) if value.literal else \
                '%s * (1 %s)' % (value.wrapped(), word)
        return Value(value.v * size, dims, text, atom=value.literal)


class Evaluator:
    def __init__(self, text, lookup, defaults=None, renames=None, depth=0):
        self.items = lex(text)
        self.at = 0
        self.lookup = lookup  # name -> (value, powers)
        self.defaults = defaults or Defaults()
        self.renames = renames or {}
        self.depth = depth

    def token(self, k):
        return self.items[k][:2] if 0 <= k < len(self.items) else (None, None)

    def peek(self):
        return self.token(self.at)

    def take(self, symbol):
        if self.peek() == ('op', symbol):
            self.at += 1
            return True
        return False

    def enter(self):
        self.depth += 1
        if self.depth > MAX_DEPTH:
            raise Unsupported('an expression nests too deeply')

    def value(self):
        if not self.items:
            raise Unsupported('an expression is empty')
        result = self.total()
        if self.at != len(self.items):
            raise Unsupported('an expression is not supported yet')
        if not math.isfinite(result.v):
            raise Unsupported('an expression has no finite value')
        return result

    def of_kind(self, dims):
        """The whole expression as a value with these powers."""
        result = self.value()
        if result.dims == dims:
            return result
        if result.dims != NUMBER:
            raise Unsupported('an expression has the wrong unit')
        return self.defaults.promote(result, dims)

    def total(self):
        self.enter()
        result = self.product()
        while self.peek() in (('op', '+'), ('op', '-')):
            symbol = self.items[self.at][1]
            self.at += 1
            a, b = self.same(result, self.product())
            result = Value(a.v + b.v if symbol == '+' else a.v - b.v, a.dims,
                           joined(a.text, ' %s ' % symbol,
                                  b.text if symbol == '+' or b.atom else b.wrapped()),
                           atom=False)
        self.depth -= 1
        return result

    def same(self, a, b):
        """Both values with the same powers, a bare number taking the other's."""
        if a.dims != NUMBER and b.dims != NUMBER and a.dims != b.dims:
            raise Unsupported('the units in an expression do not match')
        return self.defaults.promote(a, b.dims), self.defaults.promote(b, a.dims)

    def times(self, a, b, divide=False):
        if divide and b.v == 0:
            raise Unsupported('an expression divides by zero')
        dims = tuple(x - y if divide else x + y for x, y in zip(a.dims, b.dims))
        if any(abs(p) > 16 for p in dims):
            raise Unsupported('the unit powers are too large')
        right = b.wrapped()
        if b.unit is not None and right is not None and divide:
            right = '(%s)' % right
        return Value(a.v / b.v if divide else a.v * b.v, dims,
                     joined(a.text, ' / ' if divide else ' * ', right), atom=False)

    def product(self):
        result = self.signed(True)
        while True:
            if self.take('*'):
                result = self.times(result, self.signed(True))
            elif self.take('/'):
                result = self.times(result, self.signed(True), True)
            elif self.take('%'):
                result = self.modulo(result, self.signed(True))
            elif self.peek()[0] in ('id', 'num') or self.peek() == ('op', '('):
                result = self.times(result, self.signed(True))
            else:
                return result

    def signed(self, glue):
        if self.peek() in (('op', '-'), ('op', '+')):
            negate = self.items[self.at][1] == '-'
            self.at += 1
            self.enter()
            value = self.signed(glue)
            self.depth -= 1
            if not negate:
                return value
            text = None if value.text is None else '-' + value.wrapped()
            return Value(-value.v, value.dims, text, literal=value.literal)
        return self.power(glue)

    def unit_at(self, k):
        kind, value = self.token(k)
        return kind == 'id' and unit_of(value) is not None and self.token(k + 1) != ('op', '(')

    def closed_up(self, a, b):
        return all(self.items[k][3] == self.items[k + 1][2] for k in range(a, b))

    def after_division(self, k):
        while k > 0 and self.token(k - 1) in (('op', '+'), ('op', '-')):
            k -= 1
        return k > 0 and self.token(k - 1) == ('op', '/')

    def power(self, glue):
        is_number = self.peek()[0] == 'num'
        start = self.at
        base = self.atom()
        if glue and is_number:
            # `1/2 in` is half an inch; after a division, only when written closed up.
            if (self.peek() == ('op', '/') and self.token(self.at + 1)[0] == 'num'
                    and self.unit_at(self.at + 2)
                    and (not self.after_division(start) or self.closed_up(start, self.at + 1))):
                divisor = self.items[self.at + 1][1]
                self.at += 2
                base = self.times(base, Value(divisor, text=plain(divisor), literal=True), True)
            if self.unit_at(self.at):
                feet = unit_of(self.items[self.at][1]) == (LENGTH, 304.8)
                unit = self.power(False)
                whole = self.times(base, unit)
                if base.literal and unit.unit is not None:
                    whole = Value(whole.v, whole.dims, '%s %s' % (base.text, unit.unit))
                return self.with_inches(whole) if feet else whole
        if self.take('^'):
            self.enter()
            exponent = self.signed(False)
            self.depth -= 1
            return self.raised(base, exponent)
        return base

    def with_inches(self, feet):
        """`5' 3"` and `5 ft 3 1/2 in` are one length."""
        start = self.at
        if feet.dims != LENGTH or self.token(start)[0] != 'num':
            return feet
        fraction = self.token(start + 1) == ('op', '/') and self.token(start + 2)[0] == 'num'
        kind, name = self.token(start + (3 if fraction else 1))
        if kind != 'id' or unit_of(name) != (LENGTH, 25.4):
            return feet
        inches = self.power(True)
        if inches.dims != LENGTH:
            self.at = start
            return feet
        text = joined(feet.text, ' + ', inches.text)
        return Value(feet.v + inches.v, LENGTH, None if text is None else '(%s)' % text)

    def raised(self, base, exponent):
        if exponent.dims != NUMBER:
            raise Unsupported('an exponent must be a plain number')
        n = exponent.v
        whole = int(round(n)) if abs(n - round(n)) < 1e-12 and abs(n) < 16 else 0
        if base.dims != NUMBER and whole == 0 and n != 0:
            raise Unsupported('a value with units needs a small whole exponent')
        try:
            v = math.pow(base.v, n)
        except (OverflowError, ValueError, ZeroDivisionError):
            raise Unsupported('an expression has no finite value')
        dims = tuple(p * whole for p in base.dims)
        unit = None
        if base.unit is not None and exponent.literal and n == whole:
            unit = '%s^%d' % (base.unit, whole)
            return Value(v, dims, '1 ' + unit, unit=unit)
        return Value(v, dims, joined(base.wrapped(), ' ^ ', exponent.wrapped()), atom=False)

    def atom(self):
        kind, word = self.peek()
        self.at += 1
        if kind == 'num':
            return Value(word, text=plain(word), literal=True)
        if (kind, word) == ('op', '('):
            inner = self.total()
            if not self.take(')'):
                raise Unsupported('an expression is missing a parenthesis')
            return Value(inner.v, inner.dims,
                         None if inner.text is None else '(%s)' % inner.text)
        if kind != 'id':
            raise Unsupported('an expression is not supported yet')
        if self.take('('):
            arguments = []
            if not self.take(')'):
                while True:
                    if len(arguments) >= 64:
                        raise Unsupported('a function has too many arguments')
                    arguments.append(self.total())
                    if self.take(')'):
                        break
                    if not self.take(','):
                        raise Unsupported('an expression is missing a parenthesis')
            return self.call(word, arguments)
        if word in CONSTANTS:
            return Value(CONSTANTS[word], text='PI')
        known = unit_of(word)
        if known:
            written = FUSION_UNITS.get('µm' if word == '\u03bcm' else word)
            return Value(known[1], known[0], None if written is None else '1 ' + written,
                         unit=written)
        v, dims = self.lookup(word, self.depth)
        return Value(v, dims, self.renames.get(word))

    def modulo(self, a, b):
        a, b = self.same(a, b)
        if b.v == 0:
            raise Unsupported('an expression divides by zero')
        quotient = a.v / b.v
        nearest = round_away(quotient)
        if nearest and abs(nearest) < 1e12 and \
                abs(quotient - nearest) <= 4 * sys.float_info.epsilon * abs(nearest):
            return Value(0.0, a.dims)
        # The remainder that is never negative.
        remainder = math.fmod(a.v, b.v)
        return Value(remainder + abs(b.v) if remainder < 0 else remainder, a.dims)

    def call(self, name, arguments):
        if name not in FUNCTION_NAMES:
            raise Unsupported('the function "%s" is not supported yet' % name)
        try:
            result = self.apply(name, arguments)
        except (ValueError, OverflowError, ZeroDivisionError, IndexError):
            raise Unsupported('the function "%s" cannot take these values' % name)
        if not math.isfinite(result.v):
            raise Unsupported('an expression has no finite value')
        written = arguments
        if name in ('sin', 'cos', 'tan'):
            written = [self.defaults.promote(arguments[0], ANGLE)]
        elif name in ('min', 'max'):
            written = [self.defaults.promote(a, result.dims) for a in arguments]
        text = None
        if name in FUSION_FUNCTIONS and all(a.text is not None for a in written):
            text = '%s(%s)' % (name, '; '.join(a.text for a in written))
        return Value(result.v, result.dims, text)

    def apply(self, name, arguments):
        def fail():
            raise Unsupported('the function "%s" cannot take these values' % name)

        def number(a):
            return a.v if a.dims == NUMBER else fail()

        def same(a, b):
            a, b = self.same(a, b)
            return (a, b) if a.dims == b.dims else fail()

        if name in ('min', 'max'):
            best = arguments[0]
            for other in arguments[1:]:
                x, y = same(other, best)
                better = x.v < y.v if name == 'min' else x.v > y.v
                best = x if better else y
            return best
        if name == 'if':
            condition, then, otherwise = arguments
            chosen = number(condition)
            x, y = same(then, otherwise)
            return x if chosen != 0 else y
        if len(arguments) == 2:
            a, b = arguments
            if name == 'pow':
                return self.raised(a, b)
            if name == 'mod':
                return self.modulo(a, b)
            x, y = same(a, b)
            if name == 'atan2':
                return Value(math.atan2(x.v, y.v), ANGLE)
            if name == 'hypot':
                return Value(math.hypot(x.v, y.v), x.dims)
            if name in ('lt', 'le', 'gt', 'ge', 'eq', 'ne'):
                equal = abs(x.v - y.v) <= 1e-9 * max(abs(x.v), abs(y.v), 1.0)
                holds = {'lt': x.v < y.v and not equal, 'le': x.v < y.v or equal,
                         'gt': x.v > y.v and not equal, 'ge': x.v > y.v or equal,
                         'eq': equal, 'ne': not equal}[name]
                return Value(1.0 if holds else 0.0)
            return fail()
        if len(arguments) != 1:
            return fail()
        a = arguments[0]
        if name in ('sin', 'cos', 'tan'):
            if a.dims not in (NUMBER, ANGLE):
                return fail()
            angle = a.v * UNITS[self.defaults.angle][1] if a.dims == NUMBER else a.v
            turns = angle / (math.pi / 2)
            whole = round_away(turns)
            if whole and abs(whole) < 1e12 and \
                    abs(turns - whole) <= 4 * sys.float_info.epsilon * abs(whole):
                if name != 'tan':
                    table = (0.0, 1.0, 0.0, -1.0) if name == 'sin' else (1.0, 0.0, -1.0, 0.0)
                    return Value(table[int(whole) % 4])
                if int(whole) % 2 == 0:
                    return Value(0.0)
            return Value(getattr(math, name)(angle))
        if name in ('asin', 'acos', 'atan'):
            return Value(getattr(math, name)(number(a)), ANGLE)
        if name == 'sqrt':
            if any(p % 2 for p in a.dims) or a.v < 0:
                return fail()
            return Value(math.sqrt(a.v), tuple(p // 2 for p in a.dims))
        if name == 'abs':
            return Value(abs(a.v), a.dims)
        if name == 'sign':
            return Value(0.0 if a.v == 0 else math.copysign(1.0, a.v))
        if name in ('floor', 'ceil', 'round', 'trunc'):
            size = self.defaults.scale(a.dims)[0]
            x = a.v / size
            nearest = round_away(x)
            if abs(x - nearest) <= min(4 * sys.float_info.epsilon * abs(nearest), 0.125):
                x = nearest
            made = nearest if name == 'round' and x == nearest else \
                {'floor': math.floor, 'ceil': math.ceil, 'round': round_away,
                 'trunc': math.trunc}[name](x)
            return Value(float(made) * size, a.dims)
        x = number(a)
        if name == 'ln':
            return Value(math.log(x)) if x > 0 else fail()
        if name in ('log', 'log10'):
            return Value(math.log10(x)) if x > 0 else fail()
        return Value(getattr(math, name)(x))


def round_away(x):
    """Round half away from zero."""
    whole = math.trunc(x)
    if abs(x - whole) >= 0.5:
        whole += 1 if x > 0 else -1
    return float(whole)


def kind_of(unit_name):
    """The powers a value in this unit has, and the number one reported unit is."""
    if unit_name in ('', None, 'none', 'unitless'):
        return NUMBER, 1.0
    if unit_name in ('deg', 'rad', '°', 'degree', 'degrees'):
        return ANGLE, RADIANS
    known = unit_of(unit_name)
    if known is None or known[0] == LENGTH:
        return LENGTH, 1.0
    return known[0], 1.0


def internal(number, unit_name):
    """A value in mm or degrees as Fusion holds it: cm or radians."""
    dims = kind_of(unit_name)[0]
    if dims == ANGLE:
        return number * RADIANS
    return number / 10.0 ** dims[0]


def close(a, b):
    return abs(a - b) <= 1e-9 * max(abs(a), abs(b), 1.0)


# Names Fusion refused as "param name is not valid".
FUSION_REFUSED = frozenset(('A', 'H', 'R', 'T', 'W', 'mm', 'in', 'PI', 'deg', 'Gauss'))


def free_name(name, used):
    """`name` with as many underscores after it as it takes to be new."""
    while name in used:
        name += '_'
    return name


def safe_name(name, used):
    """A parameter name Fusion accepts, not yet in `used`."""
    text = re.sub(r'[^A-Za-z0-9_]', '_', str(name))[:100]
    reserved = (set(FUNCTION_NAMES) | set(UNITS) | set(CONSTANTS) | set(FUSION_UNITS.values())
                | {'e', 'E'})
    # dN names are the ones Fusion gives its own model parameters.
    if not re.match(r'[A-Za-z]', text) or re.match(r'd\d+$', text):
        text = 'p_' + text
    # Units and constants, which Fusion refuses as names.
    elif text in reserved or text in FUSION_REFUSED:
        text += '_'
    candidate, number = text, 1
    while candidate in used:
        number += 1
        candidate = '%s_%d' % (text, number)
    used.add(candidate)
    return candidate


# --- vectors -------------------------------------------------------------------------------

def add(a, b):
    return [a[i] + b[i] for i in range(3)]


def sub(a, b):
    return [a[i] - b[i] for i in range(3)]


def scale(a, k):
    return [v * k for v in a]


def dot(a, b):
    return sum(a[i] * b[i] for i in range(3))


def cross(a, b):
    return [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]


def unit(a):
    length = math.sqrt(dot(a, a))
    if not length > 1e-12:
        raise Unsupported('a direction has no length')
    return [v / length for v in a]


ORIGIN_FRAMES = {'XY': ([1, 0, 0], [0, 1, 0]), 'XZ': ([1, 0, 0], [0, 0, -1]),
                 'YZ': ([0, 1, 0], [0, 0, 1])}
WORLD_AXES = {'X': [1, 0, 0], 'Y': [0, 1, 0], 'Z': [0, 0, 1]}

# Keys every saved feature may have that do not change the shape its own step builds.
COMMON_KEYS = {
    # Identity, and the component the reader already grouped the rows by.
    'id', 'name', 'type', 'suppressed', 'component', 'started_component', 'made_component',
    # Body names, and which piece of a split body takes which. They matter only to a later step
    # that names a body, and `Ctx.body` refuses a name whose piece is not certain.
    'body_names', 'requested_body_names', 'kept_names', 'requested_kept_names', 'split_names',
    'shell_piece_order', 'kernel_piece_order', 'least_face_piece_order', 'name_kept_by',
    'pattern_names_in_order',
    # Names of parameters, edges, and faces, and the order faces are named in. Picks are made
    # by their saved points, which must each find exactly one edge or face.
    'param_names', 'edge_names', 'face_names', 'plain_face_names', 'section_face_order',
    'plate_face_history',
    # Where a picked edge sat: it only narrows which edge a point means.
    'edge_refs',
    # Carried by a linked import only: names and cosmetic threads.
    'link_faces', 'link_threads',
    # The bodies a join, cut, or intersect is limited to, applied by `Ctx.participants`.
    'participants'}


def is_identity(matrix):
    try:
        return all(abs(value - (1 if i == j else 0)) <= 1e-12
                   for i, row in enumerate(matrix) for j, value in enumerate(row))
    except TypeError:
        return False


# Values of shape-changing keys that ask for what Fusion does anyway.
NEUTRAL = {'touching': lambda value: value == 'separate',
           'profile_frame': is_identity}


def only(mapping, allowed, what):
    """Refuse a setting this script does not apply, so none is dropped in silence."""
    for key, value in mapping.items():
        if key in allowed or str(key).startswith('_') or value in (None, False, [], ''):
            continue
        if key in NEUTRAL and NEUTRAL[key](value):
            continue
        raise Unsupported('the %s setting "%s" is not supported yet' % (what, key))


class SketchInfo:
    def __init__(self, sketch, row, frame):
        self.sketch = sketch
        self.row = row
        self.origin, self.x, self.y = frame
        self.normal = unit(cross(self.x, self.y))
        self.entities = []  # (Fusion curve, row curve id)
        self.curves = {}  # row curve index -> Fusion curve
        self.points = {}  # row point index -> Fusion sketch point
        # Which Fusion sketch axis the row's u runs along, and whether its normal is reversed.
        along_x = vector_list(sketch.xDirection)
        along_y = vector_list(sketch.yDirection)
        if abs(dot(unit(self.x), along_x)) > 0.99999:
            self.swapped = False
        elif abs(dot(unit(self.x), along_y)) > 0.99999:
            self.swapped = True
        else:
            self.swapped = None
        self.flip = dot(cross(along_x, along_y), self.normal) < 0

    def model(self, uv):
        return add(self.origin, add(scale(self.x, uv[0]), scale(self.y, uv[1])))

    def curve_id(self, entity):
        token = entity.entityToken
        for known, name in self.entities:
            if known.entityToken == token or known == entity:
                return name
        return None


def vector_list(value):
    return [value.x, value.y, value.z]


def vec3(value):
    if isinstance(value, dict):
        value = [value.get('x'), value.get('y'), value.get('z')]
    if not isinstance(value, (list, tuple)) or len(value) != 3:
        raise Unsupported('a position is not supported yet')
    return value


class Ctx:
    def __init__(self, adsk_module, app, design, root):
        self.adsk = adsk_module
        self.app = app
        self.design = design
        self.root = root
        self.objects = {}
        self.rows = {}
        self.copies = {}  # pattern id -> its Fusion features, where it has more than one
        self.names = {}
        self.suppressed = set()  # ids and names of the steps the design suppresses
        self.bodies = {}
        self.sketches = {}
        self.splines = []  # (sketch origin, normal, points on the curve) of each drawn spline
        self.frames = {}  # construction feature id -> plane frame
        self.lines = {}  # construction feature id -> (origin, direction)
        self.loose = set()  # plane references whose sketch directions cannot be told
        self.loose_frames = set()  # construction plane feature ids like that
        self.loose_lines = set()  # construction axis feature ids with such a direction
        self.resolving = []  # the built planes being resolved
        self.parameters = {}  # source name -> saved parameter
        self.renames = {}  # source name -> Fusion name
        self.parameter_names = set()  # every Fusion name a parameter has or is to have
        self.values = {}
        self.planes = {}
        self.dropped = 0
        self.kept = 0  # expressions kept as numbers
        self.expected = {}  # Fusion text -> (value as Fusion holds it, plain number)
        self.stated = None  # the original's measures right after the step being built
        self.names_bound = False
        self.notes = []
        self.helpers = set()  # bodies a step is built from, which are not the design's
        self.body_number = 0
        self.uncertain = set()  # body names that may belong to another piece

    # parameters and values

    def lookup(self, name, depth=0):
        """A parameter's value in mm or radians, and its powers."""
        if name in self.values:
            if self.values[name] is None:
                raise Unsupported('the parameters depend on each other in a circle')
            return self.values[name]
        parameter = self.parameters.get(name)
        if parameter is None:
            raise Unsupported('the expression names "%s", which is not a known parameter' % name)
        unit_name = parameter.get('unit') or ''
        dims, size = kind_of(unit_name)
        stored = parameter.get('value')
        if isinstance(stored, (int, float)) and math.isfinite(stored):
            result = (float(stored) * size, dims)
        else:
            self.values[name] = None
            try:
                found = Evaluator(parameter.get('expression', ''), self.lookup,
                                  Defaults(unit_name), depth=depth).of_kind(dims)
            except Unsupported:
                del self.values[name]
                raise
            result = (found.v, dims)
        self.values[name] = result
        return result

    def evaluate(self, expr, unit_name=''):
        dims = kind_of(unit_name)[0]
        found = Evaluator(expr, self.lookup, Defaults(unit_name), self.renames).of_kind(dims)
        return found, dims

    def number(self, expr, unit_name='mm'):
        """The value of an expression in mm or degrees."""
        if isinstance(expr, (int, float)) and not isinstance(expr, bool):
            return float(expr)
        found, dims = self.evaluate(expr, unit_name)
        # 12 digits drop the noise of going through radians.
        return float('%.12g' % (found.v / RADIANS)) if dims == ANGLE else found.v

    def literal(self, expr, unit_name=''):
        """The plain number, as Fusion reads it."""
        suffix = ' ' + unit_name if unit_name else ''
        return plain(self.number(expr, unit_name)) + suffix

    def value_text(self, expr, unit_name=''):
        """The expression in Fusion's words, or its value when it has none."""
        if not isinstance(expr, (int, float)):
            text = self.evaluate(expr, unit_name)[0].text
            if text is not None:
                return text
            self.kept_as_number(expr)
        return self.literal(expr, unit_name)

    def value_source(self, expr, unit_name='mm'):
        """An expression to embed inside a larger one."""
        return expr if isinstance(expr, str) else (plain(expr) + ' ' + unit_name).strip()

    def kept_as_number(self, expr):
        self.kept += 1
        self.notes.append('expression kept as a number: "%s"' % str(expr)[:80])

    def checked(self, expr, unit_name=''):
        """Text for Fusion that Fusion reads as the value we expect."""
        text = self.value_text(expr, unit_name)
        if isinstance(expr, (int, float)) or text == self.literal(expr, unit_name):
            return text
        expected = internal(self.number(expr, unit_name), unit_name)
        try:
            read = self.design.unitsManager.evaluateExpression(text, unit_name)
        except RuntimeError:
            read = None
        if read is None or not close(read, expected):
            self.kept_as_number(expr)
            return self.literal(expr, unit_name)
        self.expected[''.join(text.split())] = (expected, self.literal(expr, unit_name))
        return text

    def value(self, expr, unit_name=''):
        return self.adsk.core.ValueInput.createByString(self.checked(expr, unit_name))

    def verify(self, parameter, expected, literal):
        """Set the plain number where Fusion computed something else from the expression."""
        if not close(parameter.value, expected):
            parameter.expression = literal
            self.kept += 1
            self.notes.append('expression kept as a number: Fusion read "%s" differently' % literal)

    def parameter_count(self):
        return self.root.modelParameters.count

    def verify_parameters(self, start):
        """Check the model parameters a step created against what its expressions mean."""
        parameters = self.root.modelParameters
        for index in range(start, parameters.count):
            parameter = parameters.item(index)
            known = self.expected.get(''.join(parameter.expression.split()))
            if known:
                self.verify(parameter, *known)

    def create_parameters(self, parameters):
        if len(parameters) > MAX_PARAMETERS:
            self.notes.append('too many parameters; values are used instead')
            return
        for parameter in parameters:
            self.parameters[parameter['name']] = parameter
        used = self.parameter_names = set()
        # Names that can stay are taken first, so that no renamed parameter takes one of them.
        order = sorted(self.parameters, key=lambda name: safe_name(name, set()) != name)
        names = {name: safe_name(name, used) for name in order}

        def needs(name):
            try:
                found = references(self.parameters[name].get('expression', ''))
            except Unsupported:
                return []
            return [other for other in found if other in names]

        ordered, state = [], {}
        for first in self.parameters:
            stack = [(first, False)]
            while stack:
                name, ready = stack.pop()
                if ready:
                    state[name] = 'done'
                    ordered.append(name)
                elif name not in state:
                    state[name] = 'open'
                    stack.append((name, True))
                    stack.extend((other, False) for other in needs(name) if other not in state)
        for name in ordered:
            self.create_parameter(name, names[name])

    def create_parameter(self, name, fusion_name):
        parameter = self.parameters[name]
        saved = parameter.get('unit') or ''
        dims, size = kind_of(saved)
        word = FUSION_UNITS.get(saved, '')
        canonical = 'deg' if dims == ANGLE else 'mm' if dims == LENGTH else ''
        expr = parameter.get('expression', '')
        try:
            v = self.lookup(name)[0]
        except Unsupported as error:
            self.notes.append('parameter %s was not created: %s' % (name, error))
            return
        number = v / size
        literal = (plain(number) + ' ' + canonical).strip()
        expected = internal(number, canonical)
        try:
            found = Evaluator(expr, self.lookup, Defaults(saved), self.renames).of_kind(dims)
            text = found.text
        except Unsupported:
            text = None
        refusal = ''
        # Fusion can refuse a name for reasons of its own, so one more name is tried.
        for retry in (False, True):
            candidate = free_name(fusion_name + '_', self.parameter_names) if retry \
                else fusion_name
            for attempt in (text, literal):
                if attempt is None:
                    continue
                try:
                    made = self.design.userParameters.add(
                        candidate, self.adsk.core.ValueInput.createByString(attempt), word, '')
                except RuntimeError as error:
                    made, refusal = None, ': %s' % error
                if made:
                    self.parameter_names.add(candidate)
                    self.renames[name] = candidate
                    if candidate != name:
                        self.notes.append('the parameter "%s" is named "%s" in Fusion'
                                          % (name, candidate))
                    if attempt != text and str(expr).strip():
                        self.kept_as_number(expr)
                    else:
                        self.verify(made, expected, literal)
                    return
        self.notes.append('parameter %s was not created%s' % (name, refusal))

    # geometry

    def point(self, xyz_mm):
        return self.adsk.core.Point3D.create(*[float(v) / 10.0 for v in xyz_mm])

    def vector(self, xyz):
        return self.adsk.core.Vector3D.create(*[float(v) for v in xyz])

    def numbers(self, value, unit_name='mm'):
        return [self.number(v, unit_name) for v in vec3(value)]

    def collection(self, items):
        result = self.adsk.core.ObjectCollection.create()
        for item in items:
            result.add(item)
        return result

    def operation(self, row):
        kinds = self.adsk.fusion.FeatureOperations
        names = {'new_body': kinds.NewBodyFeatureOperation, 'join': kinds.JoinFeatureOperation,
                 'cut': kinds.CutFeatureOperation, 'intersect': kinds.IntersectFeatureOperation}
        operation = row.get('operation') or 'new_body'
        if operation not in names:
            raise Unsupported('the operation "%s" is not supported yet' % operation)
        return names[operation]

    def shape(self):
        """What the design's solid bodies measure now."""
        return measure(self.adsk, all_bodies(self.root))

    def shape_is(self, before):
        """Whether the solid bodies still measure as they did in `before`."""
        now = self.shape()
        return now is before if now is None or before is None else not differences(now, before)

    def differs_here(self):
        """What differs from the original right after the step being built, when it is known."""
        return step_differences(self.shape(), self.stated) if self.stated else []

    def measures_like(self, stated):
        """Whether the design now measures as the original did here, the center of mass too."""
        bodies = all_bodies(self.root)
        measured = measure(self.adsk, bodies)
        return not allow_splines(self, bodies, measured, stated, step_differences) and all(
            abs(a - b) <= SIDE_TOLERANCE
            for a, b in zip((measured or NOTHING)['center_mm'] or (), stated['center_mm'])
        ) and bool(measured and measured['center_mm'])

    def body(self, name):
        body = self.bodies.get(name)
        if body is None:
            raise Unsupported('the body "%s" was not found' % name)
        if name in self.uncertain:
            raise Unsupported('which piece is the body "%s" is not certain' % name)
        return body

    def participants(self, row):
        if row.get('target_features'):
            raise Unsupported('targets chosen by feature are not supported yet')
        if (row.get('operation') or 'new_body') == 'new_body':
            return None
        names = row.get('targets') or row.get('participants') or []
        if '*' in names:
            # Every body, including any Fusion would skip on its own.
            return [body for body in self.root.bRepBodies if body.isSolid] or None
        return [self.body(name) for name in names] or None

    def edge_at(self, xyz_mm, ref=None):
        point = self.point(vec3(xyz_mm))
        found = []
        for body in self.root.bRepBodies:
            for edge in body.edges:
                evaluator = edge.evaluator
                ok, parameter = evaluator.getParameterAtPoint(point)
                if not ok:
                    continue
                ok, low, high = evaluator.getParameterExtents()
                slack = max(abs(high - low), 1.0) * 1e-6
                if not ok or not low - slack <= parameter <= high + slack:
                    continue
                ok, actual = evaluator.getPointAtParameter(parameter)
                if ok and actual.distanceTo(point) <= ON_GEOMETRY:
                    found.append((body, edge))
        if len(found) > 1 and ref:
            found = [pair for pair in found if self.edge_matches(pair, ref)]
        if len(found) != 1:
            raise Unsupported('%d edges are at the picked point' % len(found))
        return found[0][1]

    def edge_matches(self, pair, ref):
        body, edge = pair
        direction = vec3(ref.get('dir') or [0, 0, 0])
        if any(direction):
            if not edge.startVertex or not edge.endVertex:
                return False
            a, b = edge.startVertex.geometry, edge.endVertex.geometry
            along = [b.x - a.x, b.y - a.y, b.z - a.z]
            if not any(along) or abs(dot(unit(along), unit(direction))) < 0.9999:
                return False
        box = body.boundingBox
        for key, corner in (('min', box.minPoint), ('max', box.maxPoint)):
            if ref.get(key) is not None:
                wanted = vec3(ref[key])
                if any(abs(a * 10 - b) > 0.1 for a, b in zip(vector_list(corner), wanted)):
                    return False
        return True

    def face_at(self, xyz_mm):
        point = self.point(vec3(xyz_mm))
        found = []
        for body in self.root.bRepBodies:
            for face in body.faces:
                evaluator = face.evaluator
                ok, uv = evaluator.getParameterAtPoint(point)
                if not ok or not evaluator.isParameterOnFace(uv):
                    continue
                ok, actual = evaluator.getPointAtParameter(uv)
                if ok and actual.distanceTo(point) <= ON_GEOMETRY:
                    found.append(face)
        if len(found) != 1:
            raise Unsupported('%d faces are at the picked point' % len(found))
        return found[0]

    def frame(self, ref, depth=0):
        """The origin (mm) and u and v directions of a plane reference."""
        if depth > 16:
            raise Unsupported('the plane nests too deeply')
        kind = ref.get('type')
        if kind == 'origin' and ref.get('name') in ORIGIN_FRAMES:
            x, y = ORIGIN_FRAMES[ref['name']]
            return [0.0, 0.0, 0.0], x, y
        if kind == 'face':
            return stated_face(self, ref, self.saved_frame(ref))[1]
        if kind == 'custom':
            return self.saved_frame(ref)
        if kind == 'placed':
            return (self.numbers(ref['origin']), unit(self.numbers(ref['x_dir'], '')),
                    unit(self.numbers(ref['y_dir'], '')))
        if kind == 'offset':
            origin, x, y = self.frame(ref['base'], depth + 1)
            distance = self.number(ref['distance'], 'mm')
            return add(origin, scale(unit(cross(x, y)), distance)), x, y
        if kind == 'construction' and ref.get('feature') in self.frames and not ref.get('placement'):
            return self.frames[ref['feature']]
        return derived_frame(self, ref, depth)

    def saved_frame(self, ref):
        """The plane a reference stores."""
        plane = ref['plane']
        return (self.numbers(plane['origin']),
                unit(self.numbers(plane.get('x_dir', plane.get('x')), '')),
                unit(self.numbers(plane.get('y_dir', plane.get('y')), '')))

    def origin_plane(self, name):
        return {'XY': self.root.xYConstructionPlane, 'XZ': self.root.xZConstructionPlane,
                'YZ': self.root.yZConstructionPlane}[name]

    def offset_plane(self, name, expr, sign, label):
        """An origin plane moved by `sign * expr` along world X, Y, or Z."""
        base = self.origin_plane(name)
        normal = base.geometry.normal
        axis = {'XY': 'z', 'XZ': 'y', 'YZ': 'x'}[name]
        if getattr(normal, axis) < 0:
            sign = -sign
        text = self.value_text(expr, 'mm')
        if sign < 0:
            text = '-(%s)' % text
        plane_input = self.root.constructionPlanes.createInput()
        if not plane_input.setByOffset(base, self.adsk.core.ValueInput.createByString(text)):
            raise Unsupported('Fusion did not accept the offset plane')
        made = self.root.constructionPlanes.add(plane_input)
        made.name = label
        return made

    def plane(self, ref, label='Sketch plane'):
        """The construction plane for a plane reference, made when the origin has none."""
        kind = ref.get('type')
        if kind == 'origin':
            self.frame(ref)
            return self.origin_plane(ref['name'])
        if kind == 'construction':
            self.frame(ref)
            return self.objects[ref['feature']]
        # A face may have moved since a plane was made for the same reference.
        key = json.dumps([ref, self.frame(ref)], sort_keys=True)
        # A plane made during a trial is gone once the trial is removed, and Fusion 2707.1.38
        # takes no sketch on it ("invalid argument planarEntity").
        if key in self.planes and self.planes[key].isValid:
            return self.planes[key]
        if kind in DERIVED_PLANES:
            made = derived_plane(self, ref, label)
        # World-axis normals of the three origin planes: XY +Z, XZ +Y, YZ +X.
        elif kind == 'offset' and ref['base'].get('type') == 'origin':
            self.frame(ref['base'])
            made = self.offset_plane(ref['base']['name'], ref['distance'], 1, label)
        else:
            made = self.fixed_plane(*self.frame(ref), label)
        self.planes[key] = made
        return made

    def fixed_plane(self, origin, x, y, label):
        """A plane at a frame, as an origin plane, an offset of one, or through three points."""
        normal = unit(cross(x, y))
        for name, axis in (('YZ', 0), ('XZ', 1), ('XY', 2)):
            if abs(abs(normal[axis]) - 1) < 1e-9:
                if abs(origin[axis]) < 1e-9:
                    return self.origin_plane(name)
                return self.offset_plane(name, plain(origin[axis]) + ' mm', 1, label)
        return self.three_point_plane(origin, x, y, label)

    def three_point_plane(self, origin, x, y, label):
        sketch = self.root.sketches.add(self.root.xYConstructionPlane)
        sketch.name = label + ' points'
        points = [sketch.sketchPoints.add(sketch.modelToSketchSpace(self.point(p)))
                  for p in (origin, add(origin, scale(x, 10)), add(origin, scale(y, 10)))]
        plane_input = self.root.constructionPlanes.createInput()
        if not plane_input.setByThreePoints(*points):
            raise Unsupported('Fusion did not accept the tilted plane')
        made = self.root.constructionPlanes.add(plane_input)
        made.name = label
        return made

    def line3d(self, origin, direction, label):
        """A sketch line usable as an axis, anywhere in the model. A pattern runs along it the
        way it was drawn (measured on 2707.1.38)."""
        sketch = self.root.sketches.add(self.root.xYConstructionPlane)
        sketch.name = label
        ends = [sketch.modelToSketchSpace(self.point(p))
                for p in (origin, add(origin, scale(unit(direction), 10)))]
        line = sketch.sketchCurves.sketchLines.addByTwoPoints(*ends)
        line.isConstruction = True
        return line

    def axis_line(self, ref, info=None):
        """The origin (mm) and direction of an axis reference."""
        kind = ref.get('type')
        if kind == 'world' and str(ref.get('axis')).upper() in WORLD_AXES:
            return [0.0, 0.0, 0.0], WORLD_AXES[str(ref['axis']).upper()]
        if kind == 'line':
            return self.numbers(ref['origin']), self.numbers(ref['dir'], '')
        if kind == 'construction' and ref.get('feature') in self.lines:
            return self.lines[ref['feature']]
        if kind == 'model':
            origin, direction, _ = geo_line(self, ref['geo'])
            return origin, positive_direction(direction)
        if ref.get('sketch') is not None:
            info = self.sketches.get(ref['sketch'])
        if kind == 'sketch_line' and info:
            data = info.row['sketch']
            for curve in data['curves']:
                if curve['id'] == ref.get('curve') and curve['type'] == 'line':
                    a = info.model(data['points'][curve['a']]['pos'])
                    b = info.model(data['points'][curve['b']]['pos'])
                    return a, sub(b, a)
        if kind == 'sketch_axis' and info:
            axis = str(ref.get('axis')).lower()
            if axis in ('x', 'u', 'y', 'v'):
                return info.origin, info.x if axis in ('x', 'u') else info.y
        raise Unsupported('this kind of axis is not supported yet')

    def axis(self, ref, info=None):
        kind = ref.get('type')
        if kind == 'world':
            self.axis_line(ref)
            return {'X': self.root.xConstructionAxis, 'Y': self.root.yConstructionAxis,
                    'Z': self.root.zConstructionAxis}[str(ref['axis']).upper()]
        if kind == 'construction' and ref.get('feature') in self.objects:
            return self.objects[ref['feature']]
        if kind == 'sketch_line':
            owner = self.sketches.get(ref['sketch']) if ref.get('sketch') is not None else info
            if owner:
                for entity, name in owner.entities:
                    if name == ref.get('curve'):
                        return entity
        origin, direction = self.axis_line(ref, info)
        return self.line3d(origin, direction, 'Axis line')

    # bookkeeping

    def body_tokens(self):
        return {body.entityToken for body in self.root.bRepBodies}

    def name_bodies(self, row, before):
        self.bodies = {name: body for name, body in self.bodies.items() if body.isValid}
        # A handler that named a body itself has already recorded it.
        known = {body.entityToken for body in self.bodies.values()}
        new = [body for body in self.root.bRepBodies
               if body.entityToken not in before and body.entityToken not in known
               and body.entityToken not in self.helpers]
        given = list(row.get('body_names') or row.get('requested_body_names') or [])
        given = [name for name in given if name not in self.bodies]
        added = []
        for body in new:
            self.body_number += 1
            name = given.pop(0) if given else 'Body%d' % self.body_number
            body.name = name
            self.bodies[name] = body
            added.append(name)
        # Fusion and SolidCraft may order or split pieces differently.
        if added and row.get('operation') in ('join', 'cut', 'intersect'):
            self.uncertain.update(self.bodies)
        elif len(added) > 1:
            self.uncertain.update(added)

    def finish(self, row, made, before):
        """Name the feature, check its health, and name the bodies it made."""
        if made is None:
            raise Unsupported('Fusion made nothing')
        state = getattr(made, 'healthState', None)
        if state is not None and state != self.adsk.fusion.FeatureHealthStates.HealthyFeatureHealthState:
            raise Unsupported('Fusion reports a problem with the feature')
        try:
            made.name = row.get('name') or row['type']
        except (RuntimeError, AttributeError):
            self.notes.append('could not name "%s"' % row.get('name'))
        # A handler that bound its result bodies to their names says so.
        if self.names_bound:
            self.names_bound = False
        else:
            self.name_bodies(row, before)
        self.objects[row['id']] = made
        self.names[row.get('name') or row['type']] = made


# --- planes, lines, and points -------------------------------------------------------------
# Resolved as SolidCraft resolves them. A plane is "loose" when the saved sketch directions on it follow how the modeler ran
# an edge or an axis, which Fusion cannot tell: the plane is certain, a sketch on it is not.

PLANE_TOLERANCE = 1e-6  # sine of an angle, and mm
PARALLEL = 1e-9  # sine of an angle
DERIVED_PLANES = ('flipped', 'through_point', 'midplane', 'at_angle', 'three_points',
                  'two_edges', 'axis_point', 'tangent', 'along_path', 'perpendicular',
                  'square_to_line')


def norm(a):
    return math.sqrt(dot(a, a))


def is_loose(ctx, ref, depth=0):
    """Whether sketch directions on a plane reference cannot be told. Call `ctx.frame` first."""
    if depth > 16:
        return True
    kind = ref.get('type')
    if kind == 'construction':
        return ref.get('feature') in ctx.loose_frames
    if kind in ('offset', 'flipped', 'through_point'):
        return is_loose(ctx, ref['base'], depth + 1)
    return json.dumps(ref, sort_keys=True) in ctx.loose


def from_normal(origin, normal):
    """SolidCraft's frame for a plane known by its normal (cad-geom's `Plane::from_normal`)."""
    n = unit(normal)
    across = [1.0, 0.0, 0.0] if abs(n[2]) > 0.9 else unit(cross([0, 0, 1], n))
    x = unit(sub(across, scale(n, dot(across, n))))
    return origin, x, cross(n, x)


def turn_about(vector, axis, radians):
    """`vector` turned right-handed about the unit `axis`."""
    c, s = math.cos(radians), math.sin(radians)
    return add(add(scale(vector, c), scale(cross(axis, vector), s)),
               scale(axis, dot(axis, vector) * (1 - c)))


def onto_axis(origin, x, y, at, along):
    """The frame tilted and moved by the least so that it holds the line, or None."""
    n = cross(x, y)
    to = sub(n, scale(along, dot(along, n)))
    if norm(to) <= 1e-6:
        return None
    to = unit(to)
    k = cross(n, to)
    if norm(k) > 1e-12:
        angle = math.atan2(norm(k), dot(n, to))
        x, y = turn_about(x, unit(k), angle), turn_about(y, unit(k), angle)
    return sub(origin, scale(to, dot(to, sub(origin, at)))), x, y


def positive_direction(d):
    """The direction with its largest coordinate (the first of equals) positive."""
    size = max(abs(v) for v in d)
    for value in d:
        if abs(value) >= size - 1e-9 * size:
            return d if value > 0 else scale(d, -1)
    return d


def mm(value):
    return scale(vector_list(value), 10)


def curve_kind(ctx, edge):
    types = ctx.adsk.core.Curve3DTypes
    kind = edge.geometry.curveType
    if kind == types.Line3DCurveType:
        return 'line'
    # unverified: the type names of arcs and circles
    if kind in (getattr(types, 'Circle3DCurveType', None), getattr(types, 'Arc3DCurveType', None)):
        return 'circle'
    return None


def surface_of(ctx, face):
    """The kind of a face's surface and the surface itself."""
    types = ctx.adsk.core.SurfaceTypes
    geometry = getattr(face, 'geometry', None)
    found = getattr(geometry, 'surfaceType', None)
    for kind in ('Plane', 'Cylinder', 'Cone', 'Sphere', 'Torus'):
        wanted = getattr(types, kind + 'SurfaceType', None)
        if wanted is not None and found == wanted:
            return kind.lower(), geometry
    return None, geometry


def flat_face(ctx, face):
    """A point (mm) and the outward normal of a flat face, or None."""
    if surface_of(ctx, face)[0] != 'plane':
        return None
    ok, normal = face.evaluator.getNormalAtPoint(face.pointOnFace)
    if not ok:
        return None
    return mm(face.pointOnFace), unit(vector_list(normal))


def on_face(ctx, face, at):
    point = ctx.point(at)
    ok, uv = face.evaluator.getParameterAtPoint(point)
    if not ok or not face.evaluator.isParameterOnFace(uv):
        return False
    ok, actual = face.evaluator.getPointAtParameter(uv)
    return bool(ok) and actual.distanceTo(point) <= ON_GEOMETRY


def curve_ends(ctx, feature, curve_id):
    """Where the sketch line a side face was swept from is now, or None."""
    row = ctx.rows.get(feature)
    info = ctx.sketches.get(row.get('sketch')) if row else None
    for curve in info.row['sketch']['curves'] if info else []:
        if curve['id'] == curve_id and curve['type'] == 'line':
            return [sketch_position(info, curve[end]) for end in ('a', 'b')]
    return None


def stated_face(ctx, ref, saved):
    """The face a reference means, as it is now, and the reference's frame on it.

    The saved plane and pick are from when the reference was made, and a later change may have
    moved the face, even to where another one was. So they only give the way the face faces and
    the sketch directions. The face's name gives the step that made it: of that step's faces
    that face that way, all must lie in one plane. Without such a step, all faces of the part
    that face that way must. The frame's origin moves along the normal onto that plane, as
    SolidCraft's does. Anything else is refused.

    A step's list loses a face that a later join merged with its own; the later step lists it
    (measured on 2707.1.38). A side face's sketch line tells that face from the others."""
    origin, x, y = saved
    normal = unit(cross(x, y))
    name = ref.get('name') or ''
    named = re.match(r'F(\d+):([^|@()]+)$', name)
    what = 'the face "%s"' % name if name else 'the face'

    def facing(faces):
        found = []
        for face in faces:
            flat = flat_face(ctx, face)
            if flat and dot(flat[1], normal) > 1 - PARALLEL:
                found.append((face, flat[0]))
        return found

    def everywhere():
        return facing([face for body in ctx.root.bRepBodies for face in body.faces])

    found, ends = [], None
    if named:
        made = ctx.objects.get(int(named.group(1)))
        found = facing(getattr(made, 'faces', None) or [])
        # A thin wall's faces stand beside its sketch lines, not on them.
        if named.group(2).startswith('side:') \
                and not (ctx.rows.get(int(named.group(1))) or {}).get('thin'):
            ends = curve_ends(ctx, int(named.group(1)), named.group(2)[5:])
    unsure = 'which face is %s cannot be told' % (what if name else 'meant')

    def on_line(pairs):
        return [pair for pair in pairs if all(
            abs(dot(sub(end, pair[1]), normal)) <= PLANE_TOLERANCE for end in ends)]

    if ends:
        own = on_line(found)
        if not own:
            own = on_line(everywhere())
            # The step keeps another face that way: it may be this one, moved off its line.
            if own and found:
                raise Unsupported(unsure)
        found = own or found
    if not found:
        found = everywhere()
    if not found:
        raise Unsupported(what + ' was not found')

    def height(pair):
        return dot(sub(pair[1], origin), normal)

    def one_plane(pairs):
        return all(abs(height(pair) - height(pairs[0])) <= PLANE_TOLERANCE for pair in pairs)

    if not one_plane(found):
        raise Unsupported(unsure)
    moved = add(origin, scale(normal, height(found[0])))
    face = found[0][0]
    if ref.get('at') is not None and len(found) > 1:
        at = ctx.numbers(ref['at'])
        at = add(at, scale(normal, dot(sub(found[0][1], at), normal)))
        face = next((pair[0] for pair in found if on_face(ctx, pair[0], at)), face)
    return face, (moved, x, y)


def sketch_support(ctx, ref, label):
    """What a sketch is made on, its frame, and whether that is a face."""
    if ref.get('type') == 'face':
        face, frame = stated_face(ctx, ref, ctx.saved_frame(ref))
        return face, frame, True
    plane = ctx.plane(ref, label)
    frame = ctx.frame(ref)
    if is_loose(ctx, ref):
        raise Unsupported('which way the sketch is turned on this plane cannot be told')
    return plane, frame, False


def new_sketch(ctx, support, on_a_face):
    """A sketch with nothing in it, also on a face. Such a sketch has its origin where the
    design's origin falls on the face, and its x and y turn right-handed about the face's
    outward normal (measured on 2707.1.38). We draw through `modelToSketchSpace`, so neither
    is relied on."""
    sketches = ctx.root.sketches
    if not on_a_face:
        return sketches.add(support)
    without = getattr(sketches, 'addWithoutEdges', None)
    if without is not None:
        return without(support)
    sketch = sketches.add(support)
    curves = sketch.sketchCurves
    for index in range(curves.count - 1, -1, -1):
        curves.item(index).deleteMe()
    return sketch


# points

def vertex_at(ctx, at):
    point = ctx.point(vec3(at))
    for body in ctx.root.bRepBodies:
        for edge in body.edges:
            for vertex in (edge.startVertex, edge.endVertex):
                if vertex and vertex.geometry.distanceTo(point) <= ON_GEOMETRY:
                    return vertex
    raise Unsupported('no vertex is at the picked point')


def sketch_info(ctx, ref):
    info = ctx.sketches.get(ref.get('sketch'))
    if info is None:
        raise Unsupported('the sketch a reference names was not built')
    return info


def sketch_curve(ctx, ref):
    """A curve of a built sketch: its sketch, its row, and its Fusion curve."""
    info = sketch_info(ctx, ref)
    for index, curve in enumerate(info.row['sketch']['curves']):
        if curve['id'] == ref.get('curve'):
            return info, curve, info.curves.get(index)
    raise Unsupported('the sketch curve a reference names was not found')


def sketch_position(info, index):
    return info.model(info.row['sketch']['points'][index]['pos'])


def sketch_point_index(ctx, ref):
    info = sketch_info(ctx, ref)
    for index, point in enumerate(info.row['sketch']['points']):
        if point.get('id') == ref.get('point'):
            return info, index
    raise Unsupported('this kind of point reference is not supported yet')


def geo_point(ctx, ref):
    """The position (mm) of a point reference."""
    kind = ref.get('type')
    if kind == 'origin':
        return [0.0, 0.0, 0.0]
    if kind == 'point':
        return ctx.numbers(ref['p'])
    if kind == 'vertex':
        return mm(vertex_at(ctx, ref['at']).geometry)
    if kind == 'sketch_point':
        info, index = sketch_point_index(ctx, ref)
        return sketch_position(info, index)
    if kind == 'sketch_curve':
        info, curve, _ = sketch_curve(ctx, ref)
        if curve['type'] in ('circle', 'arc'):
            return sketch_position(info, curve['c'])
    if kind == 'edge':
        edge = ctx.edge_at(ref['at'])
        if curve_kind(ctx, edge) == 'circle':
            return mm(edge.geometry.center)
        raise Unsupported('the center of an edge that is not round is not supported yet')
    if kind == 'face':
        found, surface = surface_of(ctx, ctx.face_at(ref['at']))
        if found in ('sphere', 'torus'):
            return mm(surface.origin)  # unverified: the center of a sphere or torus
    if kind == 'snap':
        return snap_point(ctx, ref)
    raise Unsupported('this kind of point reference is not supported yet')


def snap_point(ctx, ref):
    """A circle's center or a straight edge's middle."""
    of = ref['of']
    if ref.get('kind') == 'centre' and of.get('type') in ('edge', 'sketch_curve', 'face'):
        if of.get('type') != 'face' or surface_of(ctx, ctx.face_at(of['at']))[0] != 'cylinder':
            return geo_point(ctx, of)
    if ref.get('kind') == 'middle':
        if of.get('type') == 'edge':
            edge = ctx.edge_at(of['at'])
            if curve_kind(ctx, edge) == 'line':
                return scale(add(mm(edge.startVertex.geometry), mm(edge.endVertex.geometry)), 0.5)
        if of.get('type') == 'sketch_curve':
            info, curve, _ = sketch_curve(ctx, of)
            if curve['type'] == 'line':
                return scale(add(sketch_position(info, curve['a']),
                                 sketch_position(info, curve['b'])), 0.5)
    raise Unsupported('this kind of snap point is not supported yet')


# lines

def geo_line(ctx, ref):
    """A point (mm), a direction, and whether the saved design may run it the other way or
    start it elsewhere."""
    kind = ref.get('type')
    if kind == 'world' and str(ref.get('axis')).upper() in WORLD_AXES:
        return [0.0, 0.0, 0.0], WORLD_AXES[str(ref['axis']).upper()], False
    if kind == 'sketch_curve':
        info, curve, _ = sketch_curve(ctx, ref)
        if curve['type'] == 'line':
            a, b = sketch_position(info, curve['a']), sketch_position(info, curve['b'])
            return a, unit(sub(b, a)), False
    if kind == 'axis' and ref.get('feature') in ctx.lines:
        origin, direction = ctx.lines[ref['feature']]
        return origin, unit(direction), ref['feature'] in ctx.loose_lines
    if kind == 'edge':
        edge = ctx.edge_at(ref['at'])
        found = curve_kind(ctx, edge)
        if found == 'line' and edge.startVertex and edge.endVertex:
            a, b = mm(edge.startVertex.geometry), mm(edge.endVertex.geometry)
            return a, unit(sub(b, a)), True
        if found == 'circle':
            return mm(edge.geometry.center), unit(vector_list(edge.geometry.normal)), True
    if kind == 'face':
        found, surface = surface_of(ctx, ctx.face_at(ref['at']))
        if found in ('cylinder', 'cone', 'torus'):
            # unverified: the origin and axis of a cone's or torus's surface
            return mm(surface.origin), unit(vector_list(surface.axis)), True
    raise Unsupported('this kind of axis is not supported yet')


# planes

def geo_plane(ctx, ref):
    """A point (mm), the normal, x, and y of a plane or flat face reference, and whether it is
    loose."""
    kind = ref.get('type')
    if kind == 'plane':
        origin, x, y = ctx.frame(ref['plane'])
        return origin, unit(cross(x, y)), x, y, is_loose(ctx, ref['plane'])
    if kind == 'face':
        flat = flat_face(ctx, ctx.face_at(ref['at']))
        if flat is None:
            raise Unsupported('the picked face is not flat')
        point, normal = flat
        at = ctx.numbers(ref['at'])
        origin, x, y = from_normal(sub(at, scale(normal, dot(sub(at, point), normal))), normal)
        return origin, normal, x, y, False
    raise Unsupported('this kind of plane reference is not supported yet')


def midplane(ctx, ref):
    oa, na, xa, ya, la = geo_plane(ctx, ref['a'])
    ob, nb, _, _, lb = geo_plane(ctx, ref['b'])
    direction = cross(na, nb)
    if norm(direction) <= PARALLEL:
        origin = add(oa, scale(na, dot(sub(ob, oa), na) / 2))
        if not ref.get('old_frame'):
            for name in ('XY', 'YZ', 'XZ'):
                x, y = ORIGIN_FRAMES[name]
                n = cross(x, y)
                if norm(cross(na, n)) <= PARALLEL:
                    return (scale(n, dot(origin, n)), x, y), False
        return (origin, xa, ya), la
    direction = unit(direction)
    # The point of the common line nearest the middle of the two planes' origins.
    planes = [(oa, na), (ob, nb), (scale(add(oa, ob), 0.5), direction)]
    total = [0.0, 0.0, 0.0]
    for i, (point, normal) in enumerate(planes):
        others = cross(planes[(i + 1) % 3][1], planes[(i + 2) % 3][1])
        total = add(total, scale(others, dot(point, normal)))
    origin = scale(total, 1 / dot(na, cross(nb, direction)))
    normal = unit(add(na, scale(nb, 1 if dot(na, nb) > 0 else -1)))
    return (origin, direction, cross(normal, direction)), la or lb


def at_angle(ctx, ref):
    origin, x, y = ctx.frame(ref['base'])
    loose = is_loose(ctx, ref['base'])
    normal = unit(cross(x, y))
    degrees = ctx.number(ref['angle'], 'deg')
    line = ref.get('line')
    if line:
        at, along, reversible = geo_line(ctx, line)
        if line.get('type') != 'axis':
            along = positive_direction(along)
        elif reversible and abs(math.sin(math.radians(degrees))) > PARALLEL:
            raise Unsupported('which way the plane turns about this axis cannot be told')
    else:
        at, along = ctx.numbers(ref['axis_origin']), unit(ctx.numbers(ref['axis_dir'], ''))
    if ref.get('direction_only'):
        along = unit(sub(along, scale(normal, dot(normal, along))))
        pivot = geo_point(ctx, ref['pivot']) if ref.get('pivot') else origin
        at = sub(pivot, scale(normal, dot(sub(pivot, origin), normal)))
    elif ref.get('through_axis'):
        moved = onto_axis(origin, x, y, at, along)
        if moved is None and ref.get('auto_base'):
            moved = onto_axis(origin, x, scale(normal, -1), at, along)
        if moved is None:
            raise Unsupported('the axis is square to the plane, so no plane goes through it')
        origin, x, y = moved
    angle = math.radians(degrees)
    return (add(at, turn_about(sub(origin, at), along, angle)), turn_about(x, along, angle),
            turn_about(y, along, angle)), loose


def surface_foot(kind, surface, point):
    """The point of a cylinder or sphere nearest `point`, and the normal there."""
    center = mm(surface.origin)
    arm = sub(point, center)
    if kind == 'cylinder':
        axis = unit(vector_list(surface.axis))
        center = add(center, scale(axis, dot(arm, axis)))
        arm = sub(point, center)
    if norm(arm) <= PLANE_TOLERANCE:
        raise Unsupported('the point on the face is not certain')
    out = unit(arm)
    return add(center, scale(out, surface.radius * 10)), out


def tangent(ctx, ref):
    # unverified: the center and radius of a sphere's surface
    kind, surface = surface_of(ctx, ctx.face_at(ref['face']['at']))
    if kind not in ('cylinder', 'sphere'):
        raise Unsupported('a plane tangent to this kind of face is not supported yet')
    if ref.get('point'):
        if ref.get('reference'):
            raise Unsupported('a tangent plane with both a point and a reference is not supported yet')
        point = geo_point(ctx, ref['point'])
        foot, normal = surface_foot(kind, surface, point)
        if norm(sub(point, foot)) > PLANE_TOLERANCE:
            raise Unsupported('a tangent point off the picked face is not supported yet')
        return from_normal(foot, normal), False
    at = ctx.numbers(ref['at'])
    if ref.get('reference'):
        towards = geo_plane(ctx, ref['reference'])[1]
        degrees = ctx.number(ref['angle'], 'deg') if ref.get('angle') else 0.0
        center = mm(surface.origin)
        if kind == 'cylinder':
            if abs(math.sin(math.radians(degrees))) > PARALLEL:
                raise Unsupported('which way the tangent plane turns cannot be told')
            axis = unit(vector_list(surface.axis))
            center = add(center, scale(axis, dot(sub(at, center), axis)))
            towards = sub(towards, scale(axis, dot(towards, axis)))
            if norm(towards) <= PARALLEL:
                raise Unsupported('the reference plane is square to the axis')
        elif degrees:
            raise Unsupported('a turned tangent plane on a sphere is not supported yet')
        towards = unit(towards)
        if dot(towards, sub(at, center)) < 0:
            towards = scale(towards, -1)
        at = add(center, scale(towards, surface.radius * 10))
    return from_normal(*surface_foot(kind, surface, at)), False


def along_path(ctx, ref):
    if ref.get('chain') or ref.get('lie_along'):
        raise Unsupported('a plane along a chain of edges or lying along its path '
                          'is not supported yet')
    t = ctx.number(ref['t'], '')
    if not 0 <= t <= 1:
        raise Unsupported('the position along the path is out of range')
    path = ref['path']
    if path.get('type') == 'sketch_curve':
        info, curve, _ = sketch_curve(ctx, path)
        if curve['type'] == 'line':
            a, b = sketch_position(info, curve['a']), sketch_position(info, curve['b'])
            return from_normal(add(a, scale(sub(b, a), t)), sub(b, a)), False
    elif path.get('type') == 'edge':
        edge = ctx.edge_at(path['at'])
        if curve_kind(ctx, edge) == 'line':
            if abs(t - 0.5) > 1e-12:
                raise Unsupported('which end of the edge the position is measured from '
                                  'cannot be told')
            a, b = mm(edge.startVertex.geometry), mm(edge.endVertex.geometry)
            return from_normal(scale(add(a, b), 0.5), sub(b, a)), True
    raise Unsupported('a plane across this kind of path is not supported yet')


def plane_about_lines(ctx, ref):
    """The kinds that are a line and one more thing: origin on the line, x along it."""
    kind = ref['type']
    if kind == 'two_edges':
        origin, along, loose = geo_line(ctx, ref['a'])
        other, second, more = geo_line(ctx, ref['b'])
        loose = loose or more
        normal = cross(along, second)
        if norm(normal) <= PARALLEL:
            normal = cross(along, sub(other, origin))
    elif kind == 'axis_point':
        origin, along, loose = geo_line(ctx, ref['axis'])
        point = geo_point(ctx, ref['point'])
        normal = cross(along, sub(point, origin))
        if norm(normal) <= PLANE_TOLERANCE and ref['point'].get('type') == 'edge':
            # A round edge's center on the axis: the plane goes through the pick on the edge.
            normal = cross(along, sub(ctx.numbers(ref['point']['at']), origin))
    else:
        origin, along, loose = geo_line(ctx, ref['line'])
        normal = cross(along, geo_plane(ctx, ref['plane'])[1])
    if norm(normal) <= PLANE_TOLERANCE:
        raise Unsupported('the plane is not certain: its references line up')
    return (origin, along, cross(unit(normal), along)), loose


def derived_frame(ctx, ref, depth):
    """The frame of a plane built from other things. Notes it in `ctx.loose` when loose."""
    kind = ref.get('type')
    if depth > 16 or len(ctx.resolving) > 16:
        raise Unsupported('the plane nests too deeply')
    if kind == 'sketch':
        raise Unsupported('a plane taken from a sketch is not supported yet')
    if kind == 'datum':
        raise Unsupported('a component\'s origin plane is not supported yet')
    if kind not in DERIVED_PLANES:
        raise Unsupported('this kind of sketch plane is not supported yet')
    ctx.resolving.append(kind)
    try:
        if kind == 'flipped':
            origin, x, y = ctx.frame(ref['base'], depth + 1)
            if ref.get('about_y'):
                return origin, scale(x, -1), y
            return origin, x, scale(y, -1)
        if kind == 'through_point':
            origin, x, y = ctx.frame(ref['base'], depth + 1)
            normal = unit(cross(x, y))
            height = dot(sub(geo_point(ctx, ref['point']), origin), normal)
            return add(origin, scale(normal, height)), x, y
        loose = False
        if kind == 'three_points':
            a, b, c = [geo_point(ctx, ref[key]) for key in ('a', 'b', 'c')]
            x = unit(sub(b, a))
            frame = a, x, cross(unit(cross(x, sub(c, a))), x)
        elif kind == 'square_to_line':
            _, along, loose = geo_line(ctx, ref['line'])
            frame = from_normal(geo_point(ctx, ref['point']), along)
        else:
            solve = {'midplane': midplane, 'at_angle': at_angle, 'tangent': tangent,
                     'along_path': along_path}.get(kind, plane_about_lines)
            frame, loose = solve(ctx, ref)
        if loose:
            ctx.loose.add(json.dumps(ref, sort_keys=True))
        return frame
    finally:
        ctx.resolving.pop()


def plane_differs(made, origin, normal):
    geometry = made.geometry
    return norm(cross(unit(vector_list(geometry.normal)), normal)) > PLANE_TOLERANCE \
        or abs(dot(sub(mm(geometry.origin), origin), normal)) > PLANE_TOLERANCE


def plane_entity(ctx, ref):
    if ref.get('type') == 'face':
        return ctx.face_at(ref['at'])
    return ctx.plane(ref['plane'])


def line_entity(ctx, ref):
    kind = ref.get('type')
    if kind == 'edge':
        return ctx.edge_at(ref['at'])
    if kind == 'sketch_curve':
        return sketch_curve(ctx, ref)[2]
    if kind == 'axis':
        return ctx.objects[ref['feature']]
    if kind == 'world':
        return ctx.axis(ref)
    return None


def point_entity(ctx, ref):
    """A vertex or sketch point Fusion can build on, or None."""
    kind = ref.get('type')
    if kind == 'vertex':
        return vertex_at(ctx, ref['at'])
    if kind == 'sketch_point':
        info, index = sketch_point_index(ctx, ref)
        return info.points.get(index)
    return None


def angle_texts(text):
    """The ways to say an angle to Fusion; the one that gives the saved plane is kept. On
    2707.1.38 a positive angle turned right-handed about the line."""
    return [text, '-(%s)' % text, '180 deg - (%s)' % text, '180 deg + (%s)' % text]


def native_planes(ctx, ref, normal):
    """Ways to make a plane that follows the model, as settings of a construction plane input."""
    kind = ref['type']
    value = ctx.adsk.core.ValueInput
    if kind == 'midplane':
        a, b = plane_entity(ctx, ref['a']), plane_entity(ctx, ref['b'])
        return [lambda spec: spec.setByTwoPlanes(a, b)]
    if kind == 'at_angle' and not ref.get('direction_only'):
        if ref.get('line'):
            line = line_entity(ctx, ref['line'])
        else:
            along = ctx.numbers(ref['axis_dir'], '')
            line = None
            if norm(ctx.numbers(ref['axis_origin'])) <= PLANE_TOLERANCE:
                for name, direction in WORLD_AXES.items():
                    if norm(cross(unit(along), direction)) <= PARALLEL:
                        line = ctx.axis({'type': 'world', 'axis': name})
        if line is None:
            return []
        base = ctx.plane(ref['base'])
        texts = angle_texts(ctx.value_text(ref['angle'], 'deg'))
        return [lambda spec, t=t: spec.setByAngle(line, value.createByString(t), base)
                for t in texts]
    if kind == 'tangent' and not ref.get('point'):
        face = ctx.face_at(ref['face']['at'])
        found = []
        # At 0 degrees Fusion touches a +Z cylinder on its -Y side from XZ and on its +X side
        # from YZ (measured), so every sign and half turn is tried.
        for name in ('XY', 'XZ', 'YZ'):
            x, y = ORIGIN_FRAMES[name]
            lean = math.degrees(math.acos(max(-1.0, min(1.0, dot(cross(x, y), normal)))))
            base = ctx.origin_plane(name)
            for degrees in (lean, -lean, 180 - lean, 180 + lean):
                text = plain(float('%.12g' % degrees)) + ' deg'
                found.append(lambda spec, t=text, b=base:
                             spec.setByTangent(face, value.createByString(t), b))
        return found
    if kind == 'along_path':
        path = line_entity(ctx, ref['path'])
        made = ctx.root.features.createPath(path, False)
        t = ctx.number(ref['t'], '')
        return [lambda spec, d=d: spec.setByDistanceOnPath(made, value.createByReal(d))
                for d in (t, 1 - t)]
    if kind == 'three_points':
        points = [point_entity(ctx, ref[key]) for key in ('a', 'b', 'c')]
        if all(points):
            return [lambda spec: spec.setByThreePoints(*points)]
    if kind == 'two_edges':
        a, b = line_entity(ctx, ref['a']), line_entity(ctx, ref['b'])
        if a and b:
            return [lambda spec: spec.setByTwoEdges(a, b)]
    if kind == 'axis_point' and ref['axis'].get('type') == 'edge':
        edge, point = ctx.edge_at(ref['axis']['at']), point_entity(ctx, ref['point'])
        if point:
            return [lambda spec: spec.setByThreePoints(edge.startVertex, edge.endVertex, point)]
    if kind == 'perpendicular' and ref['line'].get('type') == 'edge':
        edge, base = ctx.edge_at(ref['line']['at']), plane_entity(ctx, ref['plane'])
        return [lambda spec: spec.setByAngle(edge, value.createByString('90 deg'), base)]
    return []


def derived_plane(ctx, ref, label):
    """A construction plane for a built plane: one that follows the model when Fusion has a way
    that gives the saved plane, else a fixed one."""
    origin, x, y = ctx.frame(ref)
    normal = unit(cross(x, y))
    planes = ctx.root.constructionPlanes
    try:
        ways = native_planes(ctx, ref, normal)
    except (Unsupported, RuntimeError, AttributeError, KeyError):
        ways = []
    for way in ways:
        try:
            spec = planes.createInput()
            if not way(spec):
                continue
            made = planes.add(spec)
        except (RuntimeError, AttributeError, TypeError):
            continue
        if made is None:
            continue
        if not plane_differs(made, origin, normal):
            made.name = label
            return made
        made.deleteMe()
    made = ctx.fixed_plane(origin, x, y, label)
    if ref['type'] not in ('flipped', 'through_point'):
        ctx.notes.append('the plane "%s" is fixed where it was saved and does not follow '
                         'earlier steps' % label)
    if plane_differs(made, origin, normal):
        raise Unsupported('the made plane differs from the saved one')
    return made


# axes

def axis_definition(ctx, definition):
    """A construction axis: its point (mm), direction, whether its direction is loose, and the
    setting of a construction axis input that follows the model, or None."""
    kind = definition.get('type')
    if kind == 'two_points':
        a, b = geo_point(ctx, definition['a']), geo_point(ctx, definition['b'])
        ends = [point_entity(ctx, definition[key]) for key in ('a', 'b')]

        def two_points(spec):
            found = ends
            if not all(found):
                sketch = ctx.root.sketches.add(ctx.root.xYConstructionPlane)
                found = [end or sketch.sketchPoints.add(sketch.modelToSketchSpace(ctx.point(p)))
                         for end, p in zip(ends, (a, b))]
            return spec.setByTwoPoints(*found)
        return a, unit(sub(b, a)), False, two_points
    if kind == 'edge':
        ref = definition['edge']
        if ref.get('type') == 'edge':
            edge = ctx.edge_at(ref['at'])
            if curve_kind(ctx, edge) != 'line':
                raise Unsupported('this kind of construction axis is not supported yet')
            origin, along, loose = geo_line(ctx, ref)
            return origin, along, loose, lambda spec: spec.setByEdge(edge)
        origin, along, loose = geo_line(ctx, ref)
        curve = sketch_curve(ctx, ref)[2]
        return origin, along, loose, lambda spec: spec.setByEdge(curve)
    if kind == 'through_face':
        ref = definition['face']
        origin, along, loose = geo_line(ctx, ref)
        if ref.get('type') != 'face':
            return origin, along, loose, None
        face = ctx.face_at(ref['at'])
        return origin, along, loose, lambda spec: spec.setByCircularFace(face)
    if kind == 'two_planes':
        refs = definition['a'], definition['b']
        (oa, na, _, _, la), (ob, nb, _, _, lb) = [geo_plane(ctx, ref) for ref in refs]
        direction = cross(na, nb)
        if norm(direction) <= PARALLEL:
            raise Unsupported('the two planes are parallel')
        frame, _ = midplane(ctx, {'a': refs[0], 'b': refs[1]})
        entities = [plane_entity(ctx, ref) for ref in refs]
        return frame[0], unit(direction), la or lb, lambda spec: spec.setByTwoPlanes(*entities)
    if kind == 'normal_to_face':
        ref = definition['face']
        point = geo_point(ctx, definition['point'])
        face = ctx.face_at(ref['at'])
        found, surface = surface_of(ctx, face)
        if found == 'plane':
            base, normal = flat_face(ctx, face)
            foot, along, loose = sub(point, scale(normal, dot(sub(point, base), normal))), normal, True
        elif found in ('cylinder', 'sphere'):
            (foot, along), loose = surface_foot(found, surface, point), False
        else:
            raise Unsupported('an axis square to this kind of face is not supported yet')
        vertex = point_entity(ctx, definition['point'])
        way = None
        if vertex:
            way = lambda spec: spec.setByPerpendicularAtPoint(face, vertex)
        return foot, along, loose, way
    raise Unsupported('this kind of construction axis is not supported yet')


def axis_differs(made, origin, along):
    geometry = made.geometry
    return norm(cross(unit(vector_list(geometry.direction)), along)) > PLANE_TOLERANCE \
        or norm(cross(sub(mm(geometry.origin), origin), along)) > PLANE_TOLERANCE


def construction_axis(ctx, definition, label):
    """Make a construction axis. Returns it, its point, direction, and whether that is loose."""
    origin, along, loose, way = axis_definition(ctx, definition)
    axes = ctx.root.constructionAxes

    def fixed(spec):
        sketch = ctx.root.sketches.add(ctx.root.xYConstructionPlane)
        sketch.name = label + ' points'
        ends = [sketch.sketchPoints.add(sketch.modelToSketchSpace(ctx.point(p)))
                for p in (origin, add(origin, scale(along, 10)))]
        return spec.setByTwoPoints(*ends)

    for attempt in (way, fixed):
        if attempt is None:
            continue
        try:
            spec = axes.createInput()
            if not attempt(spec):
                continue
            made = axes.add(spec)
        except (RuntimeError, AttributeError, TypeError):
            continue
        if made is None:
            continue
        if not axis_differs(made, origin, along):
            if attempt is fixed:
                ctx.notes.append('the axis "%s" is fixed where it was saved and does not '
                                 'follow earlier steps' % label)
            return made, origin, along, loose
        made.deleteMe()
    raise Unsupported('the made axis differs from the saved one')


# --- sketches ------------------------------------------------------------------------------

def arc_angles(center, start, end):
    """Start and end angles of the counterclockwise arc from start to end."""
    first = math.atan2(start[1] - center[1], start[0] - center[0])
    last = math.atan2(end[1] - center[1], end[0] - center[0])
    while last <= first + 1e-12:
        last += 2 * math.pi
    return first, last


def on_circle(center, radius, angle):
    return [center[0] + radius * math.cos(angle), center[1] + radius * math.sin(angle)]


def sketch_point(ctx, info, uv):
    return info.sketch.modelToSketchSpace(ctx.point(info.model(uv)))


def handle_unit(points, periodic, i):
    """SolidCraft's length of a tangent handle per unit of the curve's derivative."""
    count = len(points) - 1 if periodic else len(points)
    before = None
    if i > 0:
        before = math.dist(points[i - 1], points[i])
    elif periodic and count > 0:
        before = math.dist(points[count - 1], points[count])
    after = math.dist(points[i], points[i + 1]) if i + 1 < len(points) else None
    found = [chord for chord in (before, after) if chord is not None]
    return max(sum(found) / len(found) / 3 if found else 1.0, 1e-9)


def handle_poles(points, handles, periodic):
    """The control points and knots of the cubic SolidCraft draws through `points` with tangent
    handles, as one curve."""
    count = len(points) - 1 if periodic else len(points)
    if len(points) < 2 or len(handles) != count:
        raise Unsupported('the spline tangent handles do not match its points')
    slopes = []
    for i, handle in enumerate(handles):
        one, two = (handle, points[i]) if periodic or i + 1 < len(points) else (points[i], handle)
        size = handle_unit(points, periodic, i)
        slopes.append([(one[k] - two[k]) / size for k in (0, 1)])
    spans = count if periodic else len(points) - 1
    poles = [list(points[0])]
    for i in range(spans):
        start, end = points[i], points[i + 1]
        third = max(math.dist(start, end), 1e-9) / 3
        first, last = slopes[i], slopes[0 if i + 1 == count else i + 1]
        poles.append([start[k] + first[k] * third for k in (0, 1)])
        poles.append([end[k] - last[k] * third for k in (0, 1)])
        poles.append(list(end))
    knots = [0.0] + [float(k) for k in range(spans + 1) for _ in range(3)] + [float(spans)]
    return poles, knots


def fit_slopes(points, chords, periodic):
    """The derivative by chord length at each fit point of SolidCraft's cubic spline through
    `points`: one closed curve with no corner, or an open one with no curvature at its ends."""
    count = len(chords)
    nodes = count if periodic else count + 1
    rows = []
    for i in range(nodes):
        if not periodic and i in (0, count):
            span = 0 if i == 0 else count - 1
            want = [3 * (points[span + 1][k] - points[span][k]) / chords[span] for k in (0, 1)]
            rows.append((2.0, [(1 if i == 0 else count - 1, 1.0)], want))
            continue
        before, after = chords[i - 1], chords[i]
        here, back, ahead = points[i], points[(i - 1) % count], points[(i + 1) % nodes]
        want = [3 * (after * (here[k] - back[k]) / before + before * (ahead[k] - here[k]) / after)
                for k in (0, 1)]
        rows.append((2 * (before + after),
                     [((i - 1) % nodes, after), ((i + 1) % nodes, before)], want))
    slopes = [[0.0, 0.0] for _ in range(nodes)]
    # Each diagonal is twice the rest of its row, so every pass halves the error.
    for _ in range(100):
        change = 0.0
        for i, (diagonal, others, want) in enumerate(rows):
            for k in (0, 1):
                value = (want[k] - sum(w * slopes[j][k] for j, w in others)) / diagonal
                change = max(change, abs(value - slopes[i][k]))
                slopes[i][k] = value
        if change < 1e-15:
            break
    return slopes


def fit_poles(points, periodic):
    """The control points and knots of SolidCraft's spline through `points`, as one cubic. A
    closed one ends on its first point, listed again."""
    chords = [math.dist(a, b) for a, b in zip(points, points[1:])]
    if not chords or min(chords) <= 1e-9 or (periodic and (len(chords) < 3 or
                                             math.dist(points[0], points[-1]) > 1e-9)):
        raise Unsupported('this spline\'s fit points do not make a curve')
    slopes = fit_slopes(points, chords, periodic)
    poles, knots, at = [list(points[0])], [0.0] * 4, 0.0
    for i, chord in enumerate(chords):
        start, end = points[i], points[i + 1]
        first, last = slopes[i], slopes[(i + 1) % len(slopes)]
        poles.append([start[k] + first[k] * chord / 3 for k in (0, 1)])
        poles.append([end[k] - last[k] * chord / 3 for k in (0, 1)])
        poles.append(list(end))
        at += chord
        knots.extend([at] * 3)
    knots.append(at)
    return poles, knots


def note_spline(ctx, info, poles):
    """Keep three points of every span of a drawn spline, to find Fusion's edges on it."""
    samples = []
    for first in range(0, len(poles) - 1, 3):
        a, b, c, d = poles[first:first + 4]
        for t in (0.25, 0.5, 0.75):
            u = 1 - t
            samples.append(info.model([u ** 3 * a[k] + 3 * u * u * t * b[k]
                                       + 3 * u * t * t * c[k] + t ** 3 * d[k] for k in (0, 1)]))
    ctx.splines.append((info.origin, info.normal, samples))


def fixed_cubic(ctx, info, curve, poles, knots):
    """A spline Fusion holds exactly as given, and its ends where it has two."""
    # Proven on 2707.1.38: NurbsCurve3D.createNonRational and addByNurbsCurve.
    geometry = ctx.adsk.core.NurbsCurve3D.createNonRational(
        [sketch_point(ctx, info, pole) for pole in poles], 3, knots, False)
    made = info.sketch.sketchCurves.sketchFixedSplines.addByNurbsCurve(geometry)
    if made is None:
        raise Unsupported('Fusion did not draw the spline')
    # A closed curve has no ends for another curve to meet.
    if curve.get('periodic'):
        return made, []
    return made, spline_ends(ctx, made, curve['pts'])


def spline_ends(ctx, made, indices):
    """The (point index, sketch point) pairs of a fixed spline's ends. Fusion 2707.1.38 raised
    InternalValidationError for both ends of one whose ends lie together. A spline cannot move,
    so without them the curves it meets still end where it does, and only are not tied to it."""
    try:
        return [(indices[0], made.startSketchPoint), (indices[-1], made.endSketchPoint)]
    except RuntimeError:
        note = 'Fusion does not give the ends of a fixed spline, so nothing is tied to them'
        if note not in ctx.notes:
            ctx.notes.append(note)
        return []


def spline(ctx, info, curve, position):
    curves = info.sketch.sketchCurves
    indices = curve['pts']
    if curve.get('handles') and not curve.get('control'):
        saved = info.row['sketch']['points']
        poles, knots = handle_poles([saved[i]['pos'] for i in indices],
                                    [saved[i]['pos'] for i in curve['handles']],
                                    bool(curve.get('periodic')))
        made = fixed_cubic(ctx, info, curve, poles, knots)
        note_spline(ctx, info, poles)
        ctx.notes.append('a spline with tangent handles keeps its shape, not its handles')
        return made
    if not curve.get('control'):
        # Two points make a straight line. Through more, Fusion's fitted spline is another curve.
        if len(indices) == 2 and not curve.get('periodic'):
            made = curves.sketchFittedSplines.add(ctx.collection([position(i) for i in indices]))
            return made, [(index, made.fitPoints.item(i)) for i, index in enumerate(indices)]
        if curve.get('degree', 3) != 3:
            raise Unsupported('a fitted spline that is not cubic is not supported yet')
        saved = info.row['sketch']['points']
        poles, knots = fit_poles([saved[i]['pos'] for i in indices], bool(curve.get('periodic')))
        made = fixed_cubic(ctx, info, curve, poles, knots)
        note_spline(ctx, info, poles)
        ctx.notes.append('a spline through points keeps its shape, not its fit points: moving '
                         'a point does not change it')
        return made
    if curve.get('periodic'):
        raise Unsupported('closed control-point splines are not supported yet')
    degree = curve.get('degree', 3)
    spans = len(indices) - degree
    if degree < 1 or spans < 1:
        raise Unsupported('this spline has too few control points')
    nurbs = curve.get('nurbs') or {}
    knots = nurbs.get('knots') or ([0.0] * degree + [float(k) for k in range(spans + 1)]
                                   + [float(spans)] * degree)
    points = [position(i) for i in indices]
    weights = nurbs.get('weights')
    # unverified: createRational; the non-rational curve is proven on 2707.1.38
    if weights:
        geometry = ctx.adsk.core.NurbsCurve3D.createRational(points, degree, knots, weights, False)
    else:
        geometry = ctx.adsk.core.NurbsCurve3D.createNonRational(points, degree, knots, False)
    made = curves.sketchFixedSplines.addByNurbsCurve(geometry)
    return made, spline_ends(ctx, made, indices)


def draw_curve(ctx, info, curve, data):
    """Draw one row curve; returns it and its (point index, sketch point) pairs."""
    points = data['points']

    def uv(index):
        return points[index]['pos']

    def position(index):
        return sketch_point(ctx, info, uv(index))

    curves = info.sketch.sketchCurves
    kind = curve['type']
    if kind == 'line':
        made = curves.sketchLines.addByTwoPoints(position(curve['a']), position(curve['b']))
        return made, [(curve['a'], made.startSketchPoint), (curve['b'], made.endSketchPoint)]
    if kind == 'circle':
        made = curves.sketchCircles.addByCenterRadius(position(curve['c']), curve['r'] / 10.0)
        return made, [(curve['c'], made.centerSketchPoint)]
    if kind == 'arc':
        center, start, end = uv(curve['c']), uv(curve['a']), uv(curve['b'])
        first, last = arc_angles(center, start, end)
        radius = math.hypot(start[0] - center[0], start[1] - center[1])
        middle = sketch_point(ctx, info, on_circle(center, radius, (first + last) / 2))
        made = curves.sketchArcs.addByThreePoints(position(curve['a']), middle, position(curve['b']))
        # Fusion stores arcs counterclockwise about its own normal: pair the ends by position.
        one, two = made.startSketchPoint, made.endSketchPoint
        wanted = position(curve['a'])
        if one.geometry.distanceTo(wanted) > two.geometry.distanceTo(wanted):
            one, two = two, one
        return made, [(curve['a'], one), (curve['b'], two), (curve['c'], made.centerSketchPoint)]
    if kind == 'ellipse':
        center, major = uv(curve['c']), uv(curve['m'])
        dx, dy = major[0] - center[0], major[1] - center[1]
        length = math.hypot(dx, dy)
        if not length > 0:
            raise Unsupported('an ellipse has no major axis')
        minor = [center[0] - dy / length * curve['r'], center[1] + dx / length * curve['r']]
        # unverified: sketchEllipses.add
        made = curves.sketchEllipses.add(position(curve['c']), position(curve['m']),
                                         sketch_point(ctx, info, minor))
        return made, [(curve['c'], made.centerSketchPoint)]
    if kind == 'conic':
        # Measured on 2707.1.38: with rho sqrt(2) - 1 this is a quarter of an ellipse.
        made = curves.sketchConicCurves.add(position(curve['a']), position(curve['b']),
                                            position(curve['apex']), curve['rho'])
        return made, [(curve['a'], made.startSketchPoint), (curve['b'], made.endSketchPoint)]
    if kind == 'spline':
        return spline(ctx, info, curve, position)
    raise Unsupported('the sketch curve "%s" is not supported yet' % kind)


def is_reference(curve):
    """Whether a row curve only guides others and bounds no region."""
    return bool(curve.get('construction') or curve.get('centerline') or curve.get('infinite'))


def joined_ends(data):
    """The sketch with curve ends that lie together moved to one position, and the pairs of
    point indices that must also be held together."""
    points, ends, shared = data['points'], {}, set()
    for curve in data['curves']:
        if is_reference(curve):
            continue
        found = [curve[key] for key in ('a', 'b') if key in curve]
        if curve.get('pts') and not curve.get('periodic'):
            found += [curve['pts'][0], curve['pts'][-1]]
        # Both ends of one tiny curve stay apart, or it would collapse.
        for index in found:
            ends.setdefault(index, set()).add(curve['id'])
    cells, moved, pairs = {}, {}, []
    for constraint in data.get('constraints') or []:
        if constraint.get('type') == 'coincident':
            shared.add(frozenset((constraint.get('p'), constraint.get('q'))))
    for index in sorted(ends):
        u, v = points[index]['pos']
        cell = (math.floor(u / END_JOIN), math.floor(v / END_JOIN))
        near = [other for du in (-1, 0, 1) for dv in (-1, 0, 1)
                for other in cells.get((cell[0] + du, cell[1] + dv), [])
                if math.hypot(points[other]['pos'][0] - u,
                              points[other]['pos'][1] - v) <= END_JOIN
                and not ends[other] & ends[index]]
        if near:
            moved[index] = points[near[0]]['pos']
            if frozenset((index, near[0])) not in shared:
                pairs.append((index, near[0]))
        else:
            cells.setdefault(cell, []).append(index)
    if moved:
        points = [dict(point, pos=moved.get(index, point['pos']))
                  for index, point in enumerate(points)]
        data = dict(data, points=points)
    return data, pairs


def equation_curves(ctx, row, data):
    """A curve drawn from an equation is a spline through the points SolidCraft worked out from
    it, which the sketch holds. So it is drawn from those, without the equation."""
    splines = {curve['id'] for curve in data['curves']
               if curve['type'] == 'spline' and not curve.get('control')}
    for saved in data['equations']:
        saved = saved.get('degrees') or saved
        if saved.get('curve') not in splines or saved.get('z') is not None:
            raise Unsupported('this kind of sketch equation is not supported yet')
    ctx.notes.append('a curve of "%s" drawn from an equation keeps its shape, not the equation'
                     % (row.get('name') or 'a sketch'))


def step_sketch(ctx, row):
    data = row['sketch']
    for key in ('wires', 'wire_constraints'):
        if data.get(key):
            raise Unsupported('sketch %s are not supported yet' % key.replace('_', ' '))
    if data.get('equations'):
        equation_curves(ctx, row, data)
    if any(len(data.get(key) or []) > MAX_SKETCH_ITEMS
           for key in ('points', 'curves', 'constraints')):
        raise Unsupported('the sketch exceeds the script\'s size limit')
    plane, frame, on_a_face = sketch_support(ctx, row['plane'],
                                             (row.get('name') or 'Sketch') + ' plane')
    sketch = new_sketch(ctx, plane, on_a_face)
    info = SketchInfo(sketch, row, frame)
    info.plane, info.on_face = plane, on_a_face
    data, together = joined_ends(data)
    merges = []
    sketch.isComputeDeferred = True
    try:
        for index, curve in enumerate(data['curves']):
            made, ends = draw_curve(ctx, info, curve, data)
            if is_reference(curve):
                made.isConstruction = True
            info.curves[index] = made
            info.entities.append((made, curve['id']))
            for point, placed in ends:
                if point in info.points:
                    merges.append((placed, info.points[point]))
                else:
                    info.points[point] = placed
        for index, point in enumerate(data['points']):
            position = sketch_point(ctx, info, point['pos'])
            anchored = point.get('id') == 'origin' \
                and position.distanceTo(sketch.originPoint.geometry) < 1e-9
            if index not in info.points:
                info.points[index] = sketch.originPoint if anchored \
                    else sketch.sketchPoints.add(position)
            elif anchored:
                # A curve ends on the origin point: hold it there.
                merges.append((info.points[index], sketch.originPoint))
    finally:
        sketch.isComputeDeferred = False
    merges.extend((info.points[one], info.points[two]) for one, two in together)
    for one, two in merges:
        try:
            sketch.geometricConstraints.addCoincident(one, two)
        except RuntimeError:
            ctx.dropped += 1
    constrain(ctx, info, data)
    for index, curve in enumerate(data['curves']):
        if curve.get('fixed'):
            info.curves[index].isFixed = True
    for index, point in enumerate(data['points']):
        if point.get('fixed') and info.points[index] != sketch.originPoint:
            try:
                info.points[index].isFixed = True
            except RuntimeError:
                ctx.dropped += 1
    ctx.sketches[row['id']] = info
    return sketch


def positions(info):
    """Where every point is, and every radius."""
    points = [(point, point.geometry.x, point.geometry.y) for point in info.points.values()]
    radii = [(curve, curve.radius) for curve in info.curves.values()
             if getattr(curve, 'radius', None) is not None]
    return points, radii


def moved(before):
    points, radii = before
    return ([(point, x, y) for point, x, y in points
             if math.hypot(point.geometry.x - x, point.geometry.y - y) > 1e-6],
            [(curve, radius) for curve, radius in radii if abs(curve.radius - radius) > 1e-6])


def constrain(ctx, info, data):
    """Add constraints and dimensions one at a time, keeping every point and radius."""
    start = positions(info)
    for constraint in data.get('constraints', []):
        before = positions(info)
        try:
            made = add_constraint(ctx, info, constraint)
        except (RuntimeError, KeyError, IndexError):
            ctx.dropped += 1
            continue
        if made is None:
            ctx.dropped += 1
            continue
        points, radii = moved(before)
        if points or radii:
            ctx.dropped += 1
            if made is not True:
                made.deleteMe()
            for point, x, y in points:
                if point.isFixed:
                    point.isFixed = False
                delta = ctx.adsk.core.Vector3D.create(x - point.geometry.x, y - point.geometry.y, 0)
                # unverified: SketchPoint.move
                point.move(delta)
            for curve, radius in radii:
                try:
                    curve.radius = radius  # unverified: setting a radius
                except (RuntimeError, AttributeError):
                    pass
    if any(moved(start)):
        raise Unsupported('the sketch moved while it was constrained')


def uv_direction(data, curve):
    a, b = data['points'][curve['a']]['pos'], data['points'][curve['b']]['pos']
    length = math.hypot(b[0] - a[0], b[1] - a[1])
    if not length > 0:
        raise KeyError('degenerate line')
    return [(b[0] - a[0]) / length, (b[1] - a[1]) / length]


def angle_text_point(ctx, info, data, constraint):
    """A text position inside the pair of rays whose angle is the saved one."""
    one, two = data['curves'][constraint['a']], data['curves'][constraint['b']]
    da, db = uv_direction(data, one), uv_direction(data, two)
    p, q = data['points'][one['a']]['pos'], data['points'][two['a']]['pos']
    turn = da[0] * db[1] - da[1] * db[0]
    if abs(turn) < 1e-9:
        return None
    along = ((q[0] - p[0]) * db[1] - (q[1] - p[1]) * db[0]) / turn
    meet = [p[0] + da[0] * along, p[1] + da[1] * along]
    wanted = constraint['value'] + (math.pi if constraint.get('flip') else 0)
    wanted = abs(math.atan2(math.sin(wanted), math.cos(wanted)))
    for first in (1, -1):
        for second in (1, -1):
            a = [da[0] * first, da[1] * first]
            b = [db[0] * second, db[1] * second]
            between = math.acos(max(-1.0, min(1.0, a[0] * b[0] + a[1] * b[1])))
            if abs(between - wanted) < 1e-6:
                middle = unit([a[0] + b[0], a[1] + b[1], 0])
                return sketch_point(ctx, info, [meet[0] + middle[0], meet[1] + middle[1]]), wanted
    return None


def drive(ctx, info, dimension, constraint, magnitude, unit_name):
    """Give a new dimension its parameter or value."""
    if constraint.get('driven'):
        return dimension
    parameter = dimension.parameter
    if parameter is None:
        return dimension
    text = plain(magnitude) + ' ' + unit_name
    name = constraint.get('param')
    if name in ctx.renames and abs(ctx.number(name, unit_name) - magnitude) <= 1e-6 * max(1.0, magnitude):
        text = ctx.renames[name]
    elif name:
        ctx.notes.append('a dimension lost its parameter "%s"' % name)
    # Fusion holds lengths in cm and angles in radians.
    expected = internal(magnitude, unit_name)
    literal = plain(magnitude) + ' ' + unit_name
    try:
        parameter.expression = text
    except RuntimeError:
        ctx.kept_as_number(text)
        parameter.expression = literal
        return dimension
    ctx.verify(parameter, expected, literal)
    return dimension


def add_constraint(ctx, info, c):
    """The new constraint or dimension, True when it has no object, or None when not carried."""
    data = info.row['sketch']
    sketch = info.sketch
    geometric = sketch.geometricConstraints
    dimensions = sketch.sketchDimensions
    orientations = ctx.adsk.fusion.DimensionOrientations
    kind = c['type']
    point = info.points
    curve = info.curves
    text = ctx.adsk.core.Point3D.create(1, 1, 0)
    driving = not c.get('driven')
    horizontal = vertical = None
    if info.swapped is not None:
        horizontal, vertical = ('Vertical', 'Horizontal') if info.swapped else ('Horizontal', 'Vertical')
    if kind == 'coincident':
        return geometric.addCoincident(point[c['p']], point[c['q']])
    if kind == 'point_on_curve':
        return geometric.addCoincident(point[c['p']], curve[c['c']])
    if kind in ('horizontal', 'vertical'):
        name = horizontal if kind == 'horizontal' else vertical
        if name is None:
            return None
        return getattr(geometric, 'add' + name)(curve[c['l']])
    if kind in ('horizontal_points', 'vertical_points'):
        name = horizontal if kind == 'horizontal_points' else vertical
        if name is None:
            return None
        return getattr(geometric, 'add%sPoints' % name)(point[c['p']], point[c['q']])
    if kind == 'parallel':
        return geometric.addParallel(curve[c['a']], curve[c['b']])
    if kind == 'perpendicular':
        return geometric.addPerpendicular(curve[c['a']], curve[c['b']])
    if kind == 'tangent':
        return geometric.addTangent(curve[c['a']], curve[c['b']])
    if kind == 'smooth':
        return geometric.addSmooth(curve[c['a']], curve[c['b']])  # unverified
    if kind in ('equal', 'pattern_radius'):
        return geometric.addEqual(curve[c['a']], curve[c['b']])
    if kind == 'concentric':
        return geometric.addConcentric(curve[c['a']], curve[c['b']])
    if kind == 'collinear':
        return geometric.addCollinear(curve[c['a']], curve[c['b']])
    if kind == 'midpoint':
        return geometric.addMidPoint(point[c['p']], curve[c['l']])
    if kind == 'symmetric':
        return geometric.addSymmetry(point[c['p']], point[c['q']], curve[c['l']])
    if kind == 'symmetric_lines':
        return geometric.addSymmetry(curve[c['a']], curve[c['b']], curve[c['l']])
    if kind == 'fix':
        point[c['p']].isFixed = True
        return True
    if kind in ('distance', 'distance_x', 'distance_y', 'length'):
        if kind == 'length':
            line = curve[c['l']]
            ends = [line.startSketchPoint, line.endSketchPoint]
        else:
            ends = [point[c['p']], point[c['q']]]
        if kind in ('distance_x', 'distance_y'):
            name = horizontal if kind == 'distance_x' else vertical
            if name is None:
                return None
            orientation = getattr(orientations, name + 'DimensionOrientation')
        else:
            orientation = orientations.AlignedDimensionOrientation
        made = dimensions.addDistanceDimension(ends[0], ends[1], orientation, text, driving)
        return drive(ctx, info, made, c, abs(c['value']), 'mm')
    if kind == 'radius':
        made = dimensions.addRadialDimension(curve[c['c']], text, driving)
        return drive(ctx, info, made, c, abs(c['value']), 'mm')
    if kind == 'diameter':
        made = dimensions.addDiameterDimension(curve[c['c']], text, driving)
        return drive(ctx, info, made, c, abs(c['value']), 'mm')
    if kind == 'point_line_distance':
        # unverified: addOffsetDimension from a line to a point
        made = dimensions.addOffsetDimension(curve[c['l']], point[c['p']], text, driving)
        return drive(ctx, info, made, c, abs(c['value']), 'mm')
    if kind == 'angle':
        placed = angle_text_point(ctx, info, data, c)
        if placed is None:
            return None
        # unverified: addAngularDimension
        made = dimensions.addAngularDimension(curve[c['a']], curve[c['b']], placed[0], driving)
        return drive(ctx, info, made, c, math.degrees(placed[1]), 'deg')
    return None


# --- profiles ------------------------------------------------------------------------------

def profile_loops(info, profile):
    """(is outer, curve ids) for each loop; an id is None for a curve this script did not draw."""
    loops = []
    for loop in profile.profileLoops:
        ids = [info.curve_id(curve.sketchEntity) for curve in loop.profileCurves]
        loops.append((loop.isOuter, ids))
    return loops


def own_profiles(info):
    found = []
    for profile in info.sketch.profiles:
        loops = profile_loops(info, profile)
        if all(name is not None for _, ids in loops for name in ids):
            found.append((profile, loops))
    return found


def outer_ids(loops):
    return {name for outer, ids in loops if outer for name in ids}


def inside(segments, x, y):
    result = False
    for (ax, ay), (bx, by) in segments:
        if (ay > y) != (by > y) and x < ax + (y - ay) * (bx - ax) / (by - ay):
            result = not result
    return result


def profile_segments(profile, outer_only=False, inner_only=False):
    segments = []
    for loop in profile.profileLoops:
        if (outer_only and not loop.isOuter) or (inner_only and loop.isOuter):
            continue
        for curve in loop.profileCurves:
            evaluator = curve.geometry.evaluator
            ok, low, high = evaluator.getParameterExtents()
            if not ok:
                raise Unsupported('a profile boundary could not be read')
            ok, points = evaluator.getStrokes(low, high, 1e-5)
            if not ok or len(points) < 2:
                raise Unsupported('a profile boundary could not be read')
            points = [(p.x, p.y) for p in points]
            segments.extend(zip(points, points[1:]))
    return segments


def profile_at(ctx, info, candidates, uv):
    point = sketch_point(ctx, info, uv)
    found = [pair for pair in candidates if inside(profile_segments(pair[0]), point.x, point.y)]
    if len(found) != 1:
        raise Unsupported('%d sketch regions are at the picked point' % len(found))
    return found[0]


def interior(segments):
    """A point inside the region these segments bound, beside its longest one."""
    for (ax, ay), (bx, by) in sorted(
            segments, key=lambda s: -math.hypot(s[1][0] - s[0][0], s[1][1] - s[0][1])):
        length = math.hypot(bx - ax, by - ay)
        if not length > 0:
            break
        step = min(length * 1e-3, 1e-4)
        nx, ny = -(by - ay) / length * step, (bx - ax) / length * step
        for sign in (1, -1):
            x, y = (ax + bx) / 2 + sign * nx, (ay + by) / 2 + sign * ny
            if inside(segments, x, y):
                return x, y
    raise Unsupported('the sketch region could not be matched')


def linked_curves(data):
    """Ids of projected and included curves; intersections and text count as drawn."""
    drawn = {link['id'] for link in data.get('links') or []
             if link.get('kind') in ('intersect', 'text')}
    return {curve['id'] for curve in data.get('curves', [])
            if curve.get('link') and curve['link'] not in drawn}


def drawn_only(ctx, info, candidates):
    """The regions of the drawn curves alone, unless they make none."""
    data = info.row['sketch']
    linked = linked_curves(data)
    if not linked:
        return candidates
    # Fusion's own regions of the drawn curves, found in a sketch that holds only those.
    sketch = new_sketch(ctx, info.plane, info.on_face)
    alone = SketchInfo(sketch, info.row, (info.origin, info.x, info.y))
    data = joined_ends(data)[0]
    for curve in data['curves']:
        if curve['id'] not in linked and not is_reference(curve):
            draw_curve(ctx, alone, curve, data)
    regions = [profile_segments(profile) for profile in sketch.profiles]
    sketch.deleteMe()
    if not regions:
        return candidates
    found = []
    for pair in candidates:
        x, y = interior(profile_segments(pair[0]))
        if any(inside(region, x, y) for region in regions):
            found.append(pair)
    return found


def linked_faces(ctx, info, candidates, links):
    """The regions inside the faces the projections `links` outline, as SolidCraft picks them:
    a face is the regions of one projection's curves alone that lie in no other of them, and a
    curve drawn across it splits it into regions that are all taken."""
    data = info.row['sketch']
    projected = {link.get('id') for link in data.get('links') or []
                 if link.get('kind') == 'project'
                 and (link.get('source') or {}).get('type') == 'face'}
    if not links or len(set(links)) != len(links) or not set(links) <= projected:
        raise Unsupported('a projected face of the sketch could not be found')
    faces = []
    for name in links:
        # Fusion's own regions of these curves, found in a sketch that holds only them.
        sketch = new_sketch(ctx, info.plane, info.on_face)
        alone = SketchInfo(sketch, info.row, (info.origin, info.x, info.y))
        drawn = joined_ends(data)[0]
        for curve in drawn['curves']:
            if curve.get('link') == name:
                draw_curve(ctx, alone, dict(curve, construction=False), drawn)
        profiles = list(sketch.profiles)
        regions = [profile_segments(profile) for profile in profiles]
        outers = [profile_segments(profile, outer_only=True) for profile in profiles]
        sketch.deleteMe()
        found = []
        for index, region in enumerate(regions):
            x, y = interior(region)
            if not any(other != index and inside(outer, x, y)
                       for other, outer in enumerate(outers)):
                found.append(region)
        if not found:
            raise Unsupported('the outline of a face the sketch was made on makes no region')
        faces.extend(found)
    chosen = []
    for pair in candidates:
        x, y = interior(profile_segments(pair[0]))
        if any(inside(face, x, y) for face in faces):
            chosen.append(pair)
    return chosen


def row_segments(info, wanted):
    """The named row curves as straight segments in the sketch's own u and v."""
    data = info.row['sketch']
    points = [p['pos'] for p in data['points']]
    segments = []
    for curve in data['curves']:
        if curve['id'] not in wanted:
            continue
        kind = curve['type']
        if kind == 'line':
            path = [points[curve['a']], points[curve['b']]]
        elif kind in ('circle', 'arc'):
            center = points[curve['c']]
            if kind == 'circle':
                radius, first, last = curve['r'], 0.0, 2 * math.pi
            else:
                start = points[curve['a']]
                radius = math.hypot(start[0] - center[0], start[1] - center[1])
                first, last = arc_angles(center, start, points[curve['b']])
            path = [on_circle(center, radius, first + (last - first) * i / 64) for i in range(65)]
        elif kind == 'spline':
            path = [points[i] for i in curve['pts']]
        else:
            raise Unsupported('the sketch region could not be matched')
        segments.extend(zip(path, path[1:]))
    return segments


def point_inside(info, wanted):
    segments = row_segments(info, wanted)
    if not segments:
        raise Unsupported('the sketch region could not be matched')
    (ax, ay), (bx, by) = max(segments, key=lambda s: math.hypot(s[1][0] - s[0][0], s[1][1] - s[0][1]))
    length = math.hypot(bx - ax, by - ay)
    if not length > 0:
        raise Unsupported('the sketch region could not be matched')
    step = min(length * 1e-3, 1e-3)
    nx, ny = -(by - ay) / length * step, (bx - ax) / length * step
    for sign in (1, -1):
        x, y = (ax + bx) / 2 + sign * nx, (ay + by) / 2 + sign * ny
        if inside(segments, x, y):
            return [x, y]
    raise Unsupported('the sketch region could not be matched')


def region_for_loop(ctx, info, candidates, wanted):
    matches = [pair for pair in candidates if outer_ids(pair[1]) == wanted]
    if len(matches) == 1:
        return matches[0]
    if matches:
        raise Unsupported('several sketch regions have the same boundary curves')
    found = profile_at(ctx, info, candidates, point_inside(info, wanted))
    outer = outer_ids(found[1])
    if not (outer <= wanted or wanted <= outer):
        raise Unsupported('the sketch region could not be matched')
    return found


def material_regions(candidates):
    """SolidCraft's default pick: the regions inside an even number of the other regions'
    holes."""
    seen = {}
    for _, loops in candidates:
        for name in outer_ids(loops):
            seen[name] = seen.get(name, 0) + 1
    # SolidCraft also leaves out a gap that several shapes close off between them. Such a
    # region shares curves with the shapes around it.
    if len(candidates) > 2 and any(count > 1 for count in seen.values()):
        raise Unsupported('which regions between crossing or touching shapes are solid '
                          'cannot be told')
    holes = [profile_segments(pair[0], inner_only=True) for pair in candidates]
    found = []
    for index, pair in enumerate(candidates):
        x, y = interior(profile_segments(pair[0]))
        around = sum(1 for other, segments in enumerate(holes)
                     if other != index and segments and inside(segments, x, y))
        if around % 2 == 0:
            found.append(pair)
    return found


def select_profiles(ctx, info, selection):
    """The Fusion profiles a row's selection names."""
    candidates = own_profiles(info)
    if not candidates:
        raise Unsupported('the sketch has no closed region')
    kind = selection.get('type')
    chosen = []
    if kind in ('all', 'drawn_material'):
        drawn = drawn_only(ctx, info, candidates)
    if kind == 'all':
        chosen = drawn
    elif kind == 'curves':
        chosen = [region_for_loop(ctx, info, candidates, set(loop)) for loop in selection['loops']]
    elif kind == 'sided_curves':
        chosen = [region_for_loop(ctx, info, candidates, {s['curve'] for s in loop})
                  for loop in selection['loops']]
    elif kind == 'whole_boundaries':
        for region in selection['profiles']:
            holes = sorted(sorted(set(loop)) for loop in region['holes'])
            matches = [pair for pair in candidates
                       if outer_ids(pair[1]) == set(region['outer'])
                       and sorted(sorted(set(ids)) for outer, ids in pair[1] if not outer) == holes]
            if len(matches) != 1:
                raise Unsupported('%d sketch regions match the saved boundary' % len(matches))
            chosen.append(matches[0])
    elif kind == 'linked_faces':
        chosen = linked_faces(ctx, info, candidates, selection.get('links') or [])
    elif kind == 'points':
        chosen = [profile_at(ctx, info, candidates, uv) for uv in selection['points']]
    elif kind == 'drawn_material':
        chosen = drawn if len(drawn) == 1 else material_regions(drawn)
    elif kind == 'indices' and len(candidates) == 1 and selection.get('indices') == [0]:
        chosen = candidates
    else:
        raise Unsupported('this way of choosing sketch regions is not supported yet')
    result = []
    for profile, _ in chosen:
        if profile not in result:
            result.append(profile)
    if not result:
        raise Unsupported('no sketch region is selected')
    return ctx.collection(result)


def sketch_of(ctx, row):
    info = ctx.sketches.get(row.get('sketch'))
    if info is None:
        raise Unsupported('the sketch of this step was not built')
    return info


# --- features ------------------------------------------------------------------------------

def negated(ctx, expr, unit_name):
    return ctx.value('-(%s)' % ctx.value_source(expr, unit_name), unit_name)


EXTENT_KEYS = {'distance', 'convention', 'direction', 'distance2', 'start_offset', 'through_all',
               'through_all_to_corner', 'through_all_by_direction', 'taper', 'taper2', 'to',
               'to_offset', 'from', 'through_all2', 'to2', 'to_offset2', 'to_snapped_face',
               'one_sided_direction', 'corner', 'to_body_apart'}


def closed_loop(info, curves):
    """Whether the named sketch curves make exactly one closed loop."""
    chosen = [c for c in info.row['sketch']['curves'] if c['id'] in curves]
    if len(chosen) == 1 and (chosen[0]['type'] in ('circle', 'ellipse')
                             or chosen[0].get('periodic')):
        return True
    ends, links = {}, []
    for curve in chosen:
        if curve['type'] == 'line' or curve['type'] == 'arc':
            pair = (curve['a'], curve['b'])
        elif curve['type'] == 'spline' and not curve.get('periodic'):
            pair = (curve['pts'][0], curve['pts'][-1])
        else:
            return False
        points = info.row['sketch']['points']
        pair = tuple(tuple(round(v, 4) for v in points[i]['pos']) for i in pair)
        links.append(pair)
        for end in pair:
            ends[end] = ends.get(end, 0) + 1
    if not links or any(count != 2 for count in ends.values()):
        return False
    reached = set(links[0])
    for _ in links:
        for one, two in links:
            if one in reached or two in reached:
                reached.update((one, two))
    return len(reached) == len(ends)


def start_height(ctx, info, feature):
    """How far the flat starting cap of an extrude is from the sketch plane, in mm."""
    faces = feature.startFaces  # unverified: ExtrudeFeature.startFaces
    if not faces.count:
        return None
    point = faces.item(0).pointOnFace
    return dot(sub(scale(vector_list(point), 10), info.origin), info.normal)


def outline_points(data):
    """Points (sketch coordinates) on the curves a sketch draws, or None with a curve whose
    reach they do not show."""
    found = []
    for curve in data.get('curves') or []:
        if curve.get('construction'):
            continue
        if curve['type'] == 'line':
            found.extend(data['points'][curve[key]]['pos'] for key in ('a', 'b'))
        elif curve['type'] == 'circle':
            u, v = data['points'][curve['c']]['pos']
            radius = curve['r']
            found.extend([(u + radius, v), (u, v + radius), (u - radius, v), (u, v - radius)])
        else:
            return None
    return found


def to_next_face(ctx, info, row):
    """The extent of a To Next extrude as one To Object: the nearest flat face square to the
    extrude that the whole outline lands on. The step's check catches a body in between."""
    extent = dict(row['extent'])
    del extent['to_next']
    direction = extent.get('direction') or 'positive'
    refused = Unsupported('an extrude to the next face that is not one flat face square to it '
                          'is not supported yet')
    outline = outline_points(info.row['sketch'])
    if direction not in ('positive', 'negative') or row.get('thin') or not outline:
        raise refused
    way = scale(info.normal, 1 if direction == 'positive' else -1)
    found = []
    for body in ctx.root.bRepBodies:
        for face in body.faces:
            flat = flat_face(ctx, face)
            if flat is None or abs(abs(dot(flat[1], way)) - 1) > 1e-9:
                continue
            ahead = dot(sub(flat[0], info.origin), way)
            if ahead <= 1e-6:
                continue
            landed = [add(info.model(uv), scale(way, ahead)) for uv in outline]
            if all(on_face(ctx, face, point) for point in landed):
                found.append((ahead, landed))
    if not found:
        raise refused
    landed = min(found, key=lambda one: one[0])[1]
    middle = scale([sum(values) for values in zip(*landed)], 1 / len(landed))
    extent.pop('distance', None)
    extent['to'] = middle
    return extent


def step_extrude(ctx, row):
    fusion = ctx.adsk.fusion
    only(row, COMMON_KEYS | {'sketch', 'profiles', 'extent', 'operation', 'targets',
                             'target_features', 'thin'}, 'extrude')
    extent = row['extent']
    info = sketch_of(ctx, row)
    if extent.get('to_next'):
        extent = to_next_face(ctx, info, row)
    only(extent, EXTENT_KEYS, 'extrude extent')
    thin = row.get('thin')
    side_of_wall = 'center'
    if thin:
        only(thin, {'curves', 'thickness', 'side', 'whole_curves'}, 'thin wall')
        side_of_wall = thin.get('side', 'center')
        if side_of_wall not in ('center', 'inside', 'outside'):
            raise Unsupported('a "%s" thin wall is not supported yet' % side_of_wall)
        if side_of_wall != 'center' and not closed_loop(info, thin['curves']):
            raise Unsupported('a thin wall on one side of curves that are not one closed loop '
                              'is not supported yet')
        chosen = [entity for entity, name in info.entities if name in thin['curves']]
        if len(chosen) != len(thin['curves']) or not chosen:
            raise Unsupported('the thin wall curves were not found')
        profile = ctx.root.createOpenProfile(ctx.collection(chosen), False)
    else:
        profile = select_profiles(ctx, info, row.get('profiles') or {'type': 'all'})
    features = ctx.root.features.extrudeFeatures

    direction = extent.get('direction') or 'positive'
    if direction not in ('positive', 'negative', 'symmetric'):
        raise Unsupported('this extrude direction is not supported yet')
    # SolidCraft reads a second distance as two sides, the first one along the normal.
    if direction == 'symmetric' and 'distance2' in extent and 'to' not in extent:
        direction = 'positive'
    distance = extent.get('distance', '0 mm')
    two = 'distance2' in extent or bool(extent.get('through_all2')) or 'to2' in extent
    if extent.get('taper') and extent.get('corner'):
        raise Unsupported('a taper corner choice is not supported yet')

    def taper(key):
        return ctx.value(extent.get(key) or extent.get('taper') or '0 deg', 'deg')

    def height(point):
        """How far a position (mm) is from the sketch plane, along the row's normal."""
        return dot(sub(ctx.numbers(point), info.origin), info.normal)

    def start_level():
        level = height(extent['from']) if 'from' in extent else 0.0
        offset = extent.get('start_offset')
        return level + (ctx.number(offset, 'mm') if offset else 0.0)

    def toward(target, offset):
        """1 or -1: the side of the start where To Object ends."""
        level, start = height(extent[target]), start_level()
        if abs(level - start) < 1e-9:
            raise Unsupported('the side a To Object face is on is not certain')
        way = 1 if level > start else -1
        past = ctx.number(extent[offset], 'mm') if extent.get(offset) else 0.0
        if (level + way * past - start) * way <= 1e-9:
            raise Unsupported('a To Object offset back past the start is not supported yet')
        return way

    def side(length, through, target, offset):
        if extent.get(through):
            return fusion.ThroughAllExtentDefinition.create()
        if target in extent:
            made = fusion.ToEntityExtentDefinition.create(ctx.face_at(extent[target]), False)
            if extent.get(offset) and ctx.number(extent[offset], 'mm') != 0:
                # unverified: the offset property and its sign
                made.offset = ctx.value(extent[offset], 'mm')
            return made
        number = ctx.number(length, 'mm')
        value = negated(ctx, length, 'mm') if number < 0 else ctx.value(length, 'mm')
        return fusion.DistanceExtentDefinition.create(value)

    way = -1 if direction == 'negative' else 1
    # Where the start moves along the normal when both saved ends lie on one side of it.
    moved_start, length, length2 = None, distance, extent.get('distance2')
    entered = ('distance2' in extent and 'to' not in extent and 'to2' not in extent
               and not extent.get('through_all') and not extent.get('through_all2'))
    if entered:
        # The ends along the direction: the first distance one way, the second the other.
        one = ctx.number(distance, 'mm')
        two_back = ctx.number(extent['distance2'], 'mm')
        if min(one, two_back) <= 1e-9:
            if extent.get('taper') or extent.get('taper2'):
                raise Unsupported('a taper on two sides whose ends lie on one side of the start '
                                  'is not supported yet')
            ends = sorted([(one, ctx.value_source(distance, 'mm')),
                           (-two_back, '-(%s)' % ctx.value_source(extent['distance2'], 'mm'))],
                          key=lambda end: end[0])
            (low, low_source), (high, high_source) = ends
            if high - low <= 1e-9:
                raise Unsupported('the extrude has no length')
            if low < -1e-9 and high > 1e-9:
                length, length2 = high_source, '-(%s)' % low_source
            else:
                two, entered = False, False
                length = '(%s) - (%s)' % (high_source, low_source)
                moved_start = low_source if way > 0 else '-(%s)' % low_source

    def first_side():
        """1 or -1: the side of the sketch the first end is on, along the row's normal."""
        if 'to' in extent:
            return toward('to', 'to_offset')
        if extent.get('through_all'):
            # A negative saved distance keeps its side, except in designs saved before it did.
            kept = 0.0
            if not extent.get('through_all_by_direction'):
                try:
                    kept = ctx.number(distance, 'mm')
                except Unsupported:
                    kept = 0.0
            return -way if kept < 0 else way
        return -way if ctx.number(length, 'mm') < 0 else way

    def fusion_side(sign):
        return -sign if info.flip else sign

    def build_ends(spec):
        if direction == 'symmetric' and 'to' not in extent:
            if two:
                raise Unsupported('a symmetric extrude with these ends is not supported yet')
            if extent.get('through_all'):
                ok = spec.setTwoSidesExtent(fusion.ThroughAllExtentDefinition.create(),
                                            fusion.ThroughAllExtentDefinition.create(),
                                            taper('taper'), taper('taper'))
            else:
                ok = spec.setSymmetricExtent(ctx.value(length, 'mm'),
                                             extent.get('convention') == 'total_distance',
                                             taper('taper'))
        elif two:
            first = first_side()
            if 'to2' in extent:
                second = toward('to2', 'to_offset2')
            elif extent.get('through_all2') or 'to' in extent or extent.get('through_all'):
                second = -first
            else:
                second = -way
            if (not entered and 'distance2' in extent and 'to2' not in extent
                    and not extent.get('through_all2')
                    and ctx.number(extent['distance2'], 'mm') < 0):
                raise Unsupported('two sides with a negative distance are not supported yet')
            if first == second:
                raise Unsupported('two sides that end on one side are not supported yet')
            one = side(length, 'through_all', 'to', 'to_offset')
            other = side(length2, 'through_all2', 'to2', 'to_offset2')
            tapers = [taper('taper'), taper('taper2')]
            if fusion_side(first) < 0:
                one, other = other, one
                tapers.reverse()
            ok = spec.setTwoSidesExtent(one, other, *tapers)
        else:
            sides = fusion.ExtentDirections
            sign = first_side()
            ok = spec.setOneSideExtent(side(length, 'through_all', 'to', 'to_offset'),
                                       sides.NegativeExtentDirection if fusion_side(sign) < 0
                                       else sides.PositiveExtentDirection, taper('taper'))
        if not ok:
            raise Unsupported('Fusion did not accept the extrude ends')

    offset = extent.get('start_offset')
    if moved_start:
        offset = ('(%s) + (%s)' % (ctx.value_source(offset, 'mm'), moved_start) if offset
                  else moved_start)
    moved = bool(offset) and ctx.number(offset, 'mm') != 0
    if 'from' in extent and (moved or moved_start):
        face = ctx.face_at(extent['from'])
        # unverified: SurfaceTypes.PlaneSurfaceType and Plane.normal
        if face.geometry.surfaceType != ctx.adsk.core.SurfaceTypes.PlaneSurfaceType \
                or abs(dot(vector_list(face.geometry.normal), info.normal)) < 0.999999:
            raise Unsupported('an offset from a slanted or curved starting face is not '
                              'supported yet')

    def build(operation, wall, sign):
        spec = features.createInput(profile, operation)
        build_ends(spec)
        if 'from' in extent:
            amount = '0 mm'
            if moved:
                amount = offset if sign > 0 else '-(%s)' % ctx.value_source(offset, 'mm')
            spec.startExtent = fusion.FromEntityStartDefinition.create(
                ctx.face_at(extent['from']), ctx.value(amount, 'mm'))
        elif moved:
            spec.startExtent = fusion.OffsetStartDefinition.create(
                negated(ctx, offset, 'mm') if info.flip else ctx.value(offset, 'mm'))
        if thin and not spec.setThinExtrude(wall, ctx.value(thin['thickness'], 'mm')):
            raise Unsupported('Fusion did not accept the thin wall')
        # A trial built as a new body takes no target bodies.
        if operation == ctx.operation(row):
            limit(ctx, row, spec)
        return spec

    wall, sign = None, -1 if info.flip else 1
    if thin:
        # Measured on 2707.1.38 with a circle, and with a rectangle drawn either way round:
        # Side1 lies inside the loop and Side2 outside it. A loop it answers otherwise for
        # builds the other wall, which the check of the result after the step refuses.
        locations = fusion.ThinExtrudeWallLocation
        wall = {'center': locations.Center, 'inside': locations.Side1,
                'outside': locations.Side2}[side_of_wall]
    if not ('from' in extent and moved):
        made = features.add(build(ctx.operation(row), wall, sign))
    else:
        # The sign of an offset from a face is unverified, so the start of the result decides.
        wanted = height(extent['from']) + ctx.number(offset, 'mm')
        for way_off in (sign, -sign):
            made = features.add(build(ctx.operation(row), wall, way_off))
            found = start_height(ctx, info, made)
            if found is not None and abs(found - wanted) < 1e-3:
                break
            if not made.deleteMe():
                raise Unsupported('a trial of the starting face could not be removed')
        else:
            raise Unsupported('the extrude does not start at the saved offset from its face')
    # "to_body_apart" keeps the join to its targets, or to whatever the extrude meets without
    # any, which is what Fusion's own join does.
    if row.get('operation') == 'join' and 'to' in extent and not extent.get('to_body_apart') \
            and (row.get('targets') or row.get('participants')):
        # Unset, SolidCraft also joins the body the extrude runs to.
        body = ctx.face_at(extent['to']).body
        limited = ctx.participants(row)
        if limited and body.entityToken not in [one.entityToken for one in limited]:
            raise Unsupported('a join that also takes the body it runs to, beside named '
                              'targets, is not supported yet')
    return made


def axis_direction(entity):
    """Which way the axis Fusion turns about points."""
    line = getattr(entity, 'worldGeometry', None)  # unverified: SketchLine.worldGeometry
    if line is not None:
        return unit(sub(vector_list(line.endPoint), vector_list(line.startPoint)))
    return unit(vector_list(entity.geometry.direction))


def sweep_sign(ctx, info, profiles, origin, direction):
    """1 when a right-hand turn about the axis first moves each region toward the sketch
    normal, -1 when it moves it away, judged at the region's point farthest from the axis."""
    signs = set()
    for profile in profiles:
        reach, farthest = 0.0, 0.0
        for segment in profile_segments(profile, outer_only=True):
            for x, y in segment:
                place = info.sketch.sketchToModelSpace(ctx.adsk.core.Point3D.create(x, y, 0))
                arm = sub(scale(vector_list(place), 10), origin)
                moving = dot(cross(unit(direction), arm), info.normal)
                if abs(moving) > reach:
                    reach, farthest = abs(moving), moving
        if reach <= 1e-9:
            raise Unsupported('the side of the axis the profile is on is not certain')
        signs.add(1 if farthest > 0 else -1)
    if len(signs) != 1:
        raise Unsupported('regions on both sides of the axis are not supported yet')
    return signs.pop()


def step_revolve(ctx, row):
    only(row, COMMON_KEYS | {'sketch', 'profiles', 'axis', 'angle', 'angle2', 'symmetric',
                             'convention', 'operation', 'targets', 'target_features',
                             'join_profile_arcs', 'join_profile_curves'}, 'revolve')
    info = sketch_of(ctx, row)
    profile = select_profiles(ctx, info, row.get('profiles') or {'type': 'all'})
    origin, direction = ctx.axis_line(row['axis'], info)
    axis = ctx.axis(row['axis'], info)
    features = ctx.root.features.revolveFeatures
    spec = features.createInput(profile, axis, ctx.operation(row))
    angle = ctx.number(row['angle'], 'deg')
    second = row.get('angle2')

    def turn(expr, factor=1, half=False):
        text = ctx.value_source(expr, 'deg')
        if half:
            text = '(%s) / 2' % text
        if factor < 0:
            text = '-(%s)' % text
        return ctx.value(text, 'deg')

    # unverified: that a positive angle turns right-handed about the axis entity's direction
    if abs(angle) >= 360 - 1e-9:
        ok = spec.setAngleExtent(False, ctx.value('360 deg', 'deg'))
    else:
        # SolidCraft turns toward the sketch normal, whichever way the axis points.
        profiles = [profile.item(i) for i in range(profile.count)]
        sign = sweep_sign(ctx, info, profiles, origin, axis_direction(axis))
        both = row.get('symmetric') or (second is not None and ctx.number(second, 'deg') != 0)
        # The older convention then shifts both sides about the row's own axis direction.
        if both and row.get('convention') != 'sketch_normal' \
                and sweep_sign(ctx, info, profiles, origin, direction) > 0:
            raise Unsupported('this older two-sided revolve is not supported yet')
        if row.get('symmetric'):
            ok = spec.setAngleExtent(True, turn(row['angle'], half=True))
        elif second is not None:
            one, two = turn(row['angle']), turn(second)
            if sign < 0:
                one, two = two, one
            ok = spec.setTwoSideAngleExtent(one, two)
        else:
            ok = spec.setAngleExtent(False, turn(row['angle'], sign))
    if not ok:
        raise Unsupported('Fusion did not accept the revolve angle')
    limit(ctx, row, spec)
    return features.add(spec)


def helper_sketch(ctx, row, plane_ref):
    """A sketch a primitive is built from, on the plane of `plane_ref`."""
    name = row.get('name') or row['type']
    sketch = ctx.root.sketches.add(ctx.plane(plane_ref, name + ' plane'))
    sketch.name = name + ' sketch'
    info = SketchInfo(sketch, {'sketch': {'points': [], 'curves': []}}, ctx.frame(plane_ref))
    return info


def custom(origin, x, y):
    return {'type': 'custom', 'plane': {'origin': origin, 'x_dir': x, 'y_dir': y}}


def dimension(ctx, add_dimension, expr):
    """A primitive's size, kept as its expression; refusals leave the drawn size."""
    try:
        made = add_dimension()
        if made.parameter is not None:
            literal = ctx.literal(expr, 'mm')
            made.parameter.expression = ctx.checked(expr, 'mm')
            ctx.verify(made.parameter, internal(ctx.number(expr, 'mm'), 'mm'), literal)
    except RuntimeError:
        ctx.dropped += 1


def only_profile(info):
    if info.sketch.profiles.count != 1:
        raise Unsupported('the primitive outline is not one region')
    return info.sketch.profiles.item(0)


def limit(ctx, row, spec):
    """Limit a join, cut, or intersect to the bodies the row names."""
    bodies = ctx.participants(row)
    if bodies is not None:
        spec.participantBodies = bodies


def extrude_up(ctx, row, info, height):
    fusion = ctx.adsk.fusion
    features = ctx.root.features.extrudeFeatures
    spec = features.createInput(only_profile(info), ctx.operation(row))
    way = fusion.ExtentDirections
    ok = spec.setOneSideExtent(
        fusion.DistanceExtentDefinition.create(ctx.value(height, 'mm')),
        way.NegativeExtentDirection if info.flip else way.PositiveExtentDirection,
        ctx.value('0 deg', 'deg'))
    if not ok:
        raise Unsupported('Fusion did not accept the height')
    limit(ctx, row, spec)
    return features.add(spec)


def positive(ctx, row, key):
    value = ctx.number(row[key], 'mm')
    if not value > 0:
        raise Unsupported('the %s is not a positive size' % key)
    return value


PRIMITIVE_KEYS = COMMON_KEYS | {'operation'}


def step_box(ctx, row):
    only(row, PRIMITIVE_KEYS | {'corner', 'length', 'width', 'height', 'centred'}, 'box')
    corner = ctx.numbers(row['corner'])
    length, width = positive(ctx, row, 'length'), positive(ctx, row, 'width')
    height = positive(ctx, row, 'height')
    if row.get('centred'):
        corner = sub(corner, [length / 2, width / 2, height / 2])
    info = helper_sketch(ctx, row, custom([0, 0, corner[2]], [1, 0, 0], [0, 1, 0]))
    ends = [sketch_point(ctx, info, [corner[0], corner[1]]),
            sketch_point(ctx, info, [corner[0] + length, corner[1] + width])]
    lines = info.sketch.sketchCurves.sketchLines.addTwoPointRectangle(*ends)
    geometric = info.sketch.geometricConstraints
    along_u, along_v = ('Vertical', 'Horizontal') if info.swapped else ('Horizontal', 'Vertical')
    for index, name in ((0, along_u), (1, along_v), (2, along_u), (3, along_v)):
        try:
            getattr(geometric, 'add' + name)(lines.item(index))
        except RuntimeError:
            ctx.dropped += 1
    orientations = ctx.adsk.fusion.DimensionOrientations
    for index, key, name in ((0, 'length', along_u), (1, 'width', along_v)):
        orientation = getattr(orientations, name + 'DimensionOrientation')
        line = lines.item(index)
        dimension(ctx, lambda: info.sketch.sketchDimensions.addDistanceDimension(
            line.startSketchPoint, line.endSketchPoint, orientation,
            ctx.adsk.core.Point3D.create(0, -1, 0)), row[key])
    return extrude_up(ctx, row, info, row['height'])


def step_cylinder(ctx, row):
    only(row, PRIMITIVE_KEYS | {'base', 'axis', 'radius', 'height'}, 'cylinder')
    base = ctx.numbers(row['base'])
    axis = unit(ctx.numbers(row.get('axis') or [0, 0, 1], ''))
    radius = positive(ctx, row, 'radius')
    positive(ctx, row, 'height')
    across = unit(cross(axis, [0, 1, 0] if abs(axis[0]) > 0.9 else [1, 0, 0]))
    info = helper_sketch(ctx, row, custom(base, across, cross(axis, across)))
    circle = info.sketch.sketchCurves.sketchCircles.addByCenterRadius(
        sketch_point(ctx, info, [0, 0]), radius / 10)
    dimension(ctx, lambda: info.sketch.sketchDimensions.addDiameterDimension(
        circle, ctx.adsk.core.Point3D.create(1, 1, 0)),
        '2 * (%s)' % ctx.value_source(row['radius']))
    return extrude_up(ctx, row, info, row['height'])


def revolve_about(ctx, row, info, line):
    features = ctx.root.features.revolveFeatures
    spec = features.createInput(only_profile(info), line, ctx.operation(row))
    if not spec.setAngleExtent(False, ctx.value('360 deg', 'deg')):
        raise Unsupported('Fusion did not accept the revolve angle')
    limit(ctx, row, spec)
    return features.add(spec)


def step_sphere(ctx, row):
    only(row, PRIMITIVE_KEYS | {'center', 'radius'}, 'sphere')
    center = ctx.numbers(row['center'])
    radius = positive(ctx, row, 'radius')
    info = helper_sketch(ctx, row, custom(center, [1, 0, 0], [0, 0, 1]))
    bottom, side, top = [sketch_point(ctx, info, uv)
                         for uv in ([0, -radius], [radius, 0], [0, radius])]
    curves = info.sketch.sketchCurves
    arc = curves.sketchArcs.addByThreePoints(bottom, side, top)
    line = curves.sketchLines.addByTwoPoints(arc.startSketchPoint, arc.endSketchPoint)
    dimension(ctx, lambda: info.sketch.sketchDimensions.addRadialDimension(
        arc, ctx.adsk.core.Point3D.create(1, 1, 0)), row['radius'])
    return revolve_about(ctx, row, info, line)


def step_torus(ctx, row):
    only(row, PRIMITIVE_KEYS | {'center', 'major', 'minor'}, 'torus')
    center = ctx.numbers(row['center'])
    major, minor = positive(ctx, row, 'major'), positive(ctx, row, 'minor')
    if minor >= major:
        raise Unsupported('a torus that crosses its own axis is not supported yet')
    info = helper_sketch(ctx, row, custom(center, [1, 0, 0], [0, 0, 1]))
    curves = info.sketch.sketchCurves
    circle = curves.sketchCircles.addByCenterRadius(sketch_point(ctx, info, [major, 0]), minor / 10)
    line = curves.sketchLines.addByTwoPoints(sketch_point(ctx, info, [0, -minor]),
                                             sketch_point(ctx, info, [0, minor]))
    line.isConstruction = True
    dimension(ctx, lambda: info.sketch.sketchDimensions.addDiameterDimension(
        circle, ctx.adsk.core.Point3D.create(1, 1, 0)),
        '2 * (%s)' % ctx.value_source(row['minor']))
    return revolve_about(ctx, row, info, line)


def follows(ctx, expr):
    """Whether an expression names a parameter, so that a number in its place loses it."""
    if not isinstance(expr, str):
        return False
    try:
        return any(name in ctx.parameters for name in references(expr))
    except Unsupported:
        return False


def world_axis(vector):
    """The world axis (0, 1, or 2) a direction runs along, or None."""
    for index in range(3):
        if abs(abs(vector[index]) - 1) < 1e-9:
            return index
    return None


def place_by(ctx, info, anchor, point, target, formulas):
    """Hold the sketch point `point`, drawn at `target` (mm), to the sketch point `anchor` by
    dimensions that carry `formulas`: by world axis (0, 1, or 2), the expression of how far
    the target is from the anchor along it. Returns the axes whose formula could not be
    carried."""
    sketch = info.sketch
    start = scale(vector_list(sketch.sketchToModelSpace(anchor.geometry)), 10)
    directions = {}
    for name, direction in (('Horizontal', sketch.xDirection), ('Vertical', sketch.yDirection)):
        axis = world_axis(vector_list(direction))
        if axis is not None:
            directions[axis] = name
    orientations = ctx.adsk.fusion.DimensionOrientations
    lost = []
    for axis, expr in sorted(formulas.items()):
        name = directions.get(axis)
        delta = target[axis] - start[axis]
        if name is None or abs(delta) <= 1e-9:
            lost.append(axis)
            continue
        source = ctx.value_source(expr, 'mm')
        if delta < 0:
            source = '-(%s)' % source
        try:
            made = sketch.sketchDimensions.addDistanceDimension(
                anchor, point, getattr(orientations, name + 'DimensionOrientation'),
                ctx.adsk.core.Point3D.create(1, 1, 0))
            literal = ctx.literal(source, 'mm')
            made.parameter.expression = ctx.checked(source, 'mm')
            ctx.verify(made.parameter, internal(ctx.number(source, 'mm'), 'mm'), literal)
        except (RuntimeError, AttributeError):
            lost.append(axis)
    return lost


def outline(ctx, info, corners):
    """A closed outline of straight lines through `corners` (model mm), corners that fall
    together drawn once. Returns the sketch points and lines."""
    places = []
    for corner in corners:
        if not places or math.dist(places[-1], corner) > 1e-6:
            places.append(corner)
    if len(places) > 1 and math.dist(places[0], places[-1]) <= 1e-6:
        places.pop()
    if len(places) < 3:
        raise Unsupported('the outline has no area')
    lines = info.sketch.sketchCurves.sketchLines
    made = [lines.addByTwoPoints(*[info.sketch.modelToSketchSpace(ctx.point(p))
                                   for p in places[:2]])]
    for place in places[2:]:
        made.append(lines.addByTwoPoints(made[-1].endSketchPoint,
                                         info.sketch.modelToSketchSpace(ctx.point(place))))
    made.append(lines.addByTwoPoints(made[-1].endSketchPoint, made[0].startSketchPoint))
    points = [line.startSketchPoint for line in made]
    return places, points, made


def step_cone(ctx, row):
    only(row, PRIMITIVE_KEYS | {'base', 'axis', 'radius', 'top_radius', 'height', 'references'},
         'cone')
    if row.get('references'):
        raise Unsupported('a cone placed by references is not supported yet')
    base = ctx.numbers(row['base'])
    axis = unit(ctx.numbers(row.get('axis') or [0, 0, 1], ''))
    radius = positive(ctx, row, 'radius')
    height = positive(ctx, row, 'height')
    top = ctx.number(row['top_radius'], 'mm')
    if top < 0:
        raise Unsupported('the top radius is negative')
    across = unit(cross(axis, [0, 1, 0] if abs(axis[0]) > 0.9 else [1, 0, 0]))
    info = helper_sketch(ctx, row, custom(base, across, axis))

    def at(u, v):
        return add(add(base, scale(across, u)), scale(axis, v))

    places, points, lines = outline(ctx, info, [at(0, 0), at(radius, 0), at(top, height),
                                                at(0, height)])
    geometric = info.sketch.geometricConstraints
    closing = lines[-1]  # along the axis
    try:
        geometric.addPerpendicular(lines[0], closing)
        if len(places) == 4:
            geometric.addPerpendicular(lines[2], closing)
    except RuntimeError:
        ctx.dropped += 1
    aligned = ctx.adsk.fusion.DimensionOrientations.AlignedDimensionOrientation
    sizes = [(lines[0], row['radius']), (closing, row['height'])]
    if len(places) == 4:
        sizes.append((lines[2], row['top_radius']))
    for line, expr in sizes:
        dimension(ctx, lambda: info.sketch.sketchDimensions.addDistanceDimension(
            line.startSketchPoint, line.endSketchPoint, aligned,
            ctx.adsk.core.Point3D.create(1, 1, 0)), expr)
    return revolve_about(ctx, row, info, closing)


def wedge_prism(ctx, row, plane_ref, corners, length, operation, within):
    """An extrude of the outline `corners`, `length` (mm) along the normal of `plane_ref`."""
    info = helper_sketch(ctx, row, plane_ref)
    places, points, _ = outline(ctx, info, corners)
    features = ctx.root.features.extrudeFeatures
    spec = features.createInput(only_profile(info), operation)
    way = ctx.adsk.fusion.ExtentDirections
    if not spec.setOneSideExtent(
            ctx.adsk.fusion.DistanceExtentDefinition.create(ctx.value(length, 'mm')),
            way.NegativeExtentDirection if info.flip else way.PositiveExtentDirection,
            ctx.value('0 deg', 'deg')):
        raise Unsupported('Fusion did not accept the wedge')
    if within is not None:
        spec.participantBodies = within  # measured on 2707.1.38 with an intersect
    return features.add(spec), info, places, points


def step_wedge(ctx, row):
    only(row, PRIMITIVE_KEYS | {'corner', 'length', 'width', 'height', 'top_x_min', 'top_x_max',
                                'top_z_min', 'top_z_max', 'turn'}, 'wedge')
    if row.get('turn') is not None:
        raise Unsupported('a turned wedge is not supported yet')
    corner = ctx.numbers(row['corner'])
    length, width = positive(ctx, row, 'length'), positive(ctx, row, 'width')
    height = positive(ctx, row, 'height')
    x0, x1, z0, z1 = [ctx.number(row[key], 'mm')
                      for key in ('top_x_min', 'top_x_max', 'top_z_min', 'top_z_max')]
    if x1 - x0 < -1e-9 or z1 - z0 < -1e-9:
        raise Unsupported('a wedge whose top spans run backward is not supported yet')
    x, y, z = corner
    # Each pair of sides leans in one direction only, so the wedge is what two prisms share:
    # one with the outline seen from above, and one with the outline seen along x.
    low, high = min(0.0, z0), max(height, z1)
    fusion = ctx.adsk.fusion.FeatureOperations
    first, info, places, points = wedge_prism(
        ctx, row, custom([x, y, z + low], [1, 0, 0], [0, 1, 0]),
        [[x, y, z + low], [x + length, y, z + low], [x + x1, y + width, z + low],
         [x + x0, y + width, z + low]],
        high - low, fusion.NewBodyFeatureOperation, None)
    wedge_sizes(ctx, row, info, places, points, [x, y, z + low], 0, length, ('top_x_min',
                                                                             'top_x_max'))
    body = first.bodies.item(0)
    left, right = min(0.0, x0), max(length, x1)
    made, info, places, points = wedge_prism(
        ctx, row, custom([x + left, y, z], [0, 1, 0], [0, 0, 1]),
        [[x + left, y, z], [x + left, y, z + height], [x + left, y + width, z + z1],
         [x + left, y + width, z + z0]],
        right - left, fusion.IntersectFeatureOperation, [body])
    wedge_sizes(ctx, row, info, places, points, [x + left, y, z], 2, height, ('top_z_min',
                                                                              'top_z_max'))
    if (row.get('operation') or 'new_body') == 'new_body':
        return made
    targets = ctx.participants(row)
    if targets is None:
        targets = [one for one in ctx.root.bRepBodies
                   if one.isSolid and one.entityToken != body.entityToken]
    if len(targets) != 1:
        raise Unsupported('a wedge that changes %d bodies is not supported yet' % len(targets))
    features = ctx.root.features.combineFeatures
    spec = features.createInput(targets[0], ctx.collection([body]))
    spec.operation = ctx.operation(row)
    spec.isKeepToolBodies = False
    return features.add(spec)


def wedge_sizes(ctx, row, info, places, points, origin, across, size, spans):
    """Carry a wedge prism's sizes into its sketch. Its corners are dimensioned from the first
    one; `across` is the world axis the spans are measured along, and y the other one."""
    geometric = info.sketch.geometricConstraints
    anchor = points[0]
    anchor.isFixed = True

    def hold(index, expr_by_axis):
        place = places[index]
        target = list(place)
        for axis in expr_by_axis:
            if abs(target[axis] - origin[axis]) <= 1e-9:
                name = across_name(info, axis)
                if name is not None:
                    getattr(geometric, 'add%sPoints' % name)(anchor, points[index])
        formulas = {axis: expr for axis, expr in expr_by_axis.items()
                    if abs(target[axis] - origin[axis]) > 1e-9}
        if place_by(ctx, info, anchor, points[index], target, formulas):
            ctx.dropped += 1

    def find(u, v):
        for index, place in enumerate(places):
            if abs(place[across] - origin[across] - u) <= 1e-9 \
                    and abs(place[1] - origin[1] - v) <= 1e-9:
                return index
        return None

    width = ctx.number(row['width'], 'mm')
    wanted = [(find(size, 0.0), {across: row['length' if across == 0 else 'height']}),
              (find(ctx.number(row[spans[0]], 'mm'), width),
               {1: row['width'], across: row[spans[0]]}),
              (find(ctx.number(row[spans[1]], 'mm'), width),
               {1: row['width'], across: row[spans[1]]})]
    done = set()
    for index, formulas in wanted:
        if index is None or index in done or index == 0:
            continue
        done.add(index)
        hold(index, formulas)


def across_name(info, axis):
    """The constraint that lines two sketch points up where their coordinate along the world
    axis `axis` is the same, or None."""
    if world_axis(vector_list(info.sketch.xDirection)) == axis:
        return 'Vertical'
    if world_axis(vector_list(info.sketch.yDirection)) == axis:
        return 'Horizontal'
    return None


def grown(ctx, row, tools):
    """The tools with their faces moved out by the saved offset, corners kept sharp. Tools the
    design keeps are copied first, because SolidCraft leaves them unchanged."""
    if row.get('keep_tools'):
        known = ctx.body_tokens()
        # CopyPasteBodies is unverified.
        ctx.root.features.copyPasteBodies.add(ctx.collection(tools))
        copies = [body for body in ctx.root.bRepBodies if body.entityToken not in known]
        if len(copies) != len(tools):
            raise Unsupported('the tool bodies could not be copied')
        tools = copies
        ctx.helpers.update(body.entityToken for body in copies)
    picked = [ctx.face_at(point) for point in row.get('offset_faces') or []]
    features = ctx.root.features.offsetFacesFeatures
    for tool in tools:
        faces = list(tool.faces)
        if picked:
            tokens = {face.entityToken for face in picked}
            faces = [face for face in faces if face.entityToken in tokens]
        if faces:
            features.add(features.createInput(faces, ctx.value(row['offset'], 'mm')))
    return tools


def step_combine(ctx, row):
    only(row, PRIMITIVE_KEYS | {'target', 'tools', 'keep_tools', 'offset', 'offset_edges',
                               'offset_faces'}, 'combine')
    if row.get('offset_edges') not in (None, '', 'sharp'):
        raise Unsupported('offset combine edges are not supported yet')
    if row.get('operation') not in ('join', 'cut', 'intersect'):
        raise Unsupported('this combine operation is not supported yet')
    target = ctx.body(row['target'])
    tools = [ctx.body(name) for name in row['tools']]
    if row.get('offset') is not None and ctx.number(row['offset'], 'mm') != 0:
        tools = grown(ctx, row, tools)
    features = ctx.root.features.combineFeatures
    spec = features.createInput(target, ctx.collection(tools))
    spec.operation = ctx.operation(row)
    # Grown copies are only there to cut with.
    grown_copies = any(tool.entityToken in ctx.helpers for tool in tools)
    spec.isKeepToolBodies = bool(row.get('keep_tools')) and not grown_copies
    return features.add(spec)


def step_construction_plane(ctx, row):
    only(row, COMMON_KEYS | {'plane'}, 'construction plane')
    ref = row['plane']
    frame = ctx.frame(ref)
    name = row.get('name') or 'Plane'
    if ref.get('type') == 'origin':
        made = ctx.offset_plane(ref['name'], '0 mm', 1, name)
    elif ref.get('type') == 'construction':
        raise Unsupported('a copy of a construction plane is not supported yet')
    else:
        key = json.dumps(ref, sort_keys=True)
        # This step is its own timeline feature, not a plane made earlier for a sketch.
        ctx.planes.pop(key, None)
        made = ctx.plane(ref, name)
        if made in (ctx.root.xYConstructionPlane, ctx.root.xZConstructionPlane,
                    ctx.root.yZConstructionPlane):
            normal = unit(cross(frame[1], frame[2]))
            plane_name = 'YZ' if abs(normal[0]) > 0.5 else 'XZ' if abs(normal[1]) > 0.5 else 'XY'
            made = ctx.offset_plane(plane_name, '0 mm', 1, name)
    if plane_differs(made, frame[0], unit(cross(frame[1], frame[2]))):
        raise Unsupported('the made plane differs from the saved one')
    ctx.frames[row['id']] = frame
    if is_loose(ctx, ref):
        ctx.loose_frames.add(row['id'])
    return made


def step_construction_axis(ctx, row):
    only(row, COMMON_KEYS | {'def', 'reverse'}, 'construction axis')
    made, origin, direction, loose = construction_axis(ctx, row['def'], row.get('name') or 'Axis')
    ctx.lines[row['id']] = (origin, scale(direction, -1) if row.get('reverse') else direction)
    if loose:
        ctx.loose_lines.add(row['id'])
    return made


HANDLERS['sketch'] = step_sketch
HANDLERS['extrude'] = step_extrude
HANDLERS['revolve'] = step_revolve
HANDLERS['box'] = step_box
HANDLERS['cylinder'] = step_cylinder
HANDLERS['sphere'] = step_sphere
HANDLERS['torus'] = step_torus
HANDLERS['cone'] = step_cone
HANDLERS['wedge'] = step_wedge
HANDLERS['combine'] = step_combine
HANDLERS['construction_plane'] = step_construction_plane
HANDLERS['construction_axis'] = step_construction_axis


# --- runner --------------------------------------------------------------------------------

def all_bodies(root):
    bodies = list(root.bRepBodies)
    for occurrence in root.allOccurrences:
        bodies.extend(occurrence.bRepBodies)
    return bodies


def measure(adsk_module, bodies):
    """What the solid bodies measure, in mm, or None without one."""
    accuracy = adsk_module.fusion.CalculationAccuracy.VeryHighCalculationAccuracy
    volume, area, low, high = 0.0, 0.0, None, None
    moment, count, faces = [0.0, 0.0, 0.0], 0, 0
    for body in bodies:
        if not body.isSolid:
            continue
        properties = body.getPhysicalProperties(accuracy)
        volume += properties.volume * 1000
        area += properties.area * 100
        center = scale(vector_list(properties.centerOfMass), 10)
        moment = add(moment, scale(center, properties.volume * 1000))
        count += 1
        faces += body.faces.count
        box = body.preciseBoundingBox
        a = scale(vector_list(box.minPoint), 10)
        b = scale(vector_list(box.maxPoint), 10)
        low = a if low is None else [min(p) for p in zip(low, a)]
        high = b if high is None else [max(p) for p in zip(high, b)]
    if low is None:
        return None
    return {'volume_mm3': volume, 'area_mm2': area, 'bbox_mm': [low, high],
            'center_mm': scale(moment, 1 / volume) if volume else None,
            'bodies': count, 'faces': faces}


NOTHING = {'volume_mm3': 0.0, 'area_mm2': 0.0, 'bbox_mm': None, 'center_mm': None,
           'bodies': 0, 'faces': 0}


def box_differs(one, two, tolerance):
    return one is None or two is None or any(
        abs(a - b) > tolerance for first, second in zip(one, two) for a, b in zip(first, second))


def differences(measured, expected, extra=None):
    """The names of the measures that differ beyond the tolerance. The face count is left to
    a note, because two programs can split the same surface differently."""
    measured = measured or NOTHING
    found = []
    for key, label in (('volume_mm3', 'volume'), ('area_mm2', 'area')):
        allowed = RELATIVE_TOLERANCE * max(abs(expected[key]), 1.0) + (extra or {}).get(label, 0)
        if abs(measured[key] - expected[key]) > allowed:
            found.append(label)
    if box_differs(measured['bbox_mm'], expected['bbox_mm'], BOX_TOLERANCE):
        found.append('box')
    center = expected.get('center_mm')
    if center is not None and (measured['center_mm'] is None or any(
            abs(a - b) > CENTER_TOLERANCE for a, b in zip(measured['center_mm'], center))):
        found.append('center of mass')
    if expected.get('bodies') is not None and measured['bodies'] != expected['bodies']:
        found.append('body count')
    return found


def step_differences(measured, expected, extra=None):
    """What differs right after a step, as text."""
    measured = measured or NOTHING
    found = []
    if measured['bodies'] != expected['bodies']:
        found.append('body count (%d, not %d)' % (measured['bodies'], expected['bodies']))
    volume = expected['volume_mm3']
    allowed = STEP_TOLERANCE['volume'] * max(abs(volume), 1.0) + (extra or {}).get('volume', 0)
    if abs(measured['volume_mm3'] - volume) > allowed:
        found.append('volume (%.9g mm3, not %.9g)' % (measured['volume_mm3'], volume))
    # Before the first solid, the original has no box to compare.
    if expected['bodies'] and measured['bodies'] and box_differs(
            measured['bbox_mm'], expected['bbox_mm'], STEP_TOLERANCE['box']):
        found.append('box')
    return found


def on_splines(ctx, edge):
    """For each drawn spline the edge runs along, moved along its sketch's normal: which spline,
    how far it was moved, and which of its points the edge goes through."""
    at = scale(vector_list(edge.pointOnEdge), 10)
    for number, (origin, normal, samples) in enumerate(ctx.splines):
        height = dot(sub(at, origin), normal)
        found = set()
        for index, sample in enumerate(samples):
            place = add(sample, scale(normal, height))
            ok, parameter = edge.evaluator.getParameterAtPoint(ctx.point(place))
            if not ok:
                continue
            ok, held = edge.evaluator.getPointAtParameter(parameter)
            if ok and math.dist(scale(vector_list(held), 10), place) <= CURVE_GAP:
                found.add(index)
        if found:
            yield (number, round(height, 4)), found


def holds_splines(ctx, body):
    """True when every free-form edge of the body lies on a drawn spline, those edges cover each
    spline they lie on, and every free-form face spans two places of one spline. None for a body
    with nothing free-form, and False otherwise, also when Fusion does not answer."""
    def free(edges):
        return [e for e in edges if e.geometry.objectType.split('::')[-1] not in PLAIN_EDGES]

    try:
        edges = free(body.edges)
        walls = [face for face in body.faces if surface_of(ctx, face)[0] is None]
        if not edges and not walls:
            return None
        covered = {}
        for edge in edges:
            claims = list(on_splines(ctx, edge))
            if not claims:
                return False
            for place, found in claims:
                covered.setdefault(place, set()).update(found)
        if not edges or any(len(found) < len(ctx.splines[number][2])
                            for (number, _), found in covered.items()):
            return False
        for face in walls:
            places = [place for edge in free(face.edges) for place, _ in on_splines(ctx, edge)]
            if not any(len({h for n, h in places if n == number}) > 1 for number, _ in places):
                return False
        return True
    except (RuntimeError, AttributeError):
        return False


def allow_splines(ctx, bodies, measured, expected, compare):
    """What `compare` finds different. A volume or area just past the limit is let through, with
    a note, only where nothing else differs and Fusion's edges lie on the splines we drew."""
    found = compare(measured, expected)
    if not ctx.splines or not found or any(
            not item.startswith(('volume', 'area')) for item in found):
        return found
    along = []
    for body in bodies:
        if not body.isSolid:
            continue
        held = holds_splines(ctx, body)
        if held is False:
            return found
        if held:
            along.append(body)
    if not along:
        return found
    size = measure(ctx.adsk, along)
    more = SPLINE_TOLERANCE - RELATIVE_TOLERANCE
    if compare(measured, expected, {'volume': more * size['volume_mm3'],
                                    'area': more * size['area_mm2']}):
        return found
    if SPLINE_NOTE not in ctx.notes:
        ctx.notes.append(SPLINE_NOTE)
    return []


def remove_after(design, count):
    """Delete the timeline items added after `count`, newest first; False when some stay.
    Measured on 2707.1.38: an extrude, its sketch, and its plane go this way, and the timeline
    is back where it was."""
    timeline = design.timeline
    while timeline.count > count:
        before = timeline.count
        try:
            timeline.item(before - 1).entity.deleteMe()
        except (RuntimeError, AttributeError):
            return False
        if timeline.count >= before:
            return False
    return True


def import_step(ctx, text):
    """Import STEP text into the design and return the bodies it added."""
    before = {body.entityToken for body in all_bodies(ctx.root)}
    handle, path = tempfile.mkstemp(suffix='.step')
    try:
        with os.fdopen(handle, 'w', encoding='utf-8', newline='\n') as stream:
            stream.write(text)
        manager = ctx.app.importManager
        # Into a component, the bodies land one occurrence below it (measured on 2707.1.38).
        if not manager.importToTarget(manager.createSTEPImportOptions(path), ctx.root):
            raise RuntimeError('Fusion did not import the finished shape')
    finally:
        os.unlink(path)
    added = [body for body in all_bodies(ctx.root) if body.entityToken not in before]
    if not added:
        raise RuntimeError('the import added no body')
    return added


def import_mark(ctx):
    """What the design holds, to take a later import out again."""
    return (ctx.design.timeline.count, list(ctx.root.occurrences),
            {body.entityToken for body in all_bodies(ctx.root)})


def remove_import(ctx, mark):
    """Take out what was imported after `mark`; False when some of it stays. The timeline item
    of an import into a component names no entity (measured on 2707.1.38), so the occurrences
    it added are deleted."""
    count, occurrences, bodies = mark
    remove_after(ctx.design, count)
    for occurrence in [one for one in ctx.root.occurrences if one not in occurrences]:
        try:
            occurrence.deleteMe()
        except (RuntimeError, AttributeError):
            pass
    return all(body.entityToken in bodies for body in all_bodies(ctx.root)) \
        and all(one in occurrences for one in ctx.root.occurrences)


def step_name(row):
    return row.get('name') or row.get('type', 'step')


def rebuild(ctx, data, checks):
    """Build the rows in order. Returns the names built and why it stopped, if it did.
    `checks` holds, by row id, what the design measured right after a step."""
    built = []
    if len(data['rows']) > MAX_ROWS:
        return built, {'step': data['name'], 'why': 'the history exceeds the script\'s size limit'}
    stop = data.get('stop')
    for index, row in enumerate(data['rows']):
        if stop and stop.get('row') == index:
            return built, stop
        if row.get('suppressed'):
            ctx.suppressed.update((row.get('id'), row.get('name')))
            continue
        name = step_name(row)
        count = ctx.design.timeline.count
        ctx.names_bound = False
        ctx.expected = {}
        ctx.stated = checks.get(row['id'])
        try:
            ctx.rows[row['id']] = row
            handler = HANDLERS.get(row.get('type'))
            if handler is None:
                raise Unsupported('%s steps are not supported yet' % row.get('type'))
            before = ctx.body_tokens()
            parameters = ctx.parameter_count()
            ctx.finish(row, handler(ctx, row), before)
            ctx.verify_parameters(parameters)
            if row['id'] in checks:
                bodies = all_bodies(ctx.root)
                found = allow_splines(ctx, bodies, measure(ctx.adsk, bodies), checks[row['id']],
                                      step_differences)
                if found:
                    raise Unsupported('the result differs from the original in %s'
                                      % ', '.join(found))
        except Exception as error:
            reason = str(error) if isinstance(error, Unsupported) else \
                '%s: %s' % (type(error).__name__, error)
            stopped = {'step': name, 'why': reason}
            if not remove_after(ctx.design, count):
                stopped['leftovers'] = True
                ctx.notes.append('parts of the step "%s" could not be removed' % name)
            return built, stopped
        built.append(name)
    return built, stop


def step_outcomes(data, built, stopped):
    """Every step once, in order, with whether it was rebuilt, failed, or never ran."""
    steps = []
    for row in data['rows']:
        # A suppressed step is not one of the design's steps to rebuild.
        if row.get('suppressed'):
            continue
        outcome, reason = 'not_run', None
        if len(steps) < len(built):
            outcome = 'rebuilt'
        elif len(steps) == len(built) and stopped:
            outcome, reason = 'failed', stopped['why']
        steps.append({'id': row.get('id'), 'name': step_name(row), 'outcome': outcome,
                      'reason': reason})
    return steps


def report(data, built, stopped, finished_shape, measured):
    """A result file's required fields. `measured` is what Fusion measured, never a value
    compared with."""
    result = {'schema': 'dutchman.rebuild-result/1', 'target': 'fusion', 'design': data['name'],
              'script_id': globals().get('DUTCHMAN_SCRIPT_ID'),
              'steps': step_outcomes(data, built, stopped), 'finished_shape': finished_shape}
    result.update(measured or NOTHING)
    return result


def bring_in(ctx, step):
    """Import the finished shape in place of what was built. Returns its bodies and None, or
    None and why it could not be imported."""
    rebuilt = all_bodies(ctx.root)
    mark = import_mark(ctx)
    try:
        imported = import_step(ctx, step)
    except Exception as error:
        ctx.notes.append('the finished shape was not imported: %s' % error)
        if not remove_import(ctx, mark):
            ctx.notes.append('parts of the failed import could not be removed')
        return None, str(error)
    # The rebuilt history stays, hidden, so the person can look for the step that went wrong.
    for body in rebuilt:
        body.isLightBulbOn = False
    return imported, None


def unchecked_note(data, built, checks):
    """Which rebuilt steps had no measures of their own, or None."""
    rows = [row for row in data['rows'] if not row.get('suppressed')][:len(built)]
    names = [step_name(row) for row in rows if row.get('id') not in checks]
    if not names:
        return None
    listed = ', '.join('"%s"' % name for name in names[:5])
    if len(names) > 5:
        listed += ', and %d more' % (len(names) - 5)
    return '%d %s not checked one by one: %s' % (
        len(names), 'step was' if len(names) == 1 else 'steps were', listed)


def finish_run(ctx, data, step, expected):
    checks = {entry['id']: entry for entry in (expected or {}).get('steps') or []}
    built, stopped = rebuild(ctx, data, checks)
    note = unchecked_note(data, built, checks)
    if note:
        ctx.notes.insert(0, note)
    imported, import_failed, differs = None, None, None
    leftovers = bool(stopped and stopped.get('leftovers'))
    if stopped:
        if step is not None:
            imported, import_failed = bring_in(ctx, step)
        bodies = imported if imported is not None else all_bodies(ctx.root)
        measured = measure(ctx.adsk, bodies)
        if expected is not None and imported is not None:
            differs = allow_splines(ctx, bodies, measured, expected, differences)
    else:
        measured = measure(ctx.adsk, all_bodies(ctx.root))
        if expected is None and step is not None:
            # Without stated measures, the finished shape itself says what to expect.
            mark = import_mark(ctx)
            try:
                expected = measure(ctx.adsk, import_step(ctx, step))
            except Exception as error:
                import_failed = str(error)
                ctx.notes.append('the finished shape was not imported: %s' % error)
            if not remove_import(ctx, mark):
                leftovers = True
                ctx.notes.append('the finished shape imported to compare could not be removed')
        if expected is not None:
            differs = allow_splines(ctx, all_bodies(ctx.root), measured, expected, differences)
        # A step without measures of its own can build the wrong shape and not stop.
        if differs and step is not None:
            imported, import_failed = bring_in(ctx, step)
    faces = (measured or NOTHING)['faces']
    if differs is not None and expected.get('faces') is not None and faces != expected['faces']:
        ctx.notes.append('the face count is %d, and the original has %d'
                         % (faces, expected['faces']))
    shape_differs = []
    if imported is not None and not stopped:
        measured = measure(ctx.adsk, imported)
        shape_differs = allow_splines(ctx, imported, measured, expected, differences)
    if stopped:
        ctx.notes.insert(0, 'stopped at "%s": %s' % (stopped['step'], stopped['why']))
    elif differs:
        ctx.notes.insert(0, 'the rebuilt part differed from the original in: %s'
                         % ', '.join(differs))
    result = report(data, built, stopped, imported is not None, measured)
    result.update({
        'built': built, 'stopped': stopped, 'leftovers': leftovers,
        'dropped_constraints': ctx.dropped, 'kept_as_numbers': ctx.kept,
        'notes': ctx.notes[:200], 'differs': differs, 'shape_differs': shape_differs,
        'import_failed': import_failed,
        'ok': differs == [] and not stopped and not leftovers})
    return result


def message(result):
    lines = ['%s: %d steps rebuilt.' % (result['design'], len(result['built']))]
    stopped, differs = result['stopped'], result['differs']
    replaced = result['finished_shape']
    if stopped:
        lines.append('Stopped at "%s": %s.' % (stopped['step'], stopped['why']))
    elif differs:
        lines.append('The rebuilt part DIFFERS from the original in: %s.' % ', '.join(differs))
    if replaced:
        lines.append('The finished shape was imported in its place; the rebuilt bodies are hidden.')
    elif stopped or differs:
        if result['import_failed']:
            lines.append('The finished shape could not be brought in: %s.' % result['import_failed'])
        else:
            lines.append('There is no finished shape to bring in.')
        lines.append('The part differs from the original. Do not use it as is.')
    elif result['import_failed']:
        lines.append('The finished shape could not be brought in: %s.' % result['import_failed'])
    if result['leftovers']:
        lines.append('Some parts that should have been removed are still in the design.')
    if result['kept_as_numbers']:
        lines.append('%d expressions were kept as numbers.' % result['kept_as_numbers'])
    if SPLINE_NOTE in result['notes']:
        lines.append(SPLINE_NOTE + '.')
    if result['dropped_constraints']:
        lines.append('%d sketch constraints or dimensions were left out.'
                     % result['dropped_constraints'])
    if result['bbox_mm'] is not None:
        lines.append('Volume %.6g mm3, area %.6g mm2, %d solid bodies.'
                     % (result['volume_mm3'], result['area_mm2'], result['bodies']))
        lines.append('Box %s mm.' % ' to '.join(
            '(%s)' % ', '.join('%.6g' % v for v in corner) for corner in result['bbox_mm']))
    # Which measures the shape now in the design misses, when it is the imported one.
    missed = result['shape_differs'] or (differs if stopped and replaced else [])
    if missed:
        lines.append('The imported shape also DIFFERS from the original in: %s. Do not use it '
                     'as is.' % ', '.join(missed))
    elif differs is None:
        lines.append('There is nothing to compare the measures with.')
    elif not differs:
        lines.append('Volume, area, box, center of mass, and body count match.')
    return '\n'.join(lines)


def result_path(context):
    if isinstance(context, dict) and context.get('result_path'):
        return context['result_path']
    return os.environ.get('DUTCHMAN_FUSION_RESULT')


def write_result(context, result):
    path = result_path(context)
    if path:
        with open(path, 'w', encoding='utf-8') as stream:
            json.dump(result, stream, indent=1)


def run_rebuild(context, data, step, expected):
    app = adsk.core.Application.get()
    ui = app.userInterface
    try:
        app.documents.add(adsk.core.DocumentTypes.FusionDesignDocumentType)
        design = adsk.fusion.Design.cast(app.activeProduct)
        design.designType = adsk.fusion.DesignTypes.ParametricDesignType
        design.unitsManager.distanceDisplayUnits = adsk.fusion.DistanceUnits.MillimeterDistanceUnits
        ctx = Ctx(adsk, app, design, design.rootComponent)
        ctx.create_parameters(data.get('parameters') or [])
        result = finish_run(ctx, data, step, expected)
        if isinstance(context, dict) and context.get('design'):
            result['design'] = context['design']
        write_result(context, result)
        # An unattended run has a result file and no one to close a message.
        if not result_path(context):
            ui.messageBox(message(result))
    except Exception:
        text = traceback.format_exc()
        result = report(data, [], None, False, None)
        if isinstance(context, dict) and context.get('design'):
            result['design'] = context['design']
        result.update({'ok': False, 'error': text})
        write_result(context, result)
        if not result_path(context):
            ui.messageBox('The rebuild did not finish:\n' + text)
