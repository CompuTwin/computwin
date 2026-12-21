import {
  ObservationStore, ObservationJsonlReader, ObservationFile,
  type SelectObservationsInput,
} from "../src/index.js";

function checkedHistory(json: string, current: SelectObservationsInput): void {
  const store = new ObservationStore();
  const record = store.appendJson(json);
  // @ts-expect-error Stored records cannot be rebound to another source.
  record.record.subject.source_sha256 = "changed";
  // @ts-expect-error Limits cannot change after construction.
  store.limits = { maxRecords: 1000 };
  const selection = store.select(current);
  // @ts-expect-error A query snapshot cannot silently become current for a different build.
  selection.current.buildFingerprint = "changed";
  // @ts-expect-error A consumer cannot remove provenance from the immutable selection.
  selection.records.pop();
  if (selection.records[0]?.binding.state === "unverified") {
    // @ts-expect-error A producer assertion is not an observed placement result.
    selection.records[0].binding.state = "observed";
  }
  const reader = new ObservationJsonlReader(store);
  // @ts-expect-error Streaming ingestion consumes bytes with explicit UTF-8 validation.
  reader.append(json);
}
void checkedHistory;

async function checkedFile(file: ObservationFile): Promise<void> {
  const result = await file.poll();
  // @ts-expect-error Captured input accounting is immutable.
  result.status.consumedBytes = 0;
  await file.close({ finish: true });
}
void checkedFile;
