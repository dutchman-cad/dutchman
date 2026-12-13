function(context is Context, queries is map)
{
    var entities = [];
    var entityIds = [];
    for (var type in [EntityType.BODY, EntityType.FACE, EntityType.EDGE, EntityType.VERTEX])
    {
        for (var entity in evaluateQuery(context, qEverything(type)))
        {
            var ids = transientQueriesToStrings(context, [entity]);
            entityIds = concatenateArrays([entityIds, ids]);
            var record = { "ids" : ids, "entityType" : type };
            record.box = try silent(evBox3d(context, { "topology" : entity }));
            if (type == EntityType.FACE)
                record.plane = try silent(evPlane(context, { "face" : entity }));
            if (type == EntityType.VERTEX)
                record.point = try silent(evVertexPoint(context, { "vertex" : entity }));
            if (type == EntityType.BODY)
                record.name = try silent(getProperty(context, { "entity" : entity, "propertyType" : PropertyType.NAME }));
            if (type == EntityType.FACE)
                record.surface = try silent(evSurfaceDefinition(context, { "face" : entity }));
            if (type == EntityType.EDGE)
                record.curve = try silent(evCurveDefinition(context, { "edge" : entity }));
            entities = append(entities, record);
        }
    }
    var created = {};
    var sketchPlanes = {};
    for (var featureId in __FEATURE_IDS__)
    {
        var query = qCreatedBy(makeId(featureId));
        created[featureId] = transientQueriesToStrings(context, evaluateQuery(context, query));
        sketchPlanes[featureId] = try silent(evOwnerSketchPlane(context, { "entity" : query }));
    }
    return { "schemaVersion" : 1, "entityIds" : entityIds,
        "entities" : entities, "featureCreations" : created,
        "variables" : getAllVariables(context), "sketchPlanes" : sketchPlanes };
}
