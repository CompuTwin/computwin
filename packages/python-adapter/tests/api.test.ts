import { capturePythonSource } from "../src/index.js";
const source = capturePythonSource({ uri: "file:///project/example.py", text: "", buffer_origin: "editor", document_version: 1 });
// @ts-expect-error A capture cannot change document revision in place.
source.source.document_version = 2;
// @ts-expect-error Text capture does not claim extraction support or declarations.
source.declarations;
// @ts-expect-error Coordinate units are required, not guessed from a parser API.
source.span(0, 0);
// @ts-expect-error Saved disk contents have no editor document version.
capturePythonSource({ uri: "file:///project/example.py", text: "", buffer_origin: "disk", document_version: 1 });
