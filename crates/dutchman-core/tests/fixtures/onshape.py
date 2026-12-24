#!/usr/bin/env python3
"""Synthetic bundle v1 fixtures, built from the public OpenAPI response shapes.

No Onshape account, API requests, vendor files or private designs are used. STEP
references are built from the same elementary geometry with solidcraft-cli.
Run: python3 onshape.py [--cli /path/to/solidcraft-cli]
"""
import argparse
import json
import math
from pathlib import Path
import subprocess
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parent
PREFIX = "partstudios/studio"


def param(key, kind, **values):
    return {"btType": kind, "parameterId": key, **values}


def enum(key, value):
    return param(key, "BTMParameterEnum-145", value=value)


def quantity(key, expression):
    return param(key, "BTMParameterQuantity-147", expression=expression)


def query(key, **values):
    return param(key, "BTMParameterQueryList-148", queries=[values])


def sketch_query(key, sketch):
    return query(key, btType="BTMIndividualSketchRegionQuery-140", featureId=sketch)


def feature(kind, fid, parameters, **values):
    return {"btType": "BTMFeature-134", "featureType": kind, "featureId": fid,
            "name": fid, "parameters": parameters, **values}


def rectangle(fid, x0=0, y0=0, x1=.02, y1=.01):
    corners = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
    entities = []
    for i, (a, b) in enumerate(zip(corners, corners[1:] + corners[:1])):
        # Parametric line is origin + t*direction, t in metres.
        dx, dy = b[0] - a[0], b[1] - a[1]
        length = (dx*dx + dy*dy)**.5
        entities.append({"btType": "BTMSketchCurveSegment-155", "entityId": f"line{i}",
                         "startPointId": f"line{i}.start", "endPointId": f"line{i}.end",
                         "startParam": 0, "endParam": length,
                         "geometry": {"btType": "BTCurveGeometryLine-117", "pntX": a[0], "pntY": a[1],
                                      "dirX": dx/length, "dirY": dy/length}})
    return feature("newSketch", fid, [query("sketchPlane", btType="BTMIndividualCreatedByQuery-137", featureId="Top")],
                   btType="BTMSketch-151", entities=entities, constraints=[
                       {"btType": "BTMSketchConstraint-2", "entityId": "horizontal", "constraintType": "HORIZONTAL",
                        "parameters": [param("localFirst", "BTMParameterString-149", value="line0")]},
                       {"btType": "BTMSketchConstraint-2", "entityId": "length", "constraintType": "LENGTH",
                        "parameters": [param("localFirst", "BTMParameterString-149", value="line0"), quantity("length", f"{(x1-x0)*1000} mm")]},
                   ])


def extrude(negative=False):
    parameters = [enum("bodyType", "SOLID"), enum("operationType", "NEW"), sketch_query("entities", "Base sketch"),
                  enum("endBound", "BLIND"), quantity("depth", "2 mm")]
    if negative:
        parameters.append(param("oppositeDirection", "BTMParameterBoolean-144", value=True))
    return feature("extrude", "Plate", parameters)


def vec(x, y, z):
    return {"x": x, "y": y, "z": z}


def edge(eid, a, b):
    direction = [q-p for p, q in zip(a, b)]
    length = sum(v*v for v in direction)**.5
    direction = [v/length for v in direction]
    return {"btType": "BTExportModelEdge-1782", "id": eid, "vertices": [],
            "curve": {"btType": "BTLineDescription-1559", "type": "LINE", "origin": vec(*a), "direction": vec(*direction)},
            "geometry": {"btType": "BTExportModelEdgeGeometry-1125", "startPoint": vec(*a), "endPoint": vec(*b),
                         "midPoint": vec(*[(p+q)/2 for p, q in zip(a, b)]), "startVector": vec(*direction),
                         "endVector": vec(*direction), "length": length}}


def bodydetails(edges):
    return {"btType": "BTExportModelBodiesResponse-734", "microversionId": {"theId": "synthetic-microversion"},
            "bodies": [{"btType": "BTExportModelBody-1272", "id": "body", "type": "SOLID", "edges": edges, "faces": [], "vertices": []}]}


def command(command_id, **params):
    return {"command": command_id, "params": params}


def plate_commands(negative=False):
    return [command("sketch.create", plane="XY", name="Base sketch"),
            command("sketch.line", points=[[0, 0], [20, 0], [20, 10], [0, 10]], closed=True),
            command("sketch.finish"), command("solid.extrude", distance="2 mm", direction="negative" if negative else "positive", operation="new", name="Plate")]


def write_bundle(cli, name, features, commands, details=None, default_features=None):
    details = details or {}
    with tempfile.TemporaryDirectory(prefix="onshape-fixture-") as folder:
        script = Path(folder) / "commands.json"
        step = Path(folder) / "export.step"
        script.write_text(json.dumps(commands))
        subprocess.run([cli, "run", str(script), "--out", str(step), "--quiet"], check=True)
        manifest = {"schema": "dutchman.onshape-bundle/1", "fetched_at": "2026-11-11T00:00:00Z", "fetcher": "synthetic fixture generator",
                    "api_version": "v1", "document": {"id": "synthetic-document", "name": name, "workspace_or_version": "w", "wvid": "synthetic-workspace", "microversion": "synthetic-microversion"},
                    "elements": [{"id": "studio", "name": name, "type": "PARTSTUDIO", "files": {"features": f"{PREFIX}/features.json", "step": f"{PREFIX}/export.step", "bodydetails": f"{PREFIX}/bodydetails/index.json"}}], "calls": 0}
        members = {"manifest.json": manifest, f"{PREFIX}/features.json": {"btType": "BTFeatureListResponse-2457", "features": features, "defaultFeatures": default_features or [], "sourceMicroversion": "synthetic-microversion"},
                   f"{PREFIX}/bodydetails/index.json": sorted(details)}
        members.update({f"{PREFIX}/bodydetails/{i}.json": response for i, response in details.items()})
        with zipfile.ZipFile(ROOT / f"{name}.onshape-bundle", "w", zipfile.ZIP_DEFLATED) as bundle:
            for path, value in members.items():
                info = zipfile.ZipInfo(path, (2026, 11, 11, 0, 0, 0))
                info.compress_type = zipfile.ZIP_DEFLATED
                bundle.writestr(info, json.dumps(value, sort_keys=True))
            info = zipfile.ZipInfo(f"{PREFIX}/export.step", (2026, 11, 11, 0, 0, 0))
            info.compress_type = zipfile.ZIP_DEFLATED
            bundle.writestr(info, step.read_bytes())


def compact(value):
    """Onshape's literal qCompressed value stream, without its dictionary or references."""
    if isinstance(value, str):
        return f"S{len(value):x}${value}"
    if isinstance(value, list):
        return f"A{len(value):x}" + "".join(compact(v) for v in value)
    return f"M{len(value):x}" + "".join(compact(k) + compact(v) for k, v in value.items())


def sketch_point_query(key, sketch, point):
    literal = "%" + compact({"entityType": "VERTEX", "historyType": "CREATION", "operationId": [f"{sketch}.wireOp"],
                             "queryType": "SKETCH_ENTITY", "sketchEntityId": point})
    return query(key, btType="BTMIndividualQuery-138", queryString=f"query=qCompressed(1.0,{json.dumps(literal)},id);")


def hole_forms(cli):
    """Counterbored, countersunk and tapped blind holes in a 10 mm plate, each at its own sketch point."""
    plate = feature("extrude", "Plate", [enum("bodyType", "SOLID"), enum("operationType", "NEW"), sketch_query("entities", "Base sketch"),
                                         enum("endBound", "BLIND"), quantity("depth", "10 mm"), param("oppositeDirection", "BTMParameterBoolean-144", value=True)])
    points = feature("newSketch", "Hole locations", [query("sketchPlane", btType="BTMIndividualCreatedByQuery-137", featureId="Top")],
                     btType="BTMSketch-151", entities=[{"btType": "BTMSketchPoint-158", "entityId": f"p{i}", "x": x, "y": .005}
                                                       for i, x in enumerate([.005, .015, .025])], constraints=[])

    def hole(fid, point, *parameters):
        return feature("hole", fid, [sketch_point_query("locations", "Hole locations", point), *parameters])

    counterbore = hole("Counterbore", "p0", enum("style", "C_BORE"), enum("endStyle", "THROUGH"), quantity("holeDiameter", "3 mm"),
                       quantity("cBoreDiameter", "6 mm"), quantity("cBoreDepth", "2 mm"))
    countersink = hole("Countersink", "p1", enum("style", "C_SINK"), enum("endStyle", "THROUGH"), quantity("holeDiameter", "3 mm"),
                       quantity("cSinkDiameter", "6 mm"), quantity("cSinkAngle", "90 deg"))
    # Explicit drill and thread facts; omitted conventions are deliberately not assumed.
    tapped = hole("Tapped", "p2", enum("style", "SIMPLE"), enum("endStyle", "BLIND"), quantity("holeDiameter", "3.3 mm"),
                  quantity("tapDrillDiameter", "3.3 mm"), quantity("majorDiameter", "4 mm"), quantity("holeDepth", "6 mm"),
                  param("isTappedThrough", "BTMParameterBoolean-144", value=False), quantity("tappedDepth", "5 mm"), quantity("tipAngle", "118 deg"),
                  param("depthToTip", "BTMParameterBoolean-144", value=False),
                  param("standardTappedOrClearance", "BTMParameterLookupTablePath-1419",
                        value={"standard": "ISO", "size": "M4", "pitch": "0.7 mm", "type": "Tapped", "engagement": "75%", "hand": "right", "modeled": False, "cosmetic": True}))
    write_bundle(cli, "onshape-hole-forms", [rectangle("Base sketch", 0, 0, .03, .01), plate, points, counterbore, countersink, tapped],
                 [command("sketch.create", plane="XY", name="Base sketch"),
                  command("sketch.line", points=[[0, 0], [30, 0], [30, 10], [0, 10]], closed=True),
                  command("sketch.finish"), command("solid.extrude", distance="10 mm", direction="negative", operation="new", name="Plate"),
                  command("solid.hole", position=[5, 5, 0], diameter="3 mm", type="counterbore", cb_diameter="6 mm", cb_depth="2 mm", name="Counterbore"),
                  command("solid.hole", position=[15, 5, 0], diameter="3 mm", type="countersink", cs_diameter="6 mm", cs_angle="90", name="Countersink"),
                  command("solid.hole", position=[25, 5, 0], diameter="3.3 mm", depth="6 mm", type="drilled", tip_angle="118", name="Tapped")])


def chain(fid, pieces, axis):
    """A closed profile in mm, by piece name: a line's two ends, or an arc's center, radius,
    and start and end angle in degrees (clockwise when the end is less)."""
    entities = []
    for name, piece in pieces:
        if len(piece) == 2:
            (x, y), (u, v) = piece
            length = math.hypot(u-x, v-y)
            geometry = {"btType": "BTCurveGeometryLine-117", "pntX": x/1000, "pntY": y/1000,
                        "dirX": (u-x)/length, "dirY": (v-y)/length}
            start, end = 0, length/1000
        else:
            (x, y), radius, start, end = piece
            clockwise = end < start
            start, end = (math.radians(-a if clockwise else a) for a in (start, end))
            geometry = {"btType": "BTCurveGeometryCircle-115", "radius": radius/1000, "xCenter": x/1000,
                        "yCenter": y/1000, "xDir": 1.0, "yDir": 0.0, "clockwise": clockwise}
        entities.append({"btType": "BTMSketchCurveSegment-155", "entityId": name, "startPointId": f"{name}.start",
                         "endPointId": f"{name}.end", "startParam": start, "endParam": end, "geometry": geometry,
                         **({"isConstruction": True} if name == axis else {})})
    return feature("newSketch", fid, [query("sketchPlane", btType="BTMIndividualCreatedByQuery-137", featureId="Top")],
                   btType="BTMSketch-151", entities=entities, constraints=[])


def grooves(cli):
    """A disk of radius 30 and height 20 mm about Y, turned in one step, with round grooves of
    radius 1 mm at heights 4 and 16 and 1 mm deep V grooves at heights 8 and 12. Its STEP is made
    another way: a cylinder with each groove cut out of it."""
    pieces, y = [("bottom", ((0, 0), (30, 0)))], 0
    for at, kind in ((4, "round"), (8, "vee"), (12, "vee"), (16, "round")):
        pieces.append((f"wall-{at}", ((30, y), (30, at-1))))
        if kind == "round":
            pieces.append((f"round-{at}", ((30, at), 1, 270, 90)))
        else:
            pieces += [(f"vee-{at}", ((30, at-1), (29, at))), (f"vee-{at}-back", ((29, at), (30, at+1)))]
        y = at+1
    pieces += [("wall-20", ((30, y), (30, 20))), ("top", ((30, 20), (0, 20))), ("middle", ((0, 20), (0, 0))),
               ("axis-line", ((0, 0), (0, 15)))]
    axis = ("query=qCompressed(1.0,\"%M5Sa$entityTypeS4$EDGESb$historyTypeS8$CREATION"
            "Sb$operationIdA1Se$Profile.wireOpS9$queryTypeSd$SKETCH_ENTITYSe$sketchEntityIdS9$axis-line\",id);")
    turn = feature("revolve", "Turn", [enum("bodyType", "SOLID"), enum("operationType", "NEW"), sketch_query("entities", "Profile"),
                                       query("axis", btType="BTMIndividualQuery-138", queryString=axis), enum("revolveType", "FULL")])
    up = [0, 1, 0]
    commands = [command("solid.cylinder", radius=30, height=20, base=[0, 0, 0], axis=up, body_name="Disk")]
    for at in (4, 16):
        commands += [command("sketch.create", plane="XY", name=f"Round {at}"), command("sketch.circle.center", center=[30, at], radius=1),
                     command("sketch.finish"), command("solid.revolve", axis="Y", angle="360 deg", operation="cut", name=f"Groove {at}")]
    for at in (8, 12):
        commands += [command("sketch.create", plane="XY", name=f"Vee {at}"),
                     command("sketch.line", points=[[30, at-1], [29, at], [30, at+1], [31, at+1], [31, at-1]], closed=True),
                     command("sketch.finish"), command("solid.revolve", axis="Y", angle="360 deg", operation="cut", name=f"Groove {at}")]
    write_bundle(cli, "onshape-grooves", [chain("Profile", pieces, "axis-line"), turn], commands)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--cli", default="solidcraft-cli")
    parser.add_argument("--only", help="regenerate one bundle, such as onshape-hole-forms")
    args = parser.parse_args()
    if args.only == "onshape-hole-forms":
        hole_forms(args.cli)
        return
    if args.only == "onshape-grooves":
        grooves(args.cli)
        return
    fillet = feature("fillet", "Corner round", [query("entities", btType="BTMIndividualQuery-138", deterministicIds=["upright"]), quantity("radius", "1 mm"), enum("crossSection", "CIRCULAR")])
    write_bundle(args.cli, "onshape-plate-fillet", [rectangle("Base sketch"), extrude(), fillet],
                 plate_commands() + [command("solid.fillet", edges=[[0, 0, 1]], radius="1 mm", tangent_chain=False, name="Corner round")],
                 {2: bodydetails([edge("upright", [0, 0, 0], [0, 0, .002])])})
    revolve = feature("revolve", "Ring", [enum("bodyType", "SOLID"), enum("operationType", "NEW"), sketch_query("entities", "Ring sketch"),
                                         query("axis", btType="BTMIndividualQuery-138", deterministicIds=["axis"]), enum("revolveType", "FULL")])
    write_bundle(args.cli, "onshape-revolve", [rectangle("Ring sketch", .005, 0, .01, .01), revolve],
                 [command("sketch.create", plane="XY", name="Ring sketch"), command("sketch.line", points=[[5, 0], [10, 0], [10, 10], [5, 10]], closed=True),
                  command("sketch.finish"), command("solid.revolve", axis="Y", angle="360 deg", operation="new", name="Ring")],
                 {1: bodydetails([edge("axis", [0, 0, 0], [0, .01, 0])])})
    points = feature("newSketch", "Hole locations", [query("sketchPlane", btType="BTMIndividualCreatedByQuery-137", featureId="Top")],
                     btType="BTMSketch-151", entities=[{"btType": "BTMSketchPoint-158", "entityId": "point", "x": .005, "y": .005}], constraints=[])
    hole = feature("hole", "Bore", [query("entities", btType="BTMIndividualSketchUniqueVerticesQuery-1472", featureId="Hole locations"), enum("style", "SIMPLE"), enum("endStyle", "THROUGH"), quantity("holeDiameter", "2 mm")])
    write_bundle(args.cli, "onshape-hole", [rectangle("Base sketch"), extrude(True), points, hole],
                 plate_commands(True) + [command("solid.hole", position=[5, 5, 0], diameter="2 mm", type="simple", name="Bore")])
    hole_forms(args.cli)
    grooves(args.cli)
    write_bundle(args.cli, "onshape-unsupported", [rectangle("Base sketch"), extrude(), feature("fixtureCustom", "Custom feature", [], namespace="synthetic")], plate_commands())


if __name__ == "__main__":
    main()
