function(context is Context, queries is map)
{
    // Only sketch planes are consumed offline. Do not enumerate all topology or
    // build unused geometry records: patterned studios can contain many entities.
    var sketchPlanes = {};
    for (var featureId in __FEATURE_IDS__)
    {
        var plane = try silent(evOwnerSketchPlane(context, { "entity" : qCreatedBy(makeId(featureId)) }));
        if (plane != undefined)
            sketchPlanes[featureId] = plane;
    }
    return { "schemaVersion" : 1, "entityIds" : [], "sketchPlanes" : sketchPlanes };
}
