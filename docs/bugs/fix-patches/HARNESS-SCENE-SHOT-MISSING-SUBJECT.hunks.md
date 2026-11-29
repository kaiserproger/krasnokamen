# HARNESS-SCENE-SHOT-MISSING-SUBJECT — patch map

Fix: `259649f7c` "fix(harness): require scene capture subjects" (2026-11-15). A scene step
(`cmd: "summon minecraft:invalid"`) could fail to create its subject and the capture still ran, so a
scene shot of nothing passed. The fix adds a `require_entities` step: it lists the entities, records
the snapshot, fails closed when the snapshot omits entities, and asserts every declared type is
present — before any capture.

`1cadb5c0a` split the scene executor out of `scene_shot.py`. The control
reverses the three lines of the original hunk which test that every requested
type is present. Its old side has no presence predicate. It keeps the later
tree's parser, dispatch, real `minecraft_list_entities` call, and snapshot shape
check. Reversing the entire dispatch block only produced `invalid scene step`
before any capture, which does not reproduce the reported empty frame.

The focused graphical `scene-shot-requires-subject` uses the same executor and
capture path as ordinary scenes. In a private real client it first requests a
shot with an absent giant. The candidate must refuse at the actual subject
assertion without writing a frame, then the same guard must admit the fixture's
real villager and capture it. With the assertion hunk reversed, the expected
result is a retained empty-subject frame and
`missing_subject_refused_before_capture` red.

Python proving ref:
`SceneShotTests.test_require_entities_fails_before_shot_when_summon_did_not_create_subject`.
The type-list validator is a shape check and remains green in both arms.

On `7555a1d80383` with the focused fixture, both Python refs passed. On the
predicate-only reversal, both native and Java presence subtests failed because
the assertion did not fire; the validator still passed. See work-root
`receipts/CrashHandoffBatch/scene-requires-subject-python-*.log`.
The live batch did not acquire a scene slot. `scene-shot-requires-subject`
still needs the real-client pass, assertion-red reversal, and green restore.
