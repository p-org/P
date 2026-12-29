import json
import re
from utils import file_utils


def get_all_P_files(text):
    """Extract P file paths from P 4.0 CompileReport v1 JSON or legacy compiler output."""
    if not text:
        return {}

    stripped = text.strip()
    if stripped.startswith("{"):
        try:
            data = json.loads(stripped)
            if isinstance(data, dict) and data.get("schema_version") == 1:
                paths = []
                for key in ("diagnostics", "lints"):
                    for diag in data.get(key) or []:
                        if not isinstance(diag, dict):
                            continue
                        span = diag.get("span")
                        if isinstance(span, dict) and isinstance(span.get("file"), str) and span["file"].endswith(".p"):
                            paths.append(span["file"])
                        for lbl in diag.get("labels") or []:
                            if isinstance(lbl, dict) and isinstance(lbl.get("file"), str) and lbl["file"].endswith(".p"):
                                paths.append(lbl["file"])
                if paths:
                    return file_utils.map_p_file_to_path(paths)
        except json.JSONDecodeError:
            pass

    p_file_pattern = r'file: ([\S\s]+?\.p)'
    return file_utils.map_p_file_to_path(re.findall(p_file_pattern, text))
