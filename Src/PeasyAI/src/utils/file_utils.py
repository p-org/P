"""File helpers for the check runner."""

import json
import shutil
from pathlib import Path


def read_file(file_path):
    return Path(file_path).read_text(encoding="utf-8")


def write_file(file_path, content):
    path = Path(file_path)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(content, encoding="utf-8")


def read_json_file(file_path):
    return json.loads(read_file(file_path))


def copy_file(src, dest):
    Path(dest).parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(src, dest)


def write_output_streams(result, output_dir=None):
    """Save the stdout and stderr of a finished process under ``output_dir``."""
    if output_dir:
        (Path(output_dir) / "stdout.txt").write_bytes(result.stdout)
        (Path(output_dir) / "stderr.txt").write_bytes(result.stderr)
