"""Source-checkout compatibility imports for the public topology package."""
from pathlib import Path
import sys
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / 'python/computwin_topology/src'))
from computwin_topology import known, placements, topology, UnsupportedDefinition
