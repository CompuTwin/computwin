# fabric-viewer

Loopback engine API, packed layout transport and native app lifecycle used by
`computwin view`. The [Godot desktop](../../apps/desktop/README.md) is the client;
layout functions shared with Wasm live in `crates/fabric-viewer-core`.

See the [repository layout](../../AGENTS.md#layout) for owners.

## Session-file handshake

An app that owns its backend starts it with
`computwin view INPUT --no-open --port 0 --session-file FILE` (`--session-file`
is hidden and requires `--no-open`). Once the listener is bound, the backend
atomically publishes FILE (`desktop::write_session`):

```json
{"version":1,"api_url":"http://127.0.0.1:49152","input":"/absolute/design.v"}
```

`api_url` carries the bound port. `--exit-on-stdin-close` stops the backend
when its parent closes the stdin pipe. Without `--no-open`, `computwin view`
launches the desktop app itself and passes `-- --api URL`.

## Routes

The server binds IPv4 loopback only. Routes are defined in
[`src/server.rs`](src/server.rs); simulation routes come from
`fabric_sim::viewer` under `/api/sim/v1`.

On a new build the viewer reads the sealed `model.sqlite`. For inventory, layout
and packed data, request a placement by its `scope` address. Omit `scope` for the
root. A page contains local records and the inventory identifies runs of child
placements. Follow `page.next_cursor` for the next JSON page of the same scope.
Packed binary pages return the cursor in `x-computwin-next-cursor`. The default
limit is 1,000 rows and the accepted range is 1 through 100,000.

| Route | Contract |
| --- | --- |
| `GET /healthz`, `GET /readyz` | `ok` |
| `GET /api/mode`, `GET /api/bootstrap` | Read-only mode and local, unauthenticated access |
| `GET /api/fabric/base` | Part records at the requested placement and the runs of its child placements |
| `GET /api/fabric/cables` | Connector and cable records for the requested placement |
| `GET /api/packed/base` | Packed geometry and child tables for the requested placement |
| `GET /api/packed/cables` | Scoped cable columns as JSON. Request `Accept: application/octet-stream` for RTCB binary |
| `GET /api/packed/cables.arrow` | A scoped page of connector, cable and panel-peer data as an Arrow IPC bundle |
| `POST /api/packed/cables/positions` | At most 512 public cable IDs (more is 400); endpoint positions, routing points and a `not_found` list |
| `GET /api/detail?kind=…&address=…` | Metadata for the selected entity. Supply `cable` for a cable-owned connector |
| `GET /api/hierarchy/children` | Children of one hierarchy node |
| `GET /api/layout` | Scoped rack, device and panel positions in metres (Y up), with rack dimensions when available |
| `GET /api/logical?scope=…&cursor=…&limit=…` | On a saved normalized model, a page of links touching the scope, including endpoints outside the scope. The body includes `scope`, `page.next_cursor`, the usual counts, and the displayed nodes and cables. An omitted scope selects the root. |
| `GET /api/logical/link/:link_id` | One logical connection and its directed physical segments. Pass the URL-encoded `id` from the listing. Normalized IDs address both endpoints and the medium. A legacy session uses its original compact IDs and `max_links` listing parameter. |
| `GET /api/path?from=…&to=…` | Path between two addressed endpoints, hop by hop |
| `GET /api/panel/:id`, `GET /api/compute/:path` | Engine detail for the selected hardware |
| `GET /api/switch-detail?path=...`, `GET /api/switch/:path` | Switch detail, including faceplate and transceivers; no catalog match means geometry unavailable |
| `POST /api/simulate/cable-cut` | Failure impact of one public cable ID; unknown ID 404, unavailable evidence 503, graph or mapping failure 500 |
| `GET /api/drift` | Drift availability, lens, summary and mapped diff cable IDs |
| `GET /assets/hardware/aria-switch-800g.webp` | Optional hardware photo |
| `GET /metrics` | Prometheus metrics |
| `/api/sim/v1/{start,stop,pause,resume,step}` (POST), `/api/sim/v1/{status,heatmap,stats/:path,aggregate,timeseries}` (GET) | Packet simulation |

Clients opening an older archive may encounter whole-document routes. On a new
build `/api/system-model` and `/api/fabric` return HTTP 404 with directions to
the scoped inventory. The numeric `/api/packed/cables/hall/:hall_idx` route also
returns 404 with directions to use a hall's placement address.
