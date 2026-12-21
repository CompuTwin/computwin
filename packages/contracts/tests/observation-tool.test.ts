import { decodeContract, type MemdevObservationGetObservationsRequest } from "../src/index.js";

const request: MemdevObservationGetObservationsRequest = { contract_version: 1, source_uri: "file:///source.c" };
// @ts-expect-error Page counts are bounded JSON numbers, not strings.
request.page_size = "1";
// @ts-expect-error Importing observations cannot request application execution.
request.execute = true;
const result = decodeContract("https://computwin.invalid/contracts/memdev/observations/v1/get-observations.response.schema.json", "{}");
if (result.status === "ok") {
  // @ts-expect-error Record freshness cannot assert observed placement.
  result.items[0]!.freshness = "observed";
  // @ts-expect-error Producer binding assertions cannot become verified by changing a tag.
  result.items[0]!.binding = { state: "observed" };
}
void request;
