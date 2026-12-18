# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

function Get-ChildRole {
    param([string]$ParentRole, [string]$Key, [string]$NodeType)
    if ($ParentRole -cin 'SchemaMap', 'SchemaArray') { return 'Schema' }
    if ($ParentRole -cne 'Schema') { return 'Data' }
    if ($Key -cin 'properties', 'patternProperties', '$defs', 'definitions', 'dependentSchemas', 'dependencies') {
        return 'SchemaMap'
    }
    if ($Key -cin 'oneOf', 'allOf', 'anyOf', 'prefixItems' -or ($Key -ceq 'items' -and $NodeType -eq 'Sequence')) {
        return 'SchemaArray'
    }
    if ($Key -cin 'not', 'if', 'then', 'else', 'items', 'additionalItems', 'contains', 'propertyNames',
        'additionalProperties', 'unevaluatedProperties', 'unevaluatedItems', 'contentSchema') { return 'Schema' }
    return 'Data'
}
