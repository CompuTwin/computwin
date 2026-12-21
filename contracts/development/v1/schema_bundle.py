#!/usr/bin/env python3
"""Resolve the contract's schemas locally for code generation and tool transport.

Only registered $id documents and JSON Pointer fragments are accepted. This
module never reads a schema from a reference URI or contacts the network.
"""

import argparse
from copy import deepcopy
import json
from pathlib import Path
import re
from urllib.parse import unquote, urldefrag, urljoin


DRAFT = "https://json-schema.org/draft/2020-12/schema"


def unique_object(pairs):
    value = {}
    for key, child in pairs:
        if key in value:
            raise ValueError(f"duplicate schema member: {key}")
        value[key] = child
    return value


def read(path):
    return json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=unique_object)


def identifier(value):
    return "".join(part[:1].upper() + part[1:] for part in re.split(r"[^A-Za-z0-9]+", value) if part)


class SchemaBundle:
    """A finite, explicit registry of authoritative contract documents."""

    def __init__(self, directories):
        self.schemas = {}
        self.names = {}
        for prefix, directory in directories:
            for path in sorted(Path(directory).glob("*.schema.json")):
                schema = read(path)
                uri = schema["$id"]
                if uri in self.schemas or schema.get("$schema") != DRAFT:
                    raise ValueError(f"duplicate schema ID or unsupported dialect: {uri}")
                self.schemas[uri] = schema
                name = prefix + identifier(path.name.removesuffix(".schema.json"))
                self.names[uri] = name
                for key in schema.get("$defs", {}):
                    pointer = key.replace("~", "~0").replace("/", "~1")
                    self.names[uri + "#/$defs/" + pointer] = name + identifier(key)
        if len(set(self.names.values())) != len(self.names):
            raise ValueError("generated type names collide")

    def resolve(self, reference, base=""):
        absolute = urljoin(base, reference)
        uri, fragment = urldefrag(absolute)
        if uri not in self.schemas:
            raise ValueError(f"schema reference is outside the local registry: {absolute}")
        node = self.schemas[uri]
        if fragment:
            fragment = unquote(fragment)
            if not fragment.startswith("/"):
                raise ValueError(f"schema anchors are unsupported: {absolute}")
            for part in fragment[1:].split("/"):
                key = part.replace("~1", "/").replace("~0", "~")
                node = node[int(key)] if isinstance(node, list) else node[key]
        return absolute, uri, node

    def rewrite(self, value, base, reference_for):
        if isinstance(value, list):
            return [self.rewrite(child, base, reference_for) for child in value]
        if not isinstance(value, dict):
            return deepcopy(value)
        result = {}
        for key, child in value.items():
            if key in {"$id", "$schema", "$defs"}:
                continue
            if key == "$ref":
                absolute, _, _ = self.resolve(child, base)
                result[key] = reference_for(absolute)
            elif key in {"properties", "patternProperties", "dependentSchemas", "definitions"}:
                # Map keys are literal property/definition names, not keywords.
                result[key] = {name: self.rewrite(schema, base, reference_for) for name, schema in child.items()}
            elif key in {"allOf", "anyOf", "oneOf", "prefixItems", "additionalProperties", "unevaluatedProperties", "additionalItems", "items", "contains", "propertyNames", "not", "if", "then", "else", "unevaluatedItems", "contentSchema"}:
                result[key] = self.rewrite(child, base, reference_for)
            else:
                # Defaults, enum/const literals and annotations are data. A
                # literal object there may itself contain a key named $ref.
                result[key] = deepcopy(child)
        return result

    def standalone(self, reference):
        """Return equivalent validation rules with only local fragment refs."""
        _, base, node = self.resolve(reference)
        definitions, pending = {}, []

        def local(absolute):
            name = self.names.get(absolute)
            if name is None:
                raise ValueError(f"reference has no exported identity: {absolute}")
            if name not in definitions:
                definitions[name] = None
                pending.append((name, absolute))
            return "#/$defs/" + name

        result = self.rewrite(node, base, local)
        while pending:
            name, absolute = pending.pop(0)
            _, owner, child = self.resolve(absolute)
            definitions[name] = self.rewrite(child, owner, local)
        return {"$schema": DRAFT, **result, "$defs": dict(sorted(definitions.items()))}

    def types(self):
        """Collect named schemas for type generators that use draft-07 refs.

        These are shape-generation inputs, not a replacement validation schema.
        Original 2020-12 schemas remain authoritative for all value constraints.
        """
        definitions = {}
        exports = {}
        for reference, name in sorted(self.names.items()):
            _, owner, node = self.resolve(reference)
            if not set(node) - {"$schema", "$id", "title", "$defs", "description"}:
                continue
            child = self.rewrite(node, owner, lambda target: "#/definitions/" + self.names[target])
            child["title"] = name
            definitions[name] = child
            exports[reference] = name
        return {
            "$schema": "http://json-schema.org/draft-07/schema#",
            "title": "ContractTypes",
            "type": "object",
            "additionalProperties": False,
            "definitions": dict(sorted(definitions.items())),
        }, exports


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--registry", nargs=2, action="append", metavar=("PREFIX", "DIRECTORY"), required=True)
    parser.add_argument("--schema", help="logical schema URI to bundle as a standalone schema")
    parser.add_argument("--types", action="store_true", help="emit the named type-generator input and export map")
    args = parser.parse_args()
    if bool(args.schema) == args.types:
        parser.error("choose exactly one of --schema or --types")
    bundle = SchemaBundle(args.registry)
    if args.types:
        schema, exports = bundle.types()
        result = {"schema": schema, "exports": exports}
    else:
        result = bundle.standalone(args.schema)
    print(json.dumps(result, ensure_ascii=False, sort_keys=True, indent=2))


if __name__ == "__main__":
    main()
