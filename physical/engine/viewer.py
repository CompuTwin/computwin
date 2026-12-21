"""Render the same terminal inspection document consumed by target clients."""

import json
from html import escape


def terminal_page(result):
    def cell(value):
        return "<td>" + escape(str(value)) + "</td>"

    def table(headers, rows):
        return (
            "<table><thead><tr>"
            + "".join("<th>" + h + "</th>" for h in headers)
            + "</tr></thead><tbody>"
            + "".join("<tr>" + "".join(cell(v) for v in row) + "</tr>" for row in rows)
            + "</tbody></table>"
        )

    title = escape(result["terminal"])
    facts = table(
        ["Fact", "Value", "Evidence"],
        [(name, json.dumps(f["value"]), f["evidence"]) for name, f in result["facts"].items()],
    )
    links = table(
        ["Connection", "Far-end terminal"],
        [(c["connection"], c["peer"] or "Unknown") for c in result["connections"]],
    )
    return (
        f'<!doctype html><meta charset="utf-8"><title>{title}</title>'
        "<style>body{font:16px system-ui;margin:3em auto;padding:0 1em;max-width:68em}"
        "td,th{text-align:left;border-bottom:1px solid #ddd;padding:.5em}</style>"
        f"<h1>{title}</h1><h2>Connections</h2>"
        + (links if result["connections"] else "<p>Far end unknown</p>")
        + "<h2>Facts</h2>"
        + (facts if result["facts"] else "<p>No recorded facts</p>")
        + "<details><summary>Query response</summary><pre>"
        + escape(json.dumps(result, indent=2))
        + "</pre></details>"
    )
