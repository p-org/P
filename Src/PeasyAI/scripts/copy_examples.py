#!/usr/bin/env python3
"""Copy the models of this repository that PeasyAI ships as examples.

The package has to work without the rest of the repository, so it holds copies.
Run this after changing one of these models; `tests/test_examples.py` notices when it is needed.
"""

import shutil
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
EXAMPLES = Path(__file__).resolve().parents[1] / "resources" / "rag_examples"

COPIES = {
    "Common_FailureInjector": "Tutorial/Common/FailureInjector",
    "Common_Timer": "Tutorial/Common/Timer",
    "Tutorial_ClientServer": "Tutorial/1_ClientServer",
    "Tutorial_TwoPhaseCommit": "Tutorial/2_TwoPhaseCommit",
    "Tutorial_EspressoMachine": "Tutorial/3_EspressoMachine",
    "Tutorial_FailureDetector": "Tutorial/4_FailureDetector",
    "Tutorial_Paxos": "Tutorial/5_Paxos",
    "Tutorial_Raft": "Tutorial/6_Raft",
    "Advanced_3_RingLeaderVerification": "Tutorial/Advanced/3_RingLeaderVerification",
    "Advanced_5_Consensus": "Tutorial/Advanced/5_Consensus",
    "Advanced_6_DistributedLock": "Tutorial/Advanced/6_DistributedLock",
    "Advanced_7_ShardedKV": "Tutorial/Advanced/7_ShardedKV",
    "Advanced_8_LockServer": "Tutorial/Advanced/8_LockServer",
    "Portfolio_BenOr": "Tst/PortfolioTests/BenOr",
    "Portfolio_ChangRoberts": "Tst/PortfolioTests/ChangRob",
    "Portfolio_DAO": "Tst/PortfolioTests/DAO",
    "Portfolio_German": "Tst/PortfolioTests/German",
    "Portfolio_Streamlet": "Tst/PortfolioTests/Streamlet",
    "Portfolio_TokenRing": "Tst/PortfolioTests/TokenRing",
}


def files_of(name: str, root: Path = ROOT) -> dict[str, str]:
    """The files of an example, as they have to be: path -> text."""
    source = root / COPIES[name]
    files = {}
    for path in sorted(source.rglob("*")):
        relative = path.relative_to(source).as_posix()
        if path.name == "p.toml":
            text = path.read_text(encoding="utf-8")
            # The examples lie next to each other.
            files[relative] = text.replace('"../Common/', '"../Common_')
        elif path.suffix == ".p" or path.name == "LICENSE":
            files[relative] = path.read_text(encoding="utf-8")
    return files


def main() -> int:
    for name in COPIES:
        target = EXAMPLES / name
        if target.exists():
            shutil.rmtree(target)
        for relative, text in files_of(name).items():
            path = target / relative
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text, encoding="utf-8")
    return 0


if __name__ == "__main__":
    sys.exit(main())
