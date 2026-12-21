import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { ContractError, decodeContract, validateContract, parseJson } from "../build/index.js";

const root = new URL("../../../", import.meta.url);
const read = path => JSON.parse(readFileSync(new URL(path, root), "utf8"));
const machineBase = "https://computwin.invalid/contracts/development/v1/";
const applicationBase = "https://computwin.invalid/contracts/memdev/v1/";
const corpora = [
  [machineBase, "contracts/development/v1/fixtures/cases.json"],
  [machineBase, "contracts/development/v1/fixtures/machine-tools.json"],
  [applicationBase, "contracts/memdev/v1/fixtures/cases.json"],
];
const cases = corpora.flatMap(([base, path]) => read(path).map(fixture => ({ ...fixture, reference: base + fixture.schema })));
const fixture = id => structuredClone(cases.find(item => item.id === id));
const machine = name => machineBase + name;
const application = name => applicationBase + name;
const failsAt = (stage, action) => assert.throws(action, error => error instanceof ContractError && error.stage === stage);

test("cable assemblies bind to canonical internal port paths", () => {
  for (const [component, path] of [[".", "board"], ["die/core", "board/die/core"]]) {
    const sample = fixture("connections-cable-assembly");
    const terminal = sample.value.items[0].terminals[0];
    terminal.bind_port = { kind: "internal_port", owner_path: "board", component_id: component, port: "x/y.ä$" };
    terminal.bind_port_path = path + "/x%2Fy%2E%C3%A4$";
    validateContract(sample.reference, sample.value, sample.context);
    terminal.bind_port_path = path + "/y";
    failsAt("semantic", () => validateContract(sample.reference, sample.value, sample.context));
  }
});

test("memdev manifest version 1 is read and any other version is rejected", () => {
  const sample = fixture("manifest-no-bindings");
  assert.equal(validateContract(sample.reference, sample.value, sample.context).version, 1);
  for (const version of [0, 2, 7]) failsAt("schema", () => validateContract(sample.reference, { ...sample.value, version }, sample.context));
});

test("memdev code-context contract_version 1 is accepted and any other version is rejected", () => {
  const reference = application("code-context.request.schema.json");
  assert.equal(decodeContract(reference, '{"contract_version":1,"source_uri":"file:///a.c"}').contract_version, 1);
  for (const version of [0, 2, 7]) failsAt("schema", () => decodeContract(reference, `{"contract_version":${version},"source_uri":"file:///a.c"}`));
});

test("development contract_version 1 is accepted and any other version is rejected", () => {
  const current = machine("capabilities.request.schema.json");
  assert.equal(decodeContract(current, '{"contract_version":1}').contract_version, 1);
  for (const version of [0, 2, 7]) failsAt("schema", () => decodeContract(current, `{"contract_version":${version}}`));
  // Another version of the bundle is not in the schema allowlist.
  failsAt("schema", () => decodeContract("https://computwin.invalid/contracts/development/v2/capabilities.request.schema.json", '{"contract_version":2}'));
});

test("raw JSON Pointer extraction preserves tokens and escaped object keys", () => {
  const raw = String.raw` {"result":{"a/b~c":[1.00000000000000000001,{"01":false,"":null}],"__proto__":"data"}} `;
  const parsed = parseJson(raw);
  assert.equal(parsed.rawAt("/result/a~1b~0c/0"), "1.00000000000000000001");
  assert.equal(parsed.rawAt("/result/a~1b~0c/1/01"), "false");
  assert.equal(parsed.rawAt("/result/a~1b~0c/1/"), "null");
  assert.equal(parsed.rawAt("/result/__proto__"), '"data"');
  assert.equal(parsed.rawAt(""), raw.trim());
  for (const path of ["/missing", "/result/a~1b~0c/00", "/result/a~1b~0c/5", "/result/__proto__/a"]) assert.equal(parsed.rawAt(path), undefined);
  for (const path of ["result", "/a~2b", "/a~"]) failsAt("context", () => parsed.rawAt(path));
});

test("production decoder agrees with every independent fixture and failure layer", () => {
  let count = 0;
  for (const [base, path] of corpora) {
    for (const fixture of read(path)) {
      const raw = fixture.json ?? JSON.stringify(fixture.value);
      let error;
      try {
        const { resource_policy: resourcePolicy, ...context } = fixture.context ?? {};
        decodeContract(base + fixture.schema, raw, resourcePolicy === undefined ? context : { ...context, resourcePolicy });
      } catch (caught) {
        error = caught;
      }
      assert.equal(error === undefined, fixture.valid, `${fixture.id}: ${error?.message ?? "unexpected acceptance"}`);
      if (error) {
        assert.ok(error instanceof ContractError, `${fixture.id}: uncontrolled error ${error}`);
        if (fixture.failure_stage) assert.equal(error.stage, fixture.failure_stage, fixture.id);
      }
      count += 1;
    }
  }
  assert.equal(count, 506, "fixture coverage changed; review the new corpus");
});

test("raw boundary rejects malformed JSON and duplicate decoded keys", () => {
  const reference = machine("capabilities.request.schema.json");
  for (const raw of [
    "", "null null", "NaN", "Infinity", "1e400", "01", "[1,]",
    '{"contract_version":1,}', '{/*comment*/"contract_version":1}',
    '{"contract_version":1,"contract_version":1}',
    String.raw`{"contract_version":1,"contract_\u0076ersion":2}`,
    String.raw`{"contract_version":1,"unknown":{"a":0,"\u0061":1}}`,
    String.raw`{"contract_version":1,"bad":"\x00"}`,
  ]) failsAt("decode", () => decodeContract(reference, raw));
  failsAt("schema", () => decodeContract(reference, "null"));
  assert.equal(decodeContract(reference, " \r\n{\"contract_version\":1}\t").contract_version, 1);
});

test("raw numeric rules run before binary64 rounding", () => {
  const reference = machine("common.schema.json#/$defs/SafeCount");
  for (const token of ["0", "-0", "1.000", "1e3", "9007199254740991.0"]) {
    assert.equal(decodeContract(reference, token), Number(token));
  }
  for (const token of ["1.00000000000000000001", "1e-400", "-1e-400", "9007199254740991.1", "9007199254740992"]) {
    failsAt("schema", () => decodeContract(reference, token));
  }
  failsAt("schema", () => decodeContract(machine("capabilities.request.schema.json"), '{"contract_version":1.00000000000000000001}'));
  for (const [name, token, extra] of [
    ["PcieLanesProperty", "8.00000000000000000001", ""],
    ["LengthProperty", "-1e-400", ',"unit":"m"'],
    ["LengthProperty", "9007199254740991.1", ',"unit":"m"'],
  ]) {
    failsAt("schema", () => decodeContract(machine(`common.schema.json#/$defs/${name}`), `{"state":"known","value":${token},"evidence_index":0${extra}}`));
  }
});

test("unknown output keys stay data and input extensions fail", () => {
  const sample = fixture("capabilities-response-valid");
  const addition = JSON.parse('{"__proto__":{"polluted":true},"constructor":"data","valueOf":0,"toString":false}');
  Object.assign(sample.value.input_formats[0], { future: addition });
  const decoded = validateContract(sample.reference, sample.value, sample.context);
  const future = decoded.input_formats[0].future;
  assert.equal(Object.getPrototypeOf(future), null);
  assert.equal(Object.hasOwn(future, "__proto__"), true);
  assert.equal(future.__proto__.polluted, true);
  assert.equal(future.valueOf, 0);
  assert.equal({}.polluted, undefined);
  assert.deepEqual(JSON.parse(JSON.stringify(decoded)), sample.value);
  failsAt("schema", () => decodeContract(machine("capabilities.request.schema.json"), '{"contract_version":1,"__proto__":{}}'));
});

test("unique arrays compare object data and exact numbers without invoking methods", () => {
  const sample = fixture("capabilities-response-valid");
  const body = JSON.stringify(sample.value);
  const raw = items => body.replace(JSON.stringify(sample.value.input_formats), `[${items.join(",")}]`);
  const first = '{"kind":"system_model","version":"1","valueOf":false,"constructor":null,"a/b~c":{"n":1.00000000000000000001}}';
  const second = '{"a/b~c":{"n":1.00000000000000000002},"constructor":null,"valueOf":false,"version":"1","kind":"system_model"}';
  assert.equal(decodeContract(sample.reference, raw([first, second])).input_formats.length, 2);
  const same = second.replace("1.00000000000000000002", "100000000000000000001e-20");
  failsAt("schema", () => decodeContract(sample.reference, raw([first, same])));
  const zero = first.replace("1.00000000000000000001", "0");
  failsAt("schema", () => decodeContract(sample.reference, raw([zero, zero.replace('"n":0', '"n":-0.00e12')])));
});

test("byte and depth ceilings fail before recursive schema work", () => {
  const reference = machine("common.schema.json#/$defs/Identifier");
  const raw = JSON.stringify("😀"); // Four UTF-8 bytes plus the JSON quotes.
  assert.equal(decodeContract(reference, raw, { maxBytes: 6 }), "😀");
  failsAt("decode", () => decodeContract(reference, raw, { maxBytes: 5 }));
  failsAt("decode", () => decodeContract(reference, "[".repeat(129) + "0" + "]".repeat(129)));
  failsAt("decode", () => decodeContract(reference, "]".repeat(1000) + "[".repeat(1000) + "0" + "]".repeat(1000)));
  failsAt("decode", () => decodeContract(reference, "[{]}"));
  failsAt("decode", () => decodeContract(reference, "[[]]", { maxDepth: 1 }));
  for (const limits of [{ maxDepth: 0 }, { maxBytes: -1 }, { maxBytes: 1.5 }]) {
    failsAt("context", () => decodeContract(reference, raw, limits));
  }
});

test("parsed-value boundary rejects coercion and never invokes getters", () => {
  const reference = machine("capabilities.request.schema.json");
  let getterCalls = 0;
  const getter = { get contract_version() { getterCalls += 1; return 1; } };
  const loop = {}; loop.child = loop;
  const sparse = Array(1);
  const arrayExtra = [1]; arrayExtra.extra = true;
  for (const value of [getter, loop, sparse, arrayExtra, undefined, NaN, Infinity, 1n, new Date(), { contract_version: 1, extra: undefined }]) {
    failsAt("decode", () => validateContract(reference, value));
  }
  assert.equal(getterCalls, 0);
  const input = { contract_version: 1 };
  const decoded = validateContract(reference, input);
  assert.notEqual(input, decoded);
  assert.deepEqual(input, { contract_version: 1 });
  // A previously parsed decimal has already rounded; this API cannot recover it.
  assert.equal(validateContract(reference, JSON.parse('{"contract_version":1.00000000000000000001}')).contract_version, 1);
});

test("context is validated before request matching and schemas are a local allowlist", () => {
  const sample = fixture("list-components-response-valid");
  failsAt("context", () => validateContract(sample.reference, sample.value, { request: {} }));
  failsAt("context", () => validateContract(sample.reference, sample.value, { limits: { max_page_size: 1 } }));
  const request = structuredClone(sample.context.request);
  request.snapshot.snapshot_id = "another-snapshot";
  failsAt("semantic", () => validateContract(sample.reference, sample.value, { request }));
  failsAt("context", () => decodeContract(machine("capabilities.request.schema.json"), '{"contract_version":1}', { request: { contract_version: 1 } }));
  failsAt("context", () => validateContract(machine("common.schema.json#/$defs/ErrorResult"), fixture("inspect-error-valid").value, { request: fixture("inspect-request-valid").value }));
  for (const reference of ["file:///etc/passwd", "https://example.invalid/schema.json", machine("common.schema.json#/$defs/Missing")]) {
    failsAt("schema", () => decodeContract(reference, "{}"));
  }
});

test("named context definitions validate without assuming an outer envelope", () => {
  const sample = fixture("context-complete");
  const prefix = application("code-context.response.schema.json#/$defs/");
  for (const [name, value] of [
    ["Success", sample.value], ["Context", sample.value.context],
    ["Page", sample.value.page], ["Extraction", sample.value.context.extraction],
    ["Adapter", sample.value.context.extraction.adapter],
  ]) assert.doesNotThrow(() => validateContract(prefix + name, value));
  failsAt("semantic", () => validateContract(prefix + "Page", { returned_count: 0, total_count: 1, next_cursor: "next" }));
  sample.value.context.source.uri = sample.value.context.manifest.uri;
  failsAt("semantic", () => validateContract(prefix + "Context", sample.value.context));
});

test("canonical declaration ordering uses UTF-8 order across supplementary characters", () => {
  const sample = fixture("intent-file-default");
  const first = sample.value.declarations[0];
  first.id = "\ue000";
  const second = structuredClone(first); second.id = "\u{10000}";
  sample.value.declarations = [first, second];
  for (const key of Object.keys(sample.value.field_sources)) sample.value.field_sources[key] = [first.id, second.id];
  assert.doesNotThrow(() => validateContract(sample.reference, sample.value));
  sample.value.declarations.reverse();
  failsAt("semantic", () => validateContract(sample.reference, sample.value));
});

test('logical forwarding is an exact authored enum and unknown carries no value', () => {
  const sample = fixture('inspect-response-valid');
  const evidence_index = sample.value.detail.properties.component_kind.evidence_index;
  const set = property => { sample.value.detail.properties.logical_forwarding = property; return sample; };
  for (const property of [{state:'known',value:'all_ports',evidence_index}, {state:'unknown',reason:'not_modeled'}]) {
    set(property);
    validateContract(sample.reference, sample.value, sample.context);
  }
  for (const value of ['automatic','ALL_PORTS','',1,true]) {
    set({state:'known',value,evidence_index});
    failsAt('schema', () => validateContract(sample.reference,sample.value,sample.context));
  }
  set({state:'unknown',reason:'not_modeled',value:'all_ports'});
  failsAt('schema', () => validateContract(sample.reference,sample.value,sample.context));
});

test('hierarchy ancestry carries typed exact parents and preserves unknown', () => {
  const sample = fixture('inspect-response-valid');
  const evidence_index = sample.value.detail.properties.component_kind.evidence_index;
  const set = property => { sample.value.detail.properties.hierarchy_ancestry = property; };
  set({state:'known',value:[{path:'opaque/[row].name',parent_path:null,kind:'row'}],evidence_index});
  validateContract(sample.reference,sample.value,sample.context);
  set({state:'unknown',reason:'not_modeled'});
  validateContract(sample.reference,sample.value,sample.context);
  for(const value of [[], 'row', [{path:'row',kind:'row'}], [{path:'row',parent_path:1,kind:'row'}],
    [{path:'row',parent_path:null,kind:'inferred_row'}]]) {
    set({state:'known',value,evidence_index});
    failsAt('schema',()=>validateContract(sample.reference,sample.value,sample.context));
  }
});

test("passive panel identities preserve exact banks and physical association only", () => {
  const panel = {kind:"panel",path:"rack/opaque.panel"};
  const port = {kind:"panel_port",panel_path:panel.path,bank:"front",path:"unrelated/terminal[7]"};
  for (const entity of [panel,port]) assert.deepEqual(JSON.parse(JSON.stringify(validateContract(machine("entity-ref.schema.json"),entity))),entity);
  for (const invalid of [{...port,bank:"ports"},{...port,device_path:panel.path},{kind:"panel_port",panel_path:panel.path,path:port.path}]) {
    failsAt("schema",()=>validateContract(machine("entity-ref.schema.json"),invalid));
  }
  const physical = cases.find(item=>item.valid && item.schema==="relation.schema.json" && item.value?.kind==="physical_cable");
  assert(physical);
  const relation=structuredClone(physical.value);
  relation.connector_a.port=port;
  assert.deepEqual(JSON.parse(JSON.stringify(validateContract(machine("relation.schema.json"),relation))),relation);
  const binding=structuredClone(cases.find(item=>item.valid && item.schema==="relation.schema.json" && item.value?.kind==="fabric_binding").value);
  binding.fabric_port=port;
  failsAt("schema",()=>validateContract(machine("relation.schema.json"),binding));
});

test("a cable, link or binding ends on a terminal of any part as an internal port (RT-ARCH-803)", () => {
  const terminal = {kind:"internal_port",owner_path:"site/hall",component_id:"ups",port:"out"};
  const relation = kind => structuredClone(cases.find(item=>item.valid && item.schema==="relation.schema.json" && item.value?.kind===kind).value);
  const accepted = value => assert.deepEqual(JSON.parse(JSON.stringify(validateContract(machine("relation.schema.json"),value))),value);
  const physical = relation("physical_cable");
  physical.connector_a.port = terminal; physical.connector_b.port = {...terminal,component_id:"node",port:"ac"};
  accepted(physical);
  const link = relation("fabric_link"); link.from = terminal; accepted(link);
  const binding = relation("fabric_binding"); binding.fabric_port = terminal; accepted(binding);
  // A whole component, or an internal port with no port, is no end of a link.
  const { port: _omitted, ...portless } = terminal;
  for (const invalid of [{kind:"internal_component",owner_path:"site/hall",component_id:"ups"}, portless]) {
    const bad = relation("fabric_link"); bad.from = invalid;
    failsAt("schema",()=>validateContract(machine("relation.schema.json"),bad));
  }
});

test("power budget families retain exact placement counts", () => {
  const reference = machine("target-brief.schema.json#/$defs/PowerBudgets");
  const cmod = {
    scope: "hall/rows[0]/row/leaf_racks[0]/rack",
    basis: "configured",
    used_milliwatts: 9000,
    effective_cap_milliwatts: 15000,
    headroom_milliwatts: 6000,
    percent_of_cap_tenths: 600,
    near_cap_threshold_percent: 80,
    near_cap: false,
  };
  const read = row => decodeContract(reference, JSON.stringify([row]))[0];
  assert.deepEqual({ ...read(cmod) }, cmod);
  assert.deepEqual({ ...read({ ...cmod, placements: 2 }) }, { ...cmod, placements: 2 });
  failsAt("schema", () => read({ ...cmod, placements: 0 }));
});
