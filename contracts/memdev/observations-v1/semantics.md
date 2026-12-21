# C observation record semantics

Every envelope has version 1, run ID, sequence, UTC timestamp, adapter identity,
source URI/hash, process context, nullable machine fingerprint and nullable runtime
binding. Sequence, byte size, alignment, field offset and byte width are canonical
unsigned 64-bit decimal strings. Process IDs and UTF-16 offsets are bounded JSON
integers. Timestamps are real Gregorian UTC instants with exactly three fractional
digits (`YYYY-MM-DDTHH:mm:ss.SSSZ`), years 0001–9999, and no leap-second encoding.

Input objects are closed. Identifiers are non-whitespace strings of at most 256
Unicode code points. C member/tag names use the ASCII identifier spelling; this
does not validate a C program or distinguish all reserved implementation names.
Records use the shared decoder's byte/depth limits (256 KiB/128 by default).
Those limits apply to each record; stream and retained-storage bounds belong to
the importer. Records with duplicate JSON members, unsupported kinds/versions,
malformed numbers or extra input fields fail rather than being repaired.

Both C variants require a non-null build with its fingerprint, compiler identity
and target triple. A layout repeats the same build fingerprint in its payload.
The future runner records the exact source/header/toolchain/flag/binary inputs
that produced the fingerprint. A valid hash-shaped claim is not verification of
those bytes. Source references, when supplied, contain an exact URI/hash and a
nonempty half-open UTF-16 span. One URI cannot have conflicting revisions within
a layout envelope; header references may have their own URI/hash.

## Layout

Version 2 supports eight-bit bytes, little or big endian, and exact-width signed
or unsigned integers of 8, 16, 32 or 64 bits. Signed values use the exact-width
C integer representation with no padding bits. Other representations, pointers,
floats, unions and bitfields need a future payload. The native producer must
verify these assumptions on its compilation target; the decoder does not run a
compiler. Layouts contain 1–1024 uniquely named fields, ordered by increasing
offset without overlap. Integer byte width must match scalar bit width. Struct
size is positive and a multiple of its positive power-of-two alignment. Field
ends cannot overflow unsigned 64-bit arithmetic or exceed the struct size.

`field_coverage: "complete"` is the producer's assertion that every struct member
is registered, starting at offset zero. Only this state permits deriving padding
gaps from the ranges. With `"partial"`, gaps may contain other members and remain
unknown storage. Neither state asserts that padding was initialized or captured.
The first C fixture's complete field set will be checked by an independent probe.

## Captured bytes and layout matching

A sample contains 1–1024 ranges, ordered without overlap and at most one range
per named field. Each positive byte width equals the length of its lowercase
hexadecimal byte string. The total sample cannot exceed 64 KiB. An optional
address has explicit `process_virtual` scope and canonical lowercase `0x` spelling
within 64 bits; it is not a hardware identity or permission to read that address.

Standalone sample decoding checks only self-contained invariants. Before a
consumer interprets a sample, it must supply the complete prior layout envelope
as `ValidationContext.observationLayout` when decoding the sample envelope. The
decoder requires matching run ID, adapter, process context, source URI/hash,
build object, machine fingerprint and layout ID, with a greater sample sequence.
Subject labels, symbols and declared binding IDs may differ between observations
in the same source file; they do not change layout identity. Every range must
name a registered field and lie wholly within it. Sampling padding or crossing
field boundaries fails. A partial field range is valid but cannot alone support
decoding that scalar. All uncaptured storage remains unavailable.

The layout context is itself fully validated. It is accepted only for a complete
sample envelope, never for unrelated schemas or bare payloads. Supplying an
invalid context reports a `context` error; mismatches between otherwise valid
records report a `semantic` error. Per-run sequence uniqueness, previously seen
layout identity, stream order and historical currentness are importer duties.

## Hardware evidence and execution

A subject's optional `binding_id` is a declared association. A runtime binding is
a producer assertion naming a modeled entity and an external, hashed evidence
artifact/record with a method identifier. It requires a machine fingerprint.
Schema acceptance does not verify the artifact, method, entity membership,
physical placement, live process or hardware. A consumer must independently
verify evidence before labeling a binding observed. A process ID, address,
host label or machine model by itself is insufficient. With no verified binding,
a logical layout/sample remains useful and must not acquire inferred hardware.

Neither decoder nor oracle opens subject/evidence paths, executes an application,
compiles a program or reads memory. The C capture helper must separately validate
registered live initialized fields before copying; a JSON record cannot prove
that a producer performed those checks. Import cannot retroactively make unsafe
capture safe. Observation JSON Lines remains separate from MCP stdout.

## Observation tool pages

The [tool contract](tool-semantics.md) defines the exact
request, selection order, empty states, complete-record pagination and cursor
lifecycle. `get-observations.response.schema.json` requires a repeated full layout
and original record receipts. Response semantics recursively validate records,
match each sample to that layout and check freshness against the returned current
identities. Request context additionally checks exact normalized filters, expected
source revision and continuation progress. Request/limit context is accepted only
for the tool schemas; individual record decoding retains its existing boundary.

Limits and exact page totals are checked independently of structural types.
Original records remain closed objects; tool output wrappers permit additive
fields except the binding projection, whose evidence shape is closed. Serialized
response bytes include those additive fields. A schema-valid producer assertion
remains unverified, and no cursor token or current identity is authenticated by
the pure decoder.
