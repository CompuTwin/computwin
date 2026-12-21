"""Explicit technical JSON input boundary; no domain or workflow decisions."""
import json


def read_json(path):
    return json.loads(path.read_text())
