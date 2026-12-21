"""Use the canonical inventory kit and resolve its placement evidence."""

import importlib.util
from pathlib import Path

# Both engines consume the published probe contract and share the review transaction.
KIT = Path(__file__).resolve().parents[2] / "crates/fabric-cli/src/inventory"
module = importlib.util.spec_from_file_location("computwin_inventory", KIT / "import.py")
kit = importlib.util.module_from_spec(module)
module.loader.exec_module(kit)


def run(args, executable):
    args.computwin = str(executable)
    kit.require(not args.provider_args or args.plugin, "provider arguments require --plugin")
    doc = kit.inventory(args, kit.load((KIT / "inventory.schema.json").read_bytes()))
    kit.require(bool(args.apply) == bool(args.select), "use --apply and --select together")
    kit.review(args, doc)
