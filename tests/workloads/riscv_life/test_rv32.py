"""Hand-encoded ISA cases are independent of the backend decoder."""
import importlib.util
from pathlib import Path
import unittest

PATH = Path(__file__).resolve().parents[3] / 'examples/workloads/riscv-life/rv32.py'
spec = importlib.util.spec_from_file_location('rv32', PATH)
rv32 = importlib.util.module_from_spec(spec)
if PATH.exists():
    spec.loader.exec_module(rv32)


def image(*words):
    return b''.join(w.to_bytes(4, 'little') for w in words)


def imm(rd, rs, value, funct=0, op=0x13):
    return (value & 4095) << 20 | rs << 15 | funct << 12 | rd << 7 | op


def reg(rd, a, b, funct=0, top=0):
    return top << 25 | b << 20 | a << 15 | funct << 12 | rd << 7 | 0x33


def store(src, base, offset, funct=2):
    n = offset & 4095
    return (n >> 5) << 25 | src << 20 | base << 15 | funct << 12 | (n & 31) << 7 | 0x23


class InterpreterTests(unittest.TestCase):
    def chip(self, *words):
        self.assertTrue(hasattr(rv32, 'Chip'), 'functional RV32I backend missing')
        chip = rv32.Chip(1)
        chip.load_images([image(*words)])
        return chip

    def test_arithmetic_signed_shifts_wrap_and_x0(self):
        c = self.chip(imm(1, 0, -1), imm(0, 0, 123), imm(3, 1, 1),
                      imm(4, 1, 1, 5), imm(5, 1, 0x401, 5), imm(6, 1, 0, 2),
                      imm(7, 1, 1, 3), reg(8, 0, 1, top=32), reg(9, 1, 8, 7))
        result = c.run(9)
        self.assertEqual(c.cores[0].registers[:10], [0, 0xffffffff, 32768, 0,
                         0x7fffffff, 0xffffffff, 1, 0, 1, 1])
        self.assertEqual(result['reason'], 'budget')
        self.assertEqual(result['instructions'], 9)

    def test_load_store_widths_signed_and_holes(self):
        c = self.chip(imm(1, 0, 256), imm(3, 0, -128), store(3, 1, 0, 0),
                      imm(4, 1, 0, 0, 3), imm(5, 1, 0, 4, 3),
                      store(3, 1, 2, 1), imm(6, 1, 2, 1, 3), imm(7, 1, 2, 5, 3),
                      0x20000437, imm(9, 8, 0, 2, 3), store(3, 8, 0))
        c.run(11)
        self.assertEqual(c.read_bank(0, 256, 4), b'\x80\x00\x80\xff')
        self.assertEqual(c.cores[0].registers[4:8], [0xffffff80, 128, 0xffffff80, 65408])
        self.assertEqual(c.cores[0].registers[9], 0xdeadbeef)

    def test_jump_link_branch_and_auipc(self):
        c = self.chip(0x00000097, 0x008001ef, imm(4, 0, 99), imm(4, 0, 7),
                      0x00420463, imm(4, 0, 99), imm(5, 0, 33),
                      imm(6, 5, 0, 0, 0x67), imm(7, 0, 42))
        c.run(7)
        self.assertEqual(c.cores[0].registers[1], 0)
        self.assertEqual(c.cores[0].registers[3:8], [8, 7, 33, 32, 42])

    def test_traps(self):
        for instruction in (0, 0x02000033, 0x00000073, 0x00100073,
                            imm(1, 0, 2, 2, 3), store(1, 0, 1), 0x0020006f,
                            imm(1, 0, 0x201, 1), 0x0000100f):
            with self.subTest(hex(instruction)):
                c = self.chip(instruction)
                r = c.run(10)
                self.assertEqual(r['reason'], 'trap')
                self.assertIsNotNone(c.cores[0].trap)

    def test_counters_and_fence(self):
        c = self.chip(0x0000000f, 0xc00020f3, 0xc0202173, 0xc80021f3)
        c.run(4)
        self.assertEqual(c.cores[0].registers[1:4], [1, 3, 0])

    def test_instret_matches_picorv32_current_decode_and_high_word_carry(self):
        # Pinned RTL increments count_instr at decode, before reading the CSR.
        # A real 128-core RTL probe returns 1 for first-instruction rdinstret.
        c = self.chip(0xc02020f3)
        c.run(1)
        self.assertEqual(c.cores[0].registers[1], 1)
        c = self.chip(0xc82020f3)
        c.cores[0].instructions = 0xffffffff
        c.run(1)
        self.assertEqual(c.cores[0].registers[1], 1)

    def test_reset_reload_and_atomic_validation(self):
        c = self.chip(imm(1, 0, 7))
        c.write_bank(0, 100, b'abc')
        c.run(1)
        c.reset()
        self.assertEqual(c.read_bank(0, 100, 3), b'abc')
        self.assertEqual(c.cores[0].registers[1], 0)
        for invalid in ([], [b'a' * 32769], [object()]):
            with self.assertRaises((ValueError, TypeError)):
                c.load_images(invalid)
            self.assertEqual(c.read_bank(0, 100, 3), b'abc')
        c.load_images([image(imm(1, 0, 8))])
        self.assertEqual(c.read_bank(0, 100, 3), b'\0\0\0')
        for args in ((-1, 0, 1), (0, -1, 1), (0, 32768, 1)):
            with self.assertRaises(ValueError):
                c.read_bank(*args)

    def test_128_cores_remote_store_identity_status(self):
        self.assertTrue(hasattr(rv32, 'Chip'), 'functional RV32I backend missing')
        c = rv32.Chip()
        # Read ID/count, write one's ID into bank zero at ID*4+1024, complete.
        words = (0x100000b7, imm(3, 1, 16, 2, 3), imm(4, 1, 20, 2, 3),
                 imm(5, 3, 2, 1), imm(5, 5, 1024), store(3, 5, 0),
                 store(4, 1, 64), 0x0000006f)
        c.load_images([image(*words)] * 128)
        self.assertEqual(c.run(128)['reason'], 'budget')
        self.assertEqual(c.run(128 * 10)['reason'], 'complete')
        self.assertEqual([int.from_bytes(c.read_bank(0, 1024+i*4, 4), 'little')
                          for i in range(128)], list(range(128)))
        self.assertEqual([core.status for core in c.cores], [128]*128)

    def test_status_zero_is_not_completion_byte_store_replicates(self):
        c = self.chip(0x100000b7, store(0, 1, 64), imm(3, 0, 0x12), store(3, 1, 65, 0))
        self.assertEqual(c.run(2)['reason'], 'budget')
        self.assertEqual(c.run(2)['reason'], 'complete')
        self.assertEqual(c.cores[0].status, 0x12121212)

class AdditionalIsaTests(unittest.TestCase):
    chip = InterpreterTests.chip

    def test_all_register_operations(self):
        expected = {0: 0xfffffff9, 1: 0xfffffff0, 2: 1, 3: 0,
                    4: 0xfffffff9, 5: 0x7ffffffc, 6: 0xfffffff9, 7: 0}
        for funct, result in expected.items():
            with self.subTest(funct=funct):
                c = self.chip(imm(1, 0, -8), imm(3, 0, 1), reg(4, 1, 3, funct))
                c.run(3)
                self.assertEqual(c.cores[0].registers[4], result)
        c = self.chip(imm(1, 0, -8), imm(3, 0, 1), reg(4, 1, 3, 5, 32))
        c.run(3)
        self.assertEqual(c.cores[0].registers[4], 0xfffffffc)

    def test_branch_signed_unsigned_taken_and_untaken(self):
        for funct, take in ((0, False), (1, True), (4, True), (5, False), (6, False), (7, True)):
            with self.subTest(funct=funct):
                branch = (3 << 20) | (1 << 15) | (funct << 12) | (4 << 8) | 0x63
                c = self.chip(imm(1, 0, -1), imm(3, 0, 1), branch,
                              imm(4, 0, 10), imm(5, 0, 20))
                c.run(4)
                self.assertEqual(c.cores[0].registers[4:6], [0, 20] if take else [10, 0])

    def test_negative_branch_loop_and_address_wrap(self):
        c = self.chip(imm(1, 0, 3), imm(1, 1, -1), 0xfe009ee3, 0xfffff1b7,
                      imm(4, 3, -2048), imm(5, 0, -1), imm(6, 5, 1, 2, 3))
        c.run(11)
        self.assertEqual(c.cores[0].registers[1], 0)
        self.assertEqual(c.cores[0].registers[4], 0xffffe800)
        self.assertEqual(c.cores[0].registers[6], imm(1, 0, 3))

    def test_nonzero_core_keeps_running_until_whole_chip_complete(self):
        c = rv32.Chip(2)
        first = image(0x100000b7, imm(3, 0, 1), store(3, 1, 64),
                      store(3, 0, 1024), 0x0000006f)
        second = image(imm(0, 0, 0), imm(0, 0, 0), imm(0, 0, 0),
                       0x100000b7, imm(3, 0, 1), store(3, 1, 64))
        c.load_images([first, second])
        self.assertEqual(c.run(30)['reason'], 'complete')
        self.assertEqual(c.read_bank(0, 1024, 4), b'\1\0\0\0')

    def test_partitioned_budget_preserves_schedule(self):
        program = image(imm(1, 1, 1), 0xffdff06f)
        a, b = rv32.Chip(3), rv32.Chip(3)
        a.load_images([program]*3)
        b.load_images([program]*3)
        a.run(99)
        for _ in range(99):
            b.run(1)
        self.assertEqual([c.registers for c in a.cores], [c.registers for c in b.cores])
        self.assertEqual([c.instructions for c in a.cores], [33]*3)


if __name__ == '__main__':
    unittest.main()
