"""Nominal CPU aggregation with inert architecture intent."""
from typing import Annotated
from memdev_hints import PreferMemory, workload


@workload(target="worker", access="sequential", objective="throughput")
def sum_squares(samples: Annotated[list[int], PreferMemory("memory")]) -> int:
    return sum(value * value for value in samples)


if __name__ == '__main__':
    samples = list(range(1003))
    result = sum_squares(samples)
    assert result == 1003 * 1002 * 2005 // 6
    print(result)
