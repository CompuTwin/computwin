// Compare full-register vector loads starting at word 0. See HR-0004F, table 5-1.
import { pathToFileURL } from "node:url";
import { TargetSessionClient } from "@memdev/core/target-client";

const [graph, ...args] = process.argv.slice(2);
if (!graph) throw new Error("usage: node stride.mjs PATH.graph [word-stride ...]");
const strides = args.length ? args.map(Number) : [1, 4, 8, 16, 17];

async function inventory() {
  const client = await TargetSessionClient.connect({
    command: process.env.COMPUTWIN_BINARY || "computwin",
  });
  async function call(name, params) {
    const reply = await client.call(name, { contract_version: 1, ...params });
    if (reply.status !== "ok") throw new Error(reply.error.message);
    return reply;
  }
  try {
    const { snapshot } = await call("computwin_resolve_machine", {
      source_uri: pathToFileURL(graph).href,
    });
    const banks = [];
    const vectors = [];
    let cursor;
    do {
      const page = await call("computwin_list_components", {
        snapshot, kinds: ["internal_component"], owner_path: "machine",
        page_size: 500, include_properties: true,
        properties: ["specification_id", "capacity_bytes"],
        ...(cursor ? { cursor } : {}),
      });
      for (const { properties } of page.items) {
        const spec = properties.specification_id;
        if (spec.state !== "known") throw new Error("incomplete machine inventory");
        const bytes = properties.capacity_bytes;
        if (spec.value === "cray1.bank.v1") banks.push(Number(bytes.value));
        if (spec.value === "cray1.v.v1") vectors.push(Number(bytes.value));
      }
      cursor = page.next_cursor;
    } while (cursor);
    if (![8, 16].includes(banks.length) || banks.some(b => b !== 65536 * 8) ||
        vectors.length !== 8 || vectors.some(v => v !== 64 * 8)) {
      throw new Error("expected the CRAY-1 full-bank and 64-element vector configuration");
    }
    return {
      snapshot: snapshot.fingerprint, banks: banks.length,
      words: banks.length * banks[0] / 8, elements: vectors[0] / 8,
    };
  } finally {
    await client.close();
  }
}

const model = await inventory();
const loads = strides.map(stride => {
  if (!Number.isSafeInteger(stride) || stride < 1 || (model.elements - 1) * stride >= model.words) {
    throw new Error("choose a positive word stride that keeps the vector in memory");
  }
  // A bank accepts another reference after four 12.5 ns clock periods.
  const sequence = Array.from({ length: model.elements }, (_, i) => (stride * i) % model.banks);
  const period = new Set(sequence).size;
  const clocks = Math.max(1, 4 / period);
  return {
    word_stride: stride, bank_cycle: sequence.slice(0, period),
    clocks_per_word: clocks, peak_MB_per_s: 8 * 1000 / (12.5 * clocks),
  };
});
console.log(JSON.stringify({ ...model, loads }, null, 2));
