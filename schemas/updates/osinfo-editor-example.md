# Copying the `OSInfo` example from DSC v3.1 schemas

If you need to copy the `OSInfo` instance schema, use `examples[1].embedded` from the canonical
schema for your version. For example, the [v3.1.3 canonical schema][01] contains the complete
object, including its local `definitions`. Use it as the value of `schema.embedded` in your resource
manifest.

In v3.1.1, v3.1.2, v3.1.3, and the v3.1 alias, two VS Code bundles contain a faulty copy of that
example: the [resource manifest][02] and the [resource list result][03]. The publisher rewrote the
`$ref` values for `bitness` and `family` as paths into the surrounding bundle. Those paths do not
resolve inside the copied example. The intended references are `#/definitions/Bitness` and
`#/definitions/Family`. The publisher also removed `properties.$id`, the declaration of a string
property literally named `$id`, not the schema's own identifier.

This affects the example data; it does not change what the manifest requires. You can keep your
manifest's existing `$schema` URI. In the [v3.2.0 editor bundle][04] the example preserves both
local references and the `$id` property.

[01]: ../v3.1.3/resource/manifest.schema.json
[02]: ../v3.1.3/bundled/resource/manifest.vscode.json
[03]: ../v3.1.3/bundled/outputs/resource/list.vscode.json
[04]: ../v3.2.0/bundled/resource/manifest.vscode.json
