import { decodeContract, type MemdevObservationEnvelope, type MemdevObservationCLayout, type MemdevObservationCFieldBytes } from "../src/index.js";

function checkedRecord(json: string): MemdevObservationEnvelope {
  const record = decodeContract("https://computwin.invalid/contracts/memdev/observations/v1/envelope.schema.json", json);
  if (record.payload.kind === "c_layout") {
    const layout: MemdevObservationCLayout = record.payload;
    // @ts-expect-error Native byte counts cannot silently round through a JSON number.
    layout.byte_size = 12;
    // @ts-expect-error Pointer layouts have no integer scalar meaning in v1.
    layout.fields[0]!.scalar.kind = "pointer";
  } else {
    const sample: MemdevObservationCFieldBytes = record.payload;
    // @ts-expect-error An address has explicit process-virtual scope.
    sample.process_address = "0x1234";
  }
  // @ts-expect-error Sequences preserve unsigned 64-bit values as decimal text.
  record.sequence = 9007199254740993;
  return record;
}
void checkedRecord;
