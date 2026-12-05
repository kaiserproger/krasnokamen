"""Frame evidence for the received test-instance box and error marker."""

from pathlib import Path

from . import scene_shot as _qa


def check_test_instance_box(probe, artifact: Path) -> None:
    names = ("test-instance-empty", "test-instance-box", "test-instance-marker")
    shots = _qa._load_shots(probe, artifact, names)
    frames = [shots[name][0] for name in names]
    reference = frames[0]
    probe.check("test_instance_camera_at_fixture", all(
        abs(a - b) < 0.05 for a, b in zip(reference["camera_position"], (1000.5, 161.62, 1002.0), strict=True)
    ) and abs(reference["yaw"]) < 0.01 and abs(reference["pitch"]) < 0.01)
    probe.check("test_instance_camera_unchanged", all(
        all(abs(a - b) < 0.01 for a, b in zip(reference["camera_position"], frame["camera_position"], strict=True))
        and abs(reference["yaw"] - frame["yaw"]) < 0.01
        and abs(reference["pitch"] - frame["pitch"]) < 0.01
        for frame in frames[1:]
    ))
    extraction = [frame["entity_extraction"] for frame in frames]
    counts = [entry["block_entities"] for entry in extraction]
    indices = [entry["block_entity_indices"] for entry in extraction]
    probe.report["test_instance_block_entities"] = counts
    probe.report["test_instance_block_entity_indices"] = indices
    probe.check("test_instance_empty_has_no_geometry", counts[0] == 0 and indices[0] == 0)
    probe.check("test_instance_box_submitted", counts[1] >= 1 and indices[1] >= 72)
    probe.check("test_instance_marker_submitted", counts[2] >= 1 and indices[2] > indices[1])

    # Count newly bright neutral wire and newly red marker pixels at the same
    # location, rather than unrelated changes in the rest of the world.
    box = (250, 100, 1030, 620)
    images = [shots[name][1].crop(box) for name in names]
    def white(p):
        return min(p) > 160 and max(p) - min(p) < 30
    def red(p):
        return p[0] > 80 and p[0] > p[1] + 30 and p[0] > p[2] + 30
    wire = sum(white(b) and not white(a) for a, b in zip(images[0].getdata(), images[1].getdata()))
    marker = sum(red(b) and not red(a) for a, b in zip(images[1].getdata(), images[2].getdata()))
    probe.report["test_instance_overlay_pixels"] = {"wire": wire, "marker": marker, "roi": list(box)}
    probe.check("test_instance_box_visible", wire > 10)
    probe.check("test_instance_marker_visible", marker > 10)
