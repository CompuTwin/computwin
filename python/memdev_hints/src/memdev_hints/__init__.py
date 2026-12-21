"""Declarative architecture hints with no scheduling or observation behavior.

The editor extracts supported source forms statically. Importing this optional
runtime package is not part of static extraction.
"""

from dataclasses import dataclass
from types import FunctionType, MappingProxyType, MethodType
from typing import Any, Callable, Literal, Mapping, TypeVar, cast

__all__ = ["PreferMemory", "Workload", "get_workloads", "workload"]
__version__ = "0.1.0"

Access = Literal["sequential", "random", "unspecified"]
Objective = Literal["throughput", "latency", "unspecified"]
_F = TypeVar("_F", bound=Callable[..., Any])
_UNSET = object()
_ATTRIBUTE = "__memdev_workloads__"
# The frozen Identifier schema uses ECMAScript \S, whose whitespace set differs
# from Python's str.isspace()/re: notably U+FEFF, U+0085 and U+001C..U+001F.
_WHITESPACE = frozenset(
    "\t\n\v\f\r \u00a0\u1680\u2000\u2001\u2002\u2003\u2004\u2005\u2006"
    "\u2007\u2008\u2009\u200a\u2028\u2029\u202f\u205f\u3000\ufeff"
)


def _string(value: object, name: str) -> str:
    # Do not coerce objects or invoke custom string-subclass methods.
    if type(value) is not str:
        raise TypeError(f"{name} must be a plain string")
    return value


def _role(value: object, name: str) -> str:
    text = _string(value, name)
    if not any(character not in _WHITESPACE for character in text):
        raise ValueError(f"{name} must contain a non-whitespace character")
    return text


def _choice(value: object, name: str, choices: tuple[str, ...]) -> str:
    text = _string(value, name)
    if text not in choices:
        raise ValueError(f"unsupported {name}: {text!r}")
    return text


@dataclass(frozen=True, slots=True)
class PreferMemory:
    """An immutable memory-role preference for typing.Annotated metadata."""

    role: str

    def __post_init__(self) -> None:
        _role(self.role, "role")

    def to_intent(self) -> Mapping[str, str]:
        return MappingProxyType({"memory_role": self.role})


@dataclass(frozen=True, slots=True)
class Workload:
    """One immutable declaration; omitted fields remain None in this value.

    This value does not resolve roles, merge declarations or inspect annotations.
    The supported source decorator is workload(...).
    """

    target: str | None = None
    access: Access | None = None
    objective: Objective | None = None

    def __post_init__(self) -> None:
        if self.target is None and self.access is None and self.objective is None:
            raise ValueError("a workload declaration needs at least one intent field")
        if self.target is not None:
            _role(self.target, "target")
        if self.access is not None:
            _choice(self.access, "access", ("sequential", "random", "unspecified"))
        if self.objective is not None:
            _choice(self.objective, "objective", ("throughput", "latency", "unspecified"))

    def to_intent(self) -> Mapping[str, str]:
        return MappingProxyType({
            name: value for name, value in (
                ("target_role", self.target), ("access", self.access),
                ("objective", self.objective),
            ) if value is not None
        })


def _function(function: object) -> FunctionType:
    if type(function) is MethodType:
        function = function.__func__
    if type(function) is not FunctionType:
        raise TypeError("workload metadata requires a Python function or bound Python method")
    return function


def get_workloads(function: Callable[..., Any]) -> tuple[Workload, ...]:
    """Read immutable declarations without evaluating annotations or type hints."""
    values = _function(function).__dict__.get(_ATTRIBUTE, ())
    if type(values) is not tuple or any(type(value) is not Workload for value in values):
        raise TypeError(f"{_ATTRIBUTE} contains incompatible metadata")
    return values


def workload(
    *,
    target: str = cast(str, _UNSET),
    access: Access = cast(Access, _UNSET),
    objective: Objective = cast(Objective, _UNSET),
) -> Callable[[_F], _F]:
    """Attach one declaration and return the exact original Python callable.

    Omission is distinct from explicit None. Stacked decorators retain every
    valid declaration, outermost first; conflicting values remain available for
    static diagnostics instead of becoming a last-writer-wins effective value.
    Place workload beneath classmethod/staticmethod, where it receives a function.
    """
    if target is not _UNSET:
        _role(target, "target")
    if access is not _UNSET:
        _choice(access, "access", ("sequential", "random", "unspecified"))
    if objective is not _UNSET:
        _choice(objective, "objective", ("throughput", "latency", "unspecified"))
    metadata = Workload(
        target=None if target is _UNSET else target,
        access=None if access is _UNSET else access,
        objective=None if objective is _UNSET else objective,
    )

    def decorate(function: _F) -> _F:
        target_function = _function(function)
        existing = get_workloads(function)
        target_function.__dict__[_ATTRIBUTE] = (metadata, *existing)
        return function

    return decorate
