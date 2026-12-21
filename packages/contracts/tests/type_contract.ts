import type {
  MemdevManifest,
  RtCapabilitiesRequest,
  RtCommonUnsigned64,
  RtEntityRef,
  RtReleaseResponse,
} from "../src/generated.js";
import { decodeContract, validateContract, type RtEntityRef as PublicEntityRef } from "../src/index.js";

// These are structural checks, not numeric or cross-field validation tests.
// @ts-expect-error An internal component requires its exact owner.
const missingOwner: RtEntityRef = { kind: "internal_component", component_id: "dram" };
// @ts-expect-error Fabric port identity must distinguish the native bank.
const missingBank: RtEntityRef = { kind: "fabric_port", device_path: "host", path: "p0" };
// @ts-expect-error Requests reject unknown input fields.
const extraInput: RtCapabilitiesRequest = { contract_version: 1, ignored: true };
// @ts-expect-error Only development contract version 1 is accepted.
const otherVersion: RtCapabilitiesRequest = { contract_version: 2 };
// @ts-expect-error Known result discriminants are retained by generation.
const invalidStatus: RtReleaseResponse["status"] = "pending";
// @ts-expect-error Unsigned 64-bit values use decimal strings, never JS numbers.
const lossyCapacity: RtCommonUnsigned64 = 18446744073709551615;
// @ts-expect-error Manifest versions remain literal types.
const unsupportedManifest: MemdevManifest["version"] = 2;

// The selected schema fixes the result type; callers cannot assert a different T.
const request = decodeContract("https://computwin.invalid/contracts/development/v1/capabilities.request.schema.json", '{"contract_version":1}');
const version: 1 =request.contract_version;
const entity: PublicEntityRef = validateContract("https://computwin.invalid/contracts/development/v1/entity-ref.schema.json", { kind: "device", path: "host" });
// @ts-expect-error A request is not a successful or failed tool response.
const fabricatedStatus = request.status;
// @ts-expect-error Callers must select an embedded schema, never an external URL.
decodeContract("https://example.invalid/schema.json", "{}");
