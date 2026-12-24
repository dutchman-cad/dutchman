

DESIGN = json.loads("{\"name\":\"Pad\",\"parameters\":[{\"expression\":\"2 mm\",\"model\":false,\"name\":\"R\",\"unit\":\"mm\",\"value\":2.00000000000000000e0},{\"expression\":\"R * 2.5\",\"model\":true,\"name\":\"H\",\"unit\":\"mm\",\"value\":null}],\"rows\":[{\"id\":1,\"name\":\"Profile\",\"plane\":{\"name\":\"XY\",\"type\":\"origin\"},\"sketch\":{\"constraints\":[{\"c\":0,\"id\":\"k1\",\"param\":\"R\",\"type\":\"radius\",\"value\":2}],\"curves\":[{\"c\":0,\"id\":\"c1\",\"r\":2,\"type\":\"circle\"}],\"points\":[{\"id\":\"p1\",\"pos\":[0,0]}]},\"type\":\"sketch\"},{\"extent\":{\"direction\":\"positive\",\"distance\":\"H\"},\"id\":2,\"name\":\"Solid\",\"operation\":\"new_body\",\"profiles\":{\"type\":\"all\"},\"sketch\":1,\"type\":\"extrude\"}],\"stop\":null}")
FINISHED_STEP = "ISO-10303-21;\nEND-ISO-10303-21;\n"
EXPECTED = json.loads("{\"area_mm2\":8.80000000000000000e1,\"bbox_mm\":[[-2.00000000000000000e0,-2.00000000000000000e0,0.00000000000000000e0],[2.00000000000000000e0,2.00000000000000000e0,5.00000000000000000e0]],\"bodies\":1,\"center_mm\":[0.00000000000000000e0,0.00000000000000000e0,2.50000000000000000e0],\"faces\":3,\"steps\":[{\"bbox_mm\":[[-2.00000000000000000e0,-2.00000000000000000e0,0.00000000000000000e0],[2.00000000000000000e0,2.00000000000000000e0,5.00000000000000000e0]],\"bodies\":1,\"center_mm\":[0.00000000000000000e0,0.00000000000000000e0,2.50000000000000000e0],\"id\":2,\"name\":\"Solid\",\"volume_mm3\":2.00000000000000000e1}],\"volume_mm3\":2.00000000000000000e1}")


def run(context):
    run_rebuild(context, DESIGN, FINISHED_STEP, EXPECTED)
