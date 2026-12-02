"""Content identities for the private plugin pack actually handed to a server."""
from __future__ import annotations

import hashlib
from pathlib import Path


def snapshot(root: Path) -> dict[str, str]:
    """Hash every staged regular file by relative path; never follow symlinks."""
    result = {}
    for path in sorted(root.rglob('*')):
        if path.is_symlink():
            raise ValueError(f'plugin pack contains symlink: {path}')
        if path.is_file():
            with path.open('rb') as source:
                result[path.relative_to(root).as_posix()] = hashlib.file_digest(source, 'sha256').hexdigest()
    return result
