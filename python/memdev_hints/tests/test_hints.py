from __future__ import annotations

import asyncio
from dataclasses import FrozenInstanceError
import inspect
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from typing import Annotated, get_args

from memdev_hints import PreferMemory, Workload, get_workloads, workload

FIXTURES = json.loads((Path(__file__).parent / "fixtures" / "metadata.json").read_text())


class HintTests(unittest.TestCase):
    def test_shared_valid_and_invalid_metadata_values(self):
        for case in FIXTURES["cases"]:
            with self.subTest(case=case["id"]):
                def function():
                    return "unchanged"
                if case["valid"]:
                    if case["form"] == "workload":
                        self.assertIs(workload(**case["arguments"])(function), function)
                        value = get_workloads(function)[0]
                    else:
                        value = PreferMemory(**case["arguments"])
                    self.assertEqual(dict(value.to_intent()), case["intent"])
                else:
                    error = {"TypeError": TypeError, "ValueError": ValueError}[case["error"]]
                    with self.assertRaises(error):
                        if case["form"] == "workload":
                            workload(**case["arguments"])(function)
                        else:
                            PreferMemory(**case["arguments"])
                    self.assertEqual(get_workloads(function), ())

    def test_sync_callable_identity_signature_defaults_annotations_and_results(self):
        calls = []
        def function(value: int, /, extra: int = 4, *, scale: int = 2) -> int:
            """Original documentation."""
            calls.append(value)
            return (value + extra) * scale
        signature, defaults, annotations, dictionary = inspect.signature(function), function.__defaults__, function.__annotations__, dict(function.__dict__)
        decorated = workload(target="worker", access="random")(function)
        self.assertIs(decorated, function)
        self.assertEqual(calls, [])
        self.assertEqual(inspect.signature(decorated), signature)
        self.assertIs(decorated.__defaults__, defaults)
        self.assertIs(decorated.__annotations__, annotations)
        self.assertEqual(decorated.__doc__, "Original documentation.")
        self.assertFalse(hasattr(decorated, "__wrapped__"))
        self.assertEqual(set(decorated.__dict__) - set(dictionary), {"__memdev_workloads__"})
        self.assertEqual(decorated(3, scale=5), 35)
        self.assertEqual(calls, [3])

    def test_sync_exception_is_the_same_object(self):
        error = RuntimeError("original exception")
        def function():
            raise error
        decorated = workload(objective="latency")(function)
        with self.assertRaises(RuntimeError) as raised:
            decorated()
        self.assertIs(raised.exception, error)

    def test_async_identity_classification_results_and_exception(self):
        calls = []
        error = LookupError("async error")
        async def function(value):
            calls.append(value)
            if value < 0:
                raise error
            await asyncio.sleep(0)
            return value + 1
        decorated = workload(target="worker")(function)
        self.assertIs(decorated, function)
        self.assertTrue(inspect.iscoroutinefunction(decorated))
        self.assertEqual(calls, [])
        self.assertEqual(asyncio.run(decorated(5)), 6)
        with self.assertRaises(LookupError) as raised:
            asyncio.run(decorated(-1))
        self.assertIs(raised.exception, error)
        self.assertEqual(calls, [5, -1])

    def test_generator_and_async_generator_behavior_is_preserved(self):
        def numbers():
            yield 1
            yield 2
        async def async_numbers():
            yield 3
        self.assertIs(workload(access="sequential")(numbers), numbers)
        self.assertIs(workload(access="sequential")(async_numbers), async_numbers)
        self.assertTrue(inspect.isgeneratorfunction(numbers))
        self.assertTrue(inspect.isasyncgenfunction(async_numbers))
        self.assertEqual(list(numbers()), [1, 2])
        async def collect():
            return [value async for value in async_numbers()]
        self.assertEqual(asyncio.run(collect()), [3])

    def test_methods_and_normal_descriptor_order(self):
        class Example:
            @workload(target="worker")
            def ordinary(self, value):
                return value + 1

            @classmethod
            @workload(access="random")
            def classified(cls):
                return cls

            @staticmethod
            @workload(objective="latency")
            def static(value):
                return value * 2
        instance = Example()
        self.assertEqual(instance.ordinary(4), 5)
        self.assertIs(Example.classified(), Example)
        self.assertEqual(Example.static(3), 6)
        self.assertEqual(get_workloads(instance.ordinary)[0].target, "worker")
        self.assertEqual(get_workloads(Example.classified)[0].access, "random")
        self.assertEqual(get_workloads(Example.static)[0].objective, "latency")
        bound = instance.ordinary
        self.assertIs(workload(objective="throughput")(bound), bound)
        self.assertEqual(len(get_workloads(Example.ordinary)), 2)

    def test_unsupported_callables_are_not_invoked_or_modified(self):
        class CallableObject:
            def __call__(self):
                raise AssertionError("must never call target")
        def function():
            return 1
        decorator = workload(target="worker")
        for value in [len, CallableObject(), classmethod(function), staticmethod(function), None, 1]:
            with self.subTest(value=type(value).__name__), self.assertRaises(TypeError):
                decorator(value)
        self.assertEqual(get_workloads(function), ())

    def test_values_and_normalized_maps_are_immutable_and_hashable(self):
        for value, field in [(PreferMemory("memory"), "role"), (Workload(target="worker"), "target")]:
            with self.assertRaises(FrozenInstanceError):
                setattr(value, field, "changed")
            with self.assertRaises(FrozenInstanceError):
                delattr(value, field)
            self.assertFalse(hasattr(value, "__dict__"))
            self.assertEqual(len({value, value}), 1)
            result = value.to_intent()
            with self.assertRaises(TypeError):
                result["target_role"] = "changed"

    def test_annotated_metadata_leaves_underlying_type_and_other_metadata_intact(self):
        hint = PreferMemory("host_memory")
        annotation = Annotated[list[float], "unrelated metadata", hint]
        args = get_args(annotation)
        self.assertEqual(args[0], list[float])
        self.assertEqual(args[1], "unrelated metadata")
        self.assertIs(args[2], hint)
        self.assertEqual(sum([1.0, 2.0, 3.0]), 6.0)

    def test_omitted_fields_do_not_become_unspecified_defaults(self):
        hint = Workload(target="worker")
        self.assertIsNone(hint.access)
        self.assertIsNone(hint.objective)
        self.assertEqual(dict(hint.to_intent()), {"target_role": "worker"})
        explicit = Workload(access="unspecified")
        self.assertEqual(dict(explicit.to_intent()), {"access": "unspecified"})
        with self.assertRaises(ValueError):
            Workload()

    def test_stacked_decorators_retain_identical_and_conflicting_values(self):
        for case in FIXTURES["duplicates"]:
            with self.subTest(case=case["id"]):
                def function():
                    return 7
                original = function
                for arguments in reversed(case["declarations"]):
                    function = workload(**arguments)(function)
                self.assertIs(function, original)
                self.assertEqual(function(), 7)
                actual = [dict(hint.to_intent()) for hint in get_workloads(function)]
                expected = [{("target_role" if name == "target" else name): value for name, value in arguments.items()} for arguments in case["declarations"]]
                self.assertEqual(actual, expected)
                self.assertIsInstance(get_workloads(function), tuple)

    def test_reusing_a_decorator_does_not_share_mutable_function_state(self):
        decorate = workload(target="worker")
        def first(): pass
        def second(): pass
        decorate(first)
        decorate(second)
        workload(access="random")(first)
        self.assertEqual(len(get_workloads(first)), 2)
        self.assertEqual(len(get_workloads(second)), 1)

    def test_invalid_decoration_is_atomic_and_preserves_existing_metadata(self):
        def function(): pass
        workload(target="worker")(function)
        before = get_workloads(function)
        with self.assertRaises(ValueError):
            workload(access="not-supported")(function)
        self.assertIs(get_workloads(function), before)
        function.__memdev_workloads__ = ["foreign metadata"]
        before = function.__memdev_workloads__
        with self.assertRaises(TypeError):
            workload(target="other")(function)
        self.assertIs(function.__memdev_workloads__, before)
        with self.assertRaises(TypeError):
            get_workloads(function)

    def test_no_string_coercion_or_subclass_callbacks(self):
        class Poison(str):
            def __str__(self): raise AssertionError("string coercion")
            def __iter__(self): raise AssertionError("string iteration")
            def __eq__(self, other): raise AssertionError("string comparison")
        for value in [Poison("worker"), object(), [], {}, False]:
            with self.subTest(value=type(value).__name__):
                with self.assertRaises(TypeError): PreferMemory(value)
                with self.assertRaises(TypeError): workload(target=value)
                with self.assertRaises(TypeError): workload(access=value)

    def test_positional_and_explicit_none_workload_arguments_are_invalid(self):
        with self.assertRaises(TypeError): workload("worker")
        for field in ["target", "access", "objective"]:
            with self.subTest(field=field), self.assertRaises(TypeError):
                workload(**{field: None})

    def test_annotation_expressions_are_never_evaluated(self):
        with tempfile.TemporaryDirectory() as directory:
            marker = Path(directory) / "annotation-executed"
            def function(value): return value
            expressions = {"value": f"__import__('pathlib').Path({str(marker)!r}).write_text('bad')"}
            function.__annotations__ = expressions
            self.assertIs(workload(target="worker")(function), function)
            get_workloads(function)
            self.assertIs(function.__annotations__, expressions)
            self.assertFalse(marker.exists())

    def test_identifier_whitespace_matches_ecmascript_contract(self):
        whitespace = "\t\n\v\f\r \u00a0\u1680\u2000\u2001\u2002\u2003\u2004\u2005\u2006\u2007\u2008\u2009\u200a\u2028\u2029\u202f\u205f\u3000\ufeff"
        for character in whitespace:
            with self.subTest(codepoint=ord(character)), self.assertRaises(ValueError):
                PreferMemory(character)
        for character in ["\u001c", "\u001d", "\u001e", "\u001f", "\u0085", "\u180e", "\u200b", "\0"]:
            self.assertEqual(PreferMemory(character).role, character)
        self.assertEqual(PreferMemory(" memory ").role, " memory ")

    def test_import_and_helpers_do_not_write_connect_spawn_or_read_machine_files(self):
        probe = Path(__file__).parent / "inert_probe.py"
        with tempfile.TemporaryDirectory() as directory:
            environment = {**os.environ, "PYTHONDONTWRITEBYTECODE": "1"}
            if "PYTHONPATH" in environment:
                environment["PYTHONPATH"] = os.pathsep.join(
                    str(Path(path or ".").resolve()) for path in environment["PYTHONPATH"].split(os.pathsep)
                )
            result = subprocess.run([sys.executable, "-B", str(probe)], cwd=directory,
                                    env=environment, capture_output=True, text=True, timeout=10)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertEqual(result.stdout.strip(), "inert helpers verified")
            for argument, message in [("--attempt-write", "helper attempted a file write"),
                                      ("--attempt-socket", "helper caused external effect: socket.__new__")]:
                with self.subTest(negative_control=argument):
                    rejected = subprocess.run([sys.executable, "-B", str(probe), argument], cwd=directory,
                                              env=environment, capture_output=True, text=True, timeout=10)
                    self.assertNotEqual(rejected.returncode, 0)
                    self.assertIn(message, rejected.stderr)
            self.assertEqual(list(Path(directory).iterdir()), [])


if __name__ == "__main__":
    unittest.main()
