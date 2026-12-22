#!/usr/bin/env python3
"""Compatibility entry point for the configured journal database.

Keep the starter catalog intact and never substitute an estimate for a JCR IF.
"""
import sys
from pathlib import Path

if __name__ == "__main__":
    sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
    from jfr.cli import app

    app(args=["corpus", "update-if", *sys.argv[1:]])
