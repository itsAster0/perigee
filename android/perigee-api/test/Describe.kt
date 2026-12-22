package dev.perigee.api

// The same words as `crates/perigee-ffi/tests/describe`.

private fun num(value: Number?): Double? = value?.toDouble()

private fun argb(value: Int) = "%08x".format(value)

private fun describe(target: Target) = mapOf(
    "surface" to num(target.surface), "mount_gen" to num(target.mountGeneration),
    "attachment" to target.attachment.toString(),
)

private fun describe(color: ColorValue): Any = when (color) {
    is ColorValue.Role -> mapOf("role" to color.role.name.lowercase(), "part" to color.part.name.lowercase())
    is ColorValue.Literal -> mapOf(
        "light" to argb(color.light), "dark" to argb(color.dark),
        "light_contrast" to argb(color.lightContrast), "dark_contrast" to argb(color.darkContrast),
    )
}

private fun describe(span: TextSpan) = mapOf(
    "text" to span.text, "size" to span.size, "weight" to num(span.weight), "italic" to span.italic,
    "color" to span.color?.let(::describe),
)

private fun describe(value: PropValue): Any = when (value) {
    is PropValue.Bool -> mapOf("bool" to value.value)
    is PropValue.Whole -> mapOf("int" to num(value.value))
    is PropValue.Number -> mapOf("number" to value.value)
    is PropValue.Str -> mapOf("str" to value.value)
    is PropValue.Choice -> mapOf("choice" to num(value.index))
    is PropValue.Color -> mapOf("color" to describe(value.value))
    is PropValue.Length -> mapOf(
        "length" to when (val length = value.value) {
            LengthValue.Auto -> "auto"
            is LengthValue.Fixed -> mapOf("fixed" to length.value)
            is LengthValue.Percent -> mapOf("percent" to length.value)
            is LengthValue.Named -> mapOf("space" to length.space.name.lowercase())
        },
    )
    is PropValue.Spans -> mapOf("spans" to value.value.map(::describe))
    is PropValue.Scopes -> mapOf(
        "scopes" to value.value.map { scope ->
            scope.entries.associate { (role, pair) ->
                role.name.lowercase() to mapOf("fill" to describe(pair.fill), "ink" to describe(pair.ink))
            }
        },
    )
    is PropValue.Handle -> mapOf(
        "handle" to mapOf(
            "lease_id" to value.lease.leaseId.toULong().toString(),
            "attachment" to value.lease.attachment.toULong().toString(),
            "kind_hash" to value.lease.kindHash.toULong().toString(),
            "generation" to value.lease.generation.toULong().toString(),
        ),
    )
}

private fun describe(props: Map<Int, PropValue>) = props.entries.associate { (id, value) -> "$id" to describe(value) }

private fun describe(rect: PxRect) = listOf(rect.x, rect.y, rect.width, rect.height).map(::num)

private fun describe(size: PxSize?) = size?.let { listOf(num(it.width), num(it.height)) }

private fun describe(op: Op): Any = when (op) {
    is Op.Create -> mapOf("create" to num(op.id), "kind" to num(op.kind))
    is Op.Set -> mapOf("set" to num(op.id), "props" to describe(op.props))
    is Op.Reset -> mapOf("reset" to num(op.id), "prop" to num(op.prop))
    is Op.Insert -> mapOf("insert" to num(op.id), "parent" to num(op.parent), "index" to num(op.index))
    is Op.Move -> mapOf("move" to num(op.id), "parent" to num(op.parent), "index" to num(op.index))
    is Op.Remove -> mapOf("remove" to num(op.id))
    is Op.Bind -> mapOf(
        "bind" to num(op.id), "binding_gen" to num(op.binding.generation),
        "events" to num(op.binding.events.toUInt().toLong()),
    )
    is Op.Place -> mapOf(
        "place" to num(op.id), "rect" to describe(op.rect), "content" to describe(op.content),
        "measure_rev" to num(op.measureRev),
    )
    is Op.ShiftChildren -> mapOf(
        "shift_children" to num(op.parent), "start" to num(op.start), "count" to num(op.count),
        "dx" to num(op.dx), "dy" to num(op.dy),
    )
    is Op.SetText -> mapOf(
        "set_text" to num(op.id), "prop" to num(op.prop), "text" to op.text,
    )
}

fun describe(node: NodeRecord) = mapOf(
    "id" to num(node.id), "kind" to num(node.kind), "parent" to num(node.parent), "props" to describe(node.props),
    "binding_gen" to num(node.binding.generation), "events" to num(node.binding.events.toUInt().toLong()),
    "rect" to describe(node.rect), "content" to describe(node.content), "measure_rev" to num(node.measureRev),
)

fun describe(message: ToRenderer): Map<String, Any?> = when (message) {
    is ToRenderer.Batch -> mapOf(
        "message" to "batch", "target" to describe(message.target), "base_rev" to num(message.base),
        "rev" to num(message.revision), "env_rev" to num(message.environment), "ops" to message.ops.map(::describe),
    )
    is ToRenderer.Snapshot -> mapOf(
        "message" to "snapshot", "target" to describe(message.target), "rev" to num(message.revision),
        "env_rev" to num(message.environment), "nodes" to message.nodes.map(::describe),
    )
}

fun describe(request: TextRequest): Map<String, Any?> = mapOf(
    "spans" to request.spans.map { describe(it) - "color" },
    "role" to request.recipe.role.name.lowercase(), "control" to request.recipe.control,
    "size" to request.recipe.size, "weight" to num(request.recipe.weight), "tracking" to request.recipe.tracking,
    "leading" to request.recipe.leading, "direction" to request.recipe.direction.name.lowercase(),
    "ellipsis" to request.ellipsis, "tabular_nums" to request.recipe.tabularNums, "emphasized" to request.recipe.emphasized, "max_lines" to num(request.maxLines), "density" to request.density,
    "font_scale" to request.fontScale, "font_rev" to num(request.fontRevision),
    "generation" to num(request.generation), "locale" to request.locale, "rtl" to request.rtl,
    "selection" to request.selection.toString(),
    "width" to when (val width = request.width) {
        is TextWidth.Definite -> num(width.px)
        TextWidth.Min -> "min"
        TextWidth.Max -> "max"
    },
)
