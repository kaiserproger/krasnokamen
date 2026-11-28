# Vanilla 26.3 hoglin and strider rigs — what the jar itself authors

Evidence for MODEL-OPUS-10-HOGLIN and MODEL-OPUS-10-STRIDER (worker `RigHoof`, 2026-11-28).
Read-only; nothing here is a seam the client imports.

## The jar

`.analysis/vanilla-26.3/client.jar`, sha256 `4508d006323f24fa02876310c192d739af56516eb259000ac50f0909a68c9a2d`,
`version.json`: `id 26.3`, `protocol_version 777`, `build_time 2026-09-15T11:20:48+00:00`.

```
unzip -p .analysis/vanilla-26.3/client.jar version.json | ...
sha256sum .analysis/vanilla-26.3/client.jar
```

## The models did not change from 26.1.2 to 26.3

```
for v in 26.1.2 26.2 26.3; do
  javap -p -c -classpath ~/.gradle/caches/fabric-loom/$v/minecraft-client.jar \
    net.minecraft.client.model.monster.hoglin.HoglinModel | sed 's/#[0-9]*//g' > hoglin-$v.txt
done
diff hoglin-26.1.2.txt hoglin-26.3.txt     # empty
diff hoglin-26.2.txt hoglin-26.3.txt       # empty
# same for monster.strider.AdultStriderModel, BabyStriderModel, StriderModel,
# BabyHoglinModel, renderer.entity.HoglinRenderer, StriderRenderer, AbstractHoglinRenderer:
# every diff empty.
```

So the `vanilla-26.1.2-layers.json` dump the rows cite (`model-audit/opus-review/`) is also the
26.3 shape for these two families, and the "pre-26.3 shape" wording in the row titles describes the
client's pre-`4092ac53` invented rig, not a 26.1.2-vs-26.3 vanilla difference.

## `HoglinModel.createBodyLayer` (26.3 constants)

| bone | pose | cube |
|---|---|---|
| body | offset(0, 7, 0) | texOffs(1,1) addBox(-8,-7,-13, 16,14,26) |
| body/mane | offset(0,-14,-7) | texOffs(90,33) addBox(0,0,-9, 0,10,19) deformation 0.001 |
| head | offsetAndRotation(0,2,-12, 0.87266463f≈50°,0,0) | texOffs(61,1) addBox(-7,-3,-19, 14,6,19) |
| head/right_ear | offsetAndRotation(-6,-2,-3, 0,0,-0.6981317f≈-40°) | texOffs(1,1) addBox(-6,-1,-2, 6,1,4) |
| head/left_ear | offsetAndRotation(6,-2,-3, 0,0,0.6981317f≈40°) | texOffs(1,6) addBox(0,-1,-2, 6,1,4) |
| head/right_horn | offset(-7,2,-12) | texOffs(10,13) addBox(-1,-11,-1, 2,11,2) |
| head/left_horn | offset(7,2,-12) | texOffs(1,13) addBox(-1,-11,-1, 2,11,2) |
| right_front_leg | offset(-4,10,-8.5) | texOffs(66,42) addBox(-3,0,-3, 6,14,6) |
| right_hind_leg | offset(-5,13,10) | texOffs(21,45) addBox(-2.5,0,-2.5, 5,11,5) |
| left_hind_leg | offset(5,13,10) | texOffs(0,45) addBox(-2.5,0,-2.5, 5,11,5) |
| left_front_leg | offset(4,10,-8.5) | texOffs(41,42) addBox(-3,0,-3, 6,14,6) |
| texture | `LayerDefinition.create(mesh, 128, 64)` | |

Eleven cubes, tusks painted on the 14x6x19 head's texels (`texOffs 61,1`), no tusk bone.

## `AdultStriderModel.createBodyLayer` (26.3 constants)

| bone | pose | cube |
|---|---|---|
| right_leg | offset(-4,8,0) | texOffs(0,32) addBox(-2,-2,-2, 4,16,4) |
| left_leg | offset(4,8,0) | texOffs(0,55) addBox(-2,-2,-2, 4,16,4) |
| body | offset(0,1,0) | texOffs(0,0) addBox(-8,-6,-8, 16,14,16) |
| right_bottom_bristle | offsetAndRotation(-8,4,-8, 0,0,-1.2217305f≈-70°) | texOffs(16,65) addBox(-12,0,0, 12,0,16, mirror) |
| right_middle_bristle | offsetAndRotation(-8,-1,-8, 0,0,-1.134464f≈-65°) | texOffs(16,49) addBox(-12,0,0, 12,0,16, mirror) |
| right_top_bristle | offsetAndRotation(-8,-5,-8, 0,0,-0.87266463f≈-50°) | texOffs(16,33) addBox(-12,0,0, 12,0,16, mirror) |
| left_top_bristle | offsetAndRotation(8,-6,-8, 0,0,0.87266463f≈50°) | texOffs(16,33) addBox(0,0,0, 12,0,16) |
| left_middle_bristle | offsetAndRotation(8,-2,-8, 0,0,1.134464f≈65°) | texOffs(16,49) addBox(0,0,0, 12,0,16) |
| left_bottom_bristle | offsetAndRotation(8,3,-8, 0,0,1.2217305f≈70°) | texOffs(16,65) addBox(0,0,0, 12,0,16) |
| texture | `LayerDefinition.create(mesh, 64, 128)` | |

Nine cubes, no head bone, six flat fans. `StriderModel.setupAnim` sways the body by
`sin(walkPos*1.5)*0.1*4*min(walkSpeed,0.25)` and never touches the bristle pivots, so a NoAI
strider's rest pose is exactly the cube list.

## The client rig equals the jar

`assets/krasnokamen/models/entity/hoglin.json` at the published client tip `95d3e340`
(`77ca2b748f88db9c7ad8ea504c1633b1af99368ae84779bd5bee1ca91a8309fd`) and `strider.json`
(`1d821288306127217cff6eeb6c4ce4e472ee5211d990f5a89e08793157ab8ea6`) are, bone for bone, cube for
cube, exactly the tables above. What the row calls the fix is `4092ac53` ("re-author eighteen entity
rigs to the vanilla layer geometry", 2026-11-15), already an ancestor of the published tip.

The control files (the same paths at the pair's control commits) are the invented pre-image:
`hoglin.json` `5bf798dcd35b2462ab1b5139c35d7193dc1293b80ca1ea89825ffed5aa3c8c3b`,
`strider.json` `9deafc616fbfcea93baf545d5d37323c6e0af4a77e5a104b6df84c10b65b6fc0`.

## Authored extents (what the two scenes assert)

`python3 receipts/RigHoof/vanilla-26.3-rig-extents.py <rig.json>` evaluates the client's own bone
convention (pivot relative to the parent; rotation Z then Y then X; cube origin relative to the
pivot; feet at y = 24 px) over the eight inflated cube corners. Output on 2026-11-28:

```
hoglin-fix:      cubes=11 indices=396 quads=66   blocks x=1.4049 y=1.9376 z=2.5157
hoglin-control:  cubes=15 indices=540 quads=90   blocks x=1.0521 y=1.4000 z=1.9838
strider-fix:     cubes=9  indices=324 quads=54   blocks x=1.9642 y=1.8125 z=1.0000
strider-control: cubes=21 indices=756 quads=126  blocks x=1.2317 y=1.7000 z=0.8750
```

The cross-check that these are the *rendered* numbers and not arithmetic on paper: the
published client's captured `hoglin` frame in
`.analysis/validation/20261125T134025-native-rig-parity-mjl3a0al/screenshots/hoglin.json` (client
pin `0eb3e0ea1eec`) reports `entity_indices_by_material.EntityCutout = 396` and layer bounds
`231.797..233.203 x 160.001..161.938 x 233.796..236.313`, i.e. 1.406 x 1.937 x 2.517 blocks against
the analytic 1.4049 x 1.9376 x 2.5157.
