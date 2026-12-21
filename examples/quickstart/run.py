"""Reproduce a CompuTwin interactive example using fresh, checked local models."""

import argparse
import json
import subprocess
import sys

sys.dont_write_bytecode = True

import gpu
import hardware
from model import Model, build, require


def cli():
    ap = argparse.ArgumentParser(description=__doc__)
    commands = ap.add_subparsers(dest="case", required=True)

    def command(name, design, fn, description):
        sub = commands.add_parser(name, help=description, description=description)
        sub.add_argument(
            "--json", action="store_true", help="print all evidence as JSON"
        )
        sub.set_defaults(design=design, run=fn, parameters=None)
        return sub

    board = command(
        "board", "xiao-uart-cluster", hardware.board, "Trace a UART request and reply"
    )
    board.add_argument("--socket", type=int, choices=[0, 1], default=1)
    mesh = command(
        "mesh", "riscv-datacenter", hardware.mesh, "Verify a core-to-bank route"
    )
    mesh.set_defaults(parameters={"RACKS": 1, "TRAYS": 1, "BOARDS": 1, "CHIPS": 1})
    mesh.add_argument("--bank", type=int, default=65, metavar="0..127")
    kernel = command(
        "kernel", "rack-to-chip-illustrative-gpu", gpu.kernel, "Compare GPU bank loads"
    )
    kernel.add_argument(
        "--stride", type=int, default=34, help="row stride in four-byte words"
    )
    numa = command(
        "numa", "numa", lambda m, _: hardware.numa(m), "Minimize cross-socket traffic"
    )
    numa.add_argument(
        "--interleaved", action="store_true", help="use interleaved domain ordering"
    )
    command(
        "signal",
        "site-to-die",
        lambda m, _: hardware.power(m),
        "Compare PDU and regulator loss",
    )
    shared = command(
        "shared", "site-to-die", lambda m, _: hardware.readers(m), "Edit one fiber"
    )
    shared.add_argument(
        "--cable-mm", type=int, default=7000, help="new inter-rack cable length in mm"
    )
    infer = command(
        "inference", "vera-rubin-nvl72", gpu.inference, "Estimate 405B inference memory"
    )
    infer.set_defaults(parameters={"RACKS": 1})
    infer.add_argument(
        "--tokens", type=int, default=8192, help="tokens per concurrent sequence"
    )
    train = command(
        "training", "nvl72-two-racks", gpu.training, "Place tensor-parallel groups"
    )
    train.add_argument(
        "--group-size", type=int, default=8, help="GPUs per training group"
    )
    loss = command(
        "outage", "gb200-16rack", gpu.outage, "Replan a 64-GPU job after losing rack 04"
    )
    loss.add_argument(
        "--row", type=int, choices=[0, 1], default=0, help="zero-based compute row"
    )
    for label in ("03", "05"):
        loss.add_argument(
            "--free" + label, type=int, default=32, help="free GPUs in rack " + label
        )
    args = ap.parse_args()
    if args.case == "numa" and args.interleaved:
        args.design = "numa-interleaved"
    for key, lo, hi in (
        ("bank", 0, 127),
        ("stride", 1, 1024),
        ("cable_mm", 1, 100000),
        ("tokens", 1, 1048576),
        ("group_size", 1, 72),
        ("free03", 0, 72),
        ("free05", 0, 72),
    ):
        if not lo <= getattr(args, key, lo) <= hi:
            ap.error(f"--{key.replace('_', '-')} must be between {lo} and {hi}")
    return args


def run(args):
    graph = build(args.design, parameters=args.parameters)
    with Model(graph) as model:
        result = args.run(model, args)
    models = [model.evidence]
    if args.case == "shared":
        with Model(build(args.design, cable_mm=args.cable_mm)) as updated:
            after = hardware.readers(updated)
        require(
            result["receive_pin"] == after["receive_pin"]
            and result["unpowered_dies"] == after["unpowered_dies"],
            "The cable edit also changed firmware or power",
        )
        models.append(updated.evidence)
        result = {
            "before": result,
            "after": after,
            "note": "Three independent reads per model. Share the full .graph directory.",
        }
    return {"example": args.case, "result": result, "models": models}


def main():
    args = cli()
    report = run(args)
    if args.json:
        print(json.dumps(report, indent=2))
        return
    for key, value in report["result"].items():
        if isinstance(value, (dict, list, tuple)):
            value = json.dumps(value)
        print(f"{key.replace('_', ' ').capitalize()}: {value}")
    for model in report["models"]:
        print(f"\nChecked using {model['verification']}")
        print("Model ID:", model["model_id"])
        print("Graph for your agent:", model["graph"])
        if model["warnings"]:
            print("Warnings:", ", ".join(model["warnings"]))


if __name__ == "__main__":
    try:
        main()
    except (
        OSError,
        KeyError,
        ValueError,
        TypeError,
        subprocess.SubprocessError,
    ) as error:
        sys.exit("Could not complete example. " + str(error))
