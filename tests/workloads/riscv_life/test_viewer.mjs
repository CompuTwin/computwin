import assert from 'node:assert/strict';
import { admitRecording } from '../../../examples/workloads/riscv-life/view.mjs';

const recording = {
  format: 'computwin.riscv-life-run.v1',
  chips: [{ cores: [{ hart: 0 }], row: 'row-opaque', hall: 'hall-opaque' }],
  switches: [{ owner: 'switch-opaque', tier: 'spine', row: 'network-row', hall: 'hall-opaque', rack: 'rack-opaque' }],
  tiles: [{ identity: 'tile', chip_index: 0, hart: 0, x: 0, y: 0, width: 2, height: 2 }],
  initial_grid: [[0, 1], [1, 0]],
  generations: [{ generation: 1, correctness: 'exact', grid: [[0, 0], [0, 0]] }],
};
assert.equal(admitRecording(recording), recording);
for (const found of ['computwin.riscv-life-run.v2', 'racktwin.riscv-life-run.v1', '', undefined]) {
  assert.throws(
    () => admitRecording({ ...recording, format: found }),
    (error) => error.message === `unsupported recording format: found ${found}, accepted computwin.riscv-life-run.v1`,
  );
}
assert.throws(() => admitRecording(undefined), /unsupported recording format: found undefined, accepted computwin.riscv-life-run.v1/);
assert.throws(() => admitRecording({ ...recording, switches: [{ ...recording.switches[0], tier: 'invented' }] }), /switch/);
assert.throws(() => admitRecording({ ...recording, switches: [recording.switches[0], recording.switches[0]] }), /switch/);
assert.throws(() => admitRecording({ ...recording, tiles: [recording.tiles[0], { ...recording.tiles[0], identity: 'overlap' }] }), /Overlapping/);
console.log('Viewer admission: v1 accepted, other formats, invalid switch and overlap rejected');
