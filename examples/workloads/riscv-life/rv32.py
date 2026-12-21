"""Deterministic instruction-level mesh128 backend, version 1.

SRAM and CPU MMIO follow mesh_node.v. Network delivery is immediate and cores
run round-robin; there are no modeled cycles, contention, or physical metrics.
The cycle/time CSR aliases return functional retired-instruction counts.
The instret aliases include the current decode, matching pinned PicoRV32 RTL.
Uninitialized registers/SRAM are deterministically zero (RTL leaves them unknown).
Completion is a host policy: stop the whole chip once every status is nonzero.
Individual cores continue executing until then; firmware must park after status.
Artifact identity must be validated by the caller before load_images.
"""

MASK = 0xffffffff
BACKEND_VERSION = 'computwin-rv32-functional-v1'


def signed(value, bits=32):
    return (value & ((1 << (bits - 1)) - 1)) - (value & (1 << (bits - 1)))


class Core:
    def __init__(self, index, bank_bytes):
        self.registers = [0] * 32
        self.registers[2] = (index + 1) * bank_bytes
        self.pc = index * bank_bytes
        self.status = 0
        self.instructions = 0
        self.trap = None


class CpuTrap(Exception):
    pass


class Chip:
    def __init__(self, core_count=128, bank_bytes=32768):
        if type(core_count) is not int or not 1 <= core_count <= 128:
            raise ValueError('core count must be between 1 and 128')
        if type(bank_bytes) is not int or bank_bytes != 32768:
            raise ValueError('mesh SRAM banks must be 32768 bytes')
        self.core_count = core_count
        self.bank_bytes = bank_bytes
        self.memory = bytearray(core_count * bank_bytes)
        self.running = False
        self.reset()

    def _stopped(self):
        if self.running:
            raise RuntimeError('host memory/reset access requires stopped execution')

    def reset(self):
        """Reset CPU/status, preserving SRAM, as required between launches."""
        self._stopped()
        self.cores = [Core(i, self.bank_bytes) for i in range(self.core_count)]
        self._next_core = 0

    def load_images(self, images):
        """Validate every image before replacing all SRAM and resetting CPUs."""
        self._stopped()
        if not isinstance(images, (list, tuple)) or len(images) != self.core_count:
            raise ValueError('exactly one binary per core is required')
        if any(not isinstance(blob, bytes) for blob in images):
            raise TypeError('images must be immutable bytes')
        if any(not blob or len(blob) > self.bank_bytes for blob in images):
            raise ValueError('empty or oversized firmware image')
        memory = bytearray(len(self.memory))
        for i, blob in enumerate(images):
            start = i * self.bank_bytes
            memory[start:start + len(blob)] = blob
        self.memory = memory
        self.reset()

    def _range(self, bank, offset, length):
        self._stopped()
        if (any(type(n) is not int for n in (bank, offset, length))
                or not 0 <= bank < self.core_count or offset < 0 or length < 0
                or offset + length > self.bank_bytes):
            raise ValueError('host access outside declared SRAM bank')
        return bank * self.bank_bytes + offset

    def read_bank(self, bank, offset, length):
        start = self._range(bank, offset, length)
        return bytes(self.memory[start:start + length])

    def write_bank(self, bank, offset, data):
        if not isinstance(data, bytes):
            raise TypeError('bank data must be bytes')
        start = self._range(bank, offset, len(data))
        self.memory[start:start + len(data)] = data

    def _read(self, core, address, width):
        if address % width:
            raise CpuTrap('misaligned load/fetch')
        if address < len(self.memory):
            return int.from_bytes(self.memory[address:address + width], 'little')
        aligned = address & ~3
        value = {0x10000010: self.cores.index(core), 0x10000014: self.core_count,
                 0x10000040: core.status}.get(aligned, 0xdeadbeef)
        return (value >> ((address & 3) * 8)) & ((1 << (width * 8)) - 1)

    def _write(self, core, address, width, value):
        if address % width:
            raise CpuTrap('misaligned store')
        value &= (1 << (width * 8)) - 1
        if address < len(self.memory):
            self.memory[address:address + width] = value.to_bytes(width, 'little')
        elif address & ~3 == 0x10000040:
            # PicoRV32 replicates SB/SH bus data; mesh status ignores strobes.
            core.status = int.from_bytes(value.to_bytes(width, 'little') * (4 // width), 'little')

    def _step(self, core):
        pc, r = core.pc, core.registers
        ins = self._read(core, pc, 4)
        op, rd, f, a, b, top = ins & 127, ins >> 7 & 31, ins >> 12 & 7, ins >> 15 & 31, ins >> 20 & 31, ins >> 25
        x, y = r[a], r[b]
        immediate = signed(ins >> 20, 12)
        next_pc, value = (pc + 4) & MASK, None
        if op == 0x37:  # LUI
            value = ins & 0xfffff000
        elif op == 0x17:  # AUIPC
            value = pc + (ins & 0xfffff000)
        elif op == 0x6f:
            offset = ((ins >> 31) << 20 | (ins >> 12 & 255) << 12
                      | (ins >> 20 & 1) << 11 | (ins >> 21 & 1023) << 1)
            next_pc, value = (pc + signed(offset, 21)) & MASK, pc + 4
        elif op == 0x67 and f == 0:
            next_pc, value = (x + immediate) & MASK & ~1, pc + 4
        elif op == 0x63 and f in (0, 1, 4, 5, 6, 7):
            offset = ((ins >> 31) << 12 | (ins >> 7 & 1) << 11
                      | (ins >> 25 & 63) << 5 | (ins >> 8 & 15) << 1)
            taken = {0: x == y, 1: x != y, 4: signed(x) < signed(y),
                     5: signed(x) >= signed(y), 6: x < y, 7: x >= y}[f]
            if taken:
                next_pc = (pc + signed(offset, 13)) & MASK
        elif op == 3 and f in (0, 1, 2, 4, 5):
            width = 1 << (f & 3)
            value = self._read(core, (x + immediate) & MASK, width)
            if f < 4:
                value = signed(value, width * 8)
        elif op == 0x23 and f in (0, 1, 2):
            offset = signed((ins >> 25) << 5 | (ins >> 7 & 31), 12)
            self._write(core, (x + offset) & MASK, 1 << f, y)
        elif op in (0x13, 0x33):
            operand = immediate & MASK if op == 0x13 else y
            if op == 0x33 and top not in (0, 32):
                raise CpuTrap('illegal register instruction')
            if op == 0x33 and top == 32 and f not in (0, 5):
                raise CpuTrap('illegal register instruction')
            if f == 0:
                value = x - operand if op == 0x33 and top == 32 else x + operand
            elif f == 1:
                if top and op == 0x13:
                    raise CpuTrap('illegal immediate shift')
                value = x << (operand & 31)
            elif f == 2:
                value = int(signed(x) < signed(operand))
            elif f == 3:
                value = int(x < operand)
            elif f == 4:
                value = x ^ operand
            elif f == 5:
                if top not in (0, 32):
                    raise CpuTrap('illegal shift')
                value = (signed(x) if top == 32 else x) >> (operand & 31)
            elif f == 6:
                value = x | operand
            elif f == 7:
                value = x & operand
        elif op == 0x0f and f == 0:
            pass  # All memory operations are already sequentially consistent.
        elif op == 0x73 and f == 2 and a == 0 and ins >> 20 in (0xc00, 0xc01, 0xc02, 0xc80, 0xc81, 0xc82):
            csr = ins >> 20
            # PicoRV32 increments count_instr at decode before CSR execution.
            count = core.instructions + int(csr in (0xc02, 0xc82))
            value = count >> (32 if csr & 0x80 else 0)
        else:
            raise CpuTrap(f'illegal instruction 0x{ins:08x}')
        if next_pc & 3:
            raise CpuTrap('misaligned instruction target')
        if rd and value is not None:
            r[rd] = value & MASK
        r[0] = 0
        core.pc = next_pc
        core.instructions += 1

    def run(self, max_instructions):
        """Run at most this many total instructions, preserving scheduler position.

        Return reason (complete/trap/budget), retired count for this call, total
        retired counts per core, statuses, and explicit functional scope.
        """
        self._stopped()
        if type(max_instructions) is not int or max_instructions < 0:
            raise ValueError('instruction budget must be a nonnegative integer')
        retired, reason = 0, 'budget'
        self.running = True
        try:
            while True:
                if any(c.trap is not None for c in self.cores):
                    reason = 'trap'
                    break
                if all(c.status != 0 for c in self.cores):
                    reason = 'complete'
                    break
                if retired == max_instructions:
                    break
                core = self.cores[self._next_core]
                self._next_core = (self._next_core + 1) % self.core_count
                try:
                    self._step(core)
                except CpuTrap as error:
                    core.trap = f'pc=0x{core.pc:08x}: {error}'
                    continue
                retired += 1
        finally:
            self.running = False
        return {'backend': BACKEND_VERSION, 'scope': 'functional; not cycle accurate',
                'reason': reason, 'instructions': retired,
                'per_core_instructions': [c.instructions for c in self.cores],
                'statuses': [c.status for c in self.cores],
                'traps': [c.trap for c in self.cores]}
