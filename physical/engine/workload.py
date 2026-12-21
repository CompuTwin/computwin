"""Evaluate two-host placement on a direct, evidenced physical link."""


def select_pair(model, min_bps, disabled=None):
    if type(min_bps) is not int or min_bps <= 0:
        raise ValueError("min_bps must be a positive integer")
    if disabled:
        model.definition(disabled)

    def offline(address):
        owner = address.partition(":")[0]
        return disabled and (owner == disabled or owner.startswith(disabled + "/"))

    pending = [model.top]
    ports = {}
    while pending:
        path = pending.pop()
        pending.extend(model.children(path))
        if model.locate(path)["kind"] == "computer" and not offline(path):
            for pin in model.terminals(path):
                ports[pin] = model.inspect(pin)
    eligible, missing, rejected = [], [], []
    seen = set()
    for pin, source in sorted(ports.items()):
        if not source["connections"]:
            reported = source["facts"].get("reported_cable")
            if reported:
                gaps = {}
                for gap in reported["value"]["missing"]:
                    key, _, field = gap.rpartition(".")
                    gaps.setdefault(key or reported["value"]["id"], []).append(field)
                missing.append(
                    {
                        "terminal": pin,
                        "reported_cable": reported,
                        "facts": gaps,
                        "reason": "reported cable has no physical binding in the design",
                    }
                )
                continue
            owner = pin.partition(":")[0]
            missing.append(
                {
                    "terminal": pin,
                    "host": model.facts(owner).get("name"),
                    "evidence": source["facts"],
                    "facts": ["far_end_port", "connection"]
                    + [
                        field
                        for field in ("negotiated_bps", "supported_bps")
                        if field not in source["facts"]
                    ],
                }
            )
        for link in source["connections"]:
            peer, cable = link["peer"], link["connection"]
            if not peer:
                missing.append({"terminal": pin, "connection": cable, "facts": ["far_end_port"]})
                continue
            if peer not in ports:
                if not offline(peer):
                    missing.append(
                        {
                            "terminal": pin,
                            "connection": cable,
                            "peer": peer,
                            "facts": ["verified host-to-host path beyond peer"],
                        }
                    )
                continue
            if peer.partition(":")[0] == pin.partition(":")[0]:
                continue
            key = (cable, *sorted((pin, peer)))
            if key in seen:
                continue
            seen.add(key)
            evidence = {
                pin: source["facts"],
                peer: ports[peer]["facts"],
                cable: model.facts(cable),
            }
            candidate = {
                "terminals": [pin, peer],
                "connection": cable,
                "evidence": evidence,
            }
            if len(source["connections"]) != 1 or ports[peer]["connections"] != [
                {"connection": cable, "peer": pin}
            ]:
                missing.append({**candidate, "facts": ["unambiguous point-to-point endpoints"]})
                continue
            if offline(cable):
                rejected.append({**candidate, "reason": "connection disabled"})
                continue
            needed = {
                p: [f for f in fields if f not in evidence[p]]
                for p, fields in [
                    (pin, ("supported_bps", "negotiated_bps")),
                    (peer, ("supported_bps", "negotiated_bps")),
                    (cable, ("supported_bps",)),
                ]
            }
            absent = {p: fields for p, fields in needed.items() if fields}
            if absent:
                missing.append({**candidate, "facts": absent})
                continue
            rate = evidence[pin]["negotiated_bps"]["value"]
            if (
                rate < min_bps
                or rate != evidence[peer]["negotiated_bps"]["value"]
                or any(rate not in facts["supported_bps"]["value"] for facts in evidence.values())
            ):
                rejected.append(
                    {
                        **candidate,
                        "reason": "endpoint and cable rates do not verify requested speed",
                    }
                )
                continue
            hosts = [p.partition(":")[0] for p in (pin, peer)]
            eligible.append(
                {
                    **candidate,
                    "hosts": [
                        {
                            "placement": h,
                            "name": model.facts(h).get("name", {}).get("value", h),
                        }
                        for h in hosts
                    ],
                    "verified_bps": rate,
                }
            )
    return {
        "outcome": "satisfied" if eligible else "unknown" if missing else "violated",
        "min_bps": min_bps,
        "eligible": eligible,
        "missing": missing,
        "rejected": rejected,
        "disabled": disabled,
    }
