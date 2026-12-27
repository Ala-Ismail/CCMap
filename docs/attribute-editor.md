# Editing individual block attributes

Select one block reference and run `EATTEDIT` or `ATTEDIT`. Double-clicking an editable attribute also opens the dialog on that row.

- **Attribute** lists tags, prompts and values. Select a value to choose the current attribute.
- **Text Options** changes the text style, height and rotation in degrees.
- **Properties** changes the attribute layer and colour. The colour swatch shows the resolved colour. ByLayer uses the attribute layer and ByBlock uses the block reference colour.

The numbered selector distinguishes rows that have the same tag. Apply saves all pending edits in one undo step. OK also closes the dialog. Cancel drops changes since the last Apply. Constants are read-only.

In the Properties palette, expand the properties for a tag under Attributes. Use Apply to save that row or Reset to discard its pending changes. The General section still controls the entire reference. Editing a value alone preserves the attribute's property overrides.

## Indexed colours

In the colour picker, type an AutoCAD Color Index (ACI) number from 1 through 255 and press Enter or click Set. The swatch previews the index. True Color accepts RGB. ByLayer and ByBlock have separate buttons.

For selected MTEXT characters, open Text color and use the ACI field. For example, index 150 is saved as `\C150;`. Object color removes the inline colour override. ByLayer applies the layer colour to the selection.

## Automation

The `attedit` command accepts a `properties` map keyed by zero-based attribute index on one reference. Supply only the fields to change. This example changes the first attribute on an example reference whose drawing contains a Labels layer and Standard text style.

```json
{
  "handle": "A1",
  "at": {"0": "P100"},
  "properties": {
    "0": {"layer": "Labels", "color": "150", "style": "Standard", "height": 1.5, "rotation": 30}
  }
}
```

Colour strings include `"ByLayer"`, `"ByBlock"`, `"150"` and `"12,34,56"`. Height must be positive. Rotation is in degrees. Invalid properties reject the combined edit. The return value counts edited attributes once per row.
