"""Compare JSON observations in application order, including their input context."""
from collections.abc import Iterable
from itertools import zip_longest
from math import copysign


def _same_json(left: object, right: object) -> bool:
    # Python container equality would accept e.g. [True] == [1] == [1.0].
    if type(left) is not type(right):
        return False
    if isinstance(left, dict):
        return left.keys() == right.keys() and all(_same_json(v, right[k]) for k, v in left.items())
    if isinstance(left, list):
        return len(left) == len(right) and all(_same_json(a, b) for a, b in zip(left, right))
    if isinstance(left, float) and left == right == 0:
        return copysign(1, left) == copysign(1, right)
    return left == right


def first_divergence(expected: Iterable[dict], actual: Iterable[dict]) -> dict | None:
    """Return the first unequal pair (None for an absent row), or None on equality."""
    for left, right in zip_longest(expected, actual):
        if not _same_json(left, right):
            return {"expected": left, "actual": right}
    return None
