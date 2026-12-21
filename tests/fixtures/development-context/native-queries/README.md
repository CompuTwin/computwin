# Exact entity membership fixture

`scoped-entities.materialized.yaml` is hand-authored. Its 21 v1 entities cover all
six kinds: two devices, three fabric ports, four internal components, six
internal ports, one physical cable and five service resources. The expectation
file lists every complete identity independently of native/query output.

The devices share a display label and have similar dotted paths, but the
explicit hierarchy makes them separate roots. Their port paths deliberately do
not spell their owners. NIC and NVLink banks reuse numeric index zero. Internal
component/resource names repeat under different owners, and `shared` also names
a fabric resource. These are separate identities, not aliases.

The first owner's `shared` service capacity is the exact u64 maximum; the second
uses 800,000,000 bytes/second. PCIe labels on the NIC do not fill either `unknown`
resource. The authored cable length is zero and its opaque connector endpoints
have no established logical port association. This fixture is for identity and
fact preservation, not proof of valid physical wiring or checked authority.

Run `cargo test --locked -p fabric-dev-context --test integration queries::`. Mutations use
temporary copies. Do not regenerate the identity oracle from implementation
output or infer parenthood from punctuation in a path.
