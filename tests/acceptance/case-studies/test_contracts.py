from collections import Counter
from itertools import permutations
import json
import os
from pathlib import Path
import sys
import unittest

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT))
from examples.case_studies.ring_reduce import grouped_order, payload_trace, external_payload
from examples.case_studies.rack_aggregation import encode_counts, decode_counts, shuffle
from examples.case_studies.transpose import shared_rounds, access_analysis, emulate
from examples.machine_models import placements, topology, UnsupportedDefinition


class RingContracts(unittest.TestCase):
    def test_grouping_attains_global_minimum_on_small_domain_permutations(self):
        domains = [0, 1, 0, 2, 1, 2]
        cost = lambda order: sum(domains[order[i]] != domains[order[(i + 1) % len(order)]] for i in range(len(order)))
        self.assertEqual(cost(grouped_order(domains)), min(map(cost, permutations(range(6)))))
        self.assertEqual(cost(grouped_order(domains)), 3)

    def test_already_local_order_does_not_claim_cross_domain_improvement(self):
        domains = [0] * 8
        self.assertEqual(grouped_order(domains), list(range(8)))
        self.assertEqual(external_payload(payload_trace(list(range(8)), 257, 8, False), domains), 0)

    def test_chunking_counts_uneven_and_empty_chunks(self):
        for n in (1, 2, 3, 8):
            for length in (0, 1, 7, 8, 257):
                with self.subTest(n=n, length=length):
                    before = payload_trace(list(range(n)), length, 8, False)
                    after = payload_trace(list(range(n)), length, 8, True)
                    self.assertEqual(sum(m['bytes'] for m in before), n * (n - 1) * length * 8)
                    self.assertEqual(sum(m['bytes'] for m in after), 2 * (n - 1) * length * 8)


class AggregationContracts(unittest.TestCase):
    def test_encoding_round_trip_empty_unicode_and_large_unsigned_counts(self):
        for counts in (Counter(), Counter({'café': 5, '日本語': 7, '': 2}), Counter({'large': 2**64 - 1})):
            self.assertEqual(decode_counts(encode_counts(counts)), counts)

    def test_rack_combine_saves_payload_after_existing_map_side_combining(self):
        counts = [Counter({'alpha': 3, 'beta': 4}) for _ in range(4)]
        labels = ['rack0', 'rack0', 'rack1', 'rack1']
        before, bc = shuffle(counts, labels, ['rack0', 'rack1'], False)
        after, ac = shuffle(counts, labels, ['rack0', 'rack1'], True)
        self.assertEqual(before, after)
        self.assertEqual(ac['cross_rack_bytes'] * 2, bc['cross_rack_bytes'])
        self.assertGreater(ac['rack_stage_bytes'], 0)

    def test_unique_keys_and_single_rack_are_negative_controls(self):
        counts = [Counter({f'unique-{i}': 1}) for i in range(4)]
        for labels, racks in [(['a', 'a', 'b', 'b'], ['a', 'b']), (['a'] * 4, ['a'])]:
            before, bc = shuffle(counts, labels, racks, False)
            after, ac = shuffle(counts, labels, racks, True)
            self.assertEqual(before, after)
            self.assertEqual(ac['cross_rack_bytes'], bc['cross_rack_bytes'])


class TransposeContracts(unittest.TestCase):
    def test_broadcast_is_not_a_bank_conflict(self):
        self.assertEqual(shared_rounds([0] * 32, 4, 32), 1)
        self.assertEqual(shared_rounds([i * 128 for i in range(32)], 4, 32), 32)
        self.assertEqual(shared_rounds([i * 132 for i in range(32)], 4, 32), 1)

    def test_padding_selection_changes_with_hypothetical_bank_mapping(self):
        model = json.loads((ROOT / 'examples/case_studies/gpu_memory_model.json').read_text())
        self.assertEqual(access_analysis(model)['selected']['shared_stride'], 33)
        self.assertEqual(access_analysis({**model, 'shared_memory_banks': 33})['selected']['shared_stride'], 32)

    def test_rectangular_index_mapping_is_exact(self):
        import numpy as np
        array = np.arange(64 * 96, dtype=np.float32).reshape(64, 96)
        for padding in (True, False):
            np.testing.assert_array_equal(emulate(array, padding), array.T)

    def test_transpose_preserves_special_float_bit_patterns(self):
        import numpy as np
        array = np.resize(np.array([0, 0x80000000, 0x7FC12345, 0x7F800000], dtype=np.uint32), 32 * 32).view(np.float32).reshape(32, 32)
        for padding in (True, False):
            self.assertEqual(emulate(array, padding).tobytes(), array.T.tobytes())


class ModelReplay(unittest.TestCase):
    def test_passive_views_preserve_the_three_selected_model_scopes(self):
        fixtures = ROOT / 'examples/case_studies/fixtures'
        numa = json.loads((fixtures / 'numa.json').read_text())
        nvl = json.loads((fixtures / 'nvl.json').read_text())
        dc = json.loads((fixtures / 'datacenter.json').read_text())
        self.assertEqual(len(placements(numa)), 8)
        with self.assertRaisesRegex(UnsupportedDefinition, "GPU components were not captured"):
            topology(nvl)
        places = placements(dc)
        self.assertEqual(len(places), 192)
        self.assertEqual(len({rack for _, rack, _ in places}), 24)
        for path in fixtures.glob('*.json'):
            self.assertNotIn('/Users/', path.read_text())


@unittest.skipUnless(os.environ.get('MEMDEV_CASE_STUDY_SOURCES'), 'Provide reviewed upstream source manifest for minGPT checks')
class CachedInferenceContracts(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        import torch
        sources = json.loads(Path(os.environ['MEMDEV_CASE_STUDY_SOURCES']).read_text())
        source = next(s for s in sources if s['name'] == 'mingpt')
        sys.path.insert(0, source['path'])
        from mingpt.model import GPT
        torch.manual_seed(921)
        config = GPT.get_default_config()
        config.model_type = None
        config.n_layer, config.n_head, config.n_embd = 1, 2, 16
        config.vocab_size, config.block_size = 17, 16
        cls.model = GPT(config).double().eval()

    def test_cached_logits_match_multiple_prompt_and_batch_shapes(self):
        import torch
        from examples.case_studies.cached_inference import cached_forward
        with torch.no_grad():
            for batch in (1, 3):
                for prompt in (1, 5, 12):
                    tokens = torch.randint(0, 17, (batch, prompt + 2))
                    logits, cache = cached_forward(self.model, tokens[:, :prompt])
                    reference, _ = self.model(tokens[:, :prompt])
                    torch.testing.assert_close(logits, reference, rtol=1e-10, atol=1e-12)
                    for step in (1, 2):
                        logits, cache = cached_forward(self.model, tokens[:, prompt + step - 1:prompt + step], cache)
                        reference, _ = self.model(tokens[:, :prompt + step])
                        torch.testing.assert_close(logits[:, -1], reference[:, -1], rtol=1e-10, atol=1e-12)

    def test_rolling_window_rebuild_matches_actual_upstream_generation(self):
        import torch
        from examples.case_studies.cached_inference import generate_cached
        tokens = torch.randint(0, 17, (2, 15))
        reference = self.model.generate(tokens, 5)
        result, _, rebuilds = generate_cached(self.model, tokens, 5)
        torch.testing.assert_close(result, reference, rtol=0, atol=0)
        self.assertEqual(rebuilds, 3)

    def test_training_dropout_is_not_presented_as_supported_cache_semantics(self):
        import torch
        from examples.case_studies.cached_inference import cached_forward
        self.model.train()
        try:
            with self.assertRaises(ValueError):
                cached_forward(self.model, torch.zeros((1, 1), dtype=torch.long))
        finally:
            self.model.eval()


if __name__ == '__main__':
    unittest.main()
