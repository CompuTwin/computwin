"""Catalog and milestone attribution metadata for all E2E V1 test cases."""
from dataclasses import dataclass
from typing import Callable, Optional


@dataclass(frozen=True)
class CaseSpec:
    case_id: str
    tier: int
    features: tuple[str, ...]
    title: str
    requirement: str
    pending_milestone: Optional[str] = None
    cluster_gated: bool = False
    pending_reason: Optional[str] = None


class Registry:
    def __init__(self) -> None:
        self._specs: dict[str, CaseSpec] = {}
        self._funcs: dict[str, Callable[[], None]] = {}

    def register(
        self,
        case_id: str,
        tier: int,
        features: tuple[str, ...],
        title: str,
        requirement: str,
        pending_milestone: Optional[str] = None,
        cluster_gated: bool = False,
        pending_reason: Optional[str] = None,
    ) -> Callable[[Callable[[], None]], Callable[[], None]]:
        def decorator(fn: Callable[[], None]) -> Callable[[], None]:
            if case_id in self._specs:
                prev = self._funcs[case_id]
                if prev.__name__ == fn.__name__ and prev.__module__.split(".")[-1] == fn.__module__.split(".")[-1]:
                    return fn
                raise ValueError(f"duplicate case_id registered: {case_id}")
            self._specs[case_id] = CaseSpec(
                case_id=case_id,
                tier=tier,
                features=features,
                title=title,
                requirement=requirement,
                pending_milestone=pending_milestone,
                cluster_gated=cluster_gated,
                pending_reason=pending_reason,
            )
            self._funcs[case_id] = fn
            fn._e2e_case_id = case_id  # type: ignore[attr-defined]
            return fn

        return decorator

    def all_cases(self) -> list[tuple[CaseSpec, Callable[[], None]]]:
        return [(self._specs[k], self._funcs[k]) for k in self._specs]

    def get(self, case_id: str) -> tuple[CaseSpec, Callable[[], None]]:
        return self._specs[case_id], self._funcs[case_id]

    def summary_counts(self) -> dict[str, int]:
        by_tier = {1: 0, 2: 0, 3: 0, 4: 0}
        for spec in self._specs.values():
            by_tier[spec.tier] = by_tier.get(spec.tier, 0) + 1
        return {
            "total": len(self._specs),
            "tier1": by_tier[1],
            "tier2": by_tier[2],
            "tier3": by_tier[3],
            "tier4": by_tier[4],
        }


REGISTRY = Registry()
case = REGISTRY.register
