This document is guidance for how to build code. Do not revise it unless the user explicitly requests a change to this document. Record milestone scope, delivery decisions, and capability status in the project plan and capability inventory instead.

Build a coherent layered architecture first, then make its use cases operational incrementally. A milestone may leave features incomplete, but it must leave the application structurally complete, runnable, and explicit about which features work.

Use this logical ordering:

**Services → Processes → Controllers → Models → Storage**

| Layer | Responsibility | Keep out |
|---|---|---|
| **Services** | Handle protocols and external entry points. Parse requests, establish request context, invoke processes, and translate outcomes into protocol responses. | Business workflows, domain decisions, and direct storage access. |
| **Processes** | Express use cases as readable, sequential logic flows. Coordinate controllers and own ordering, branching, and workflow-level failure handling. | Protocol details, low-level persistence, and duplicated domain operations. |
| **Controllers** | Implement single-purpose functions that perform one cohesive domain operation. Validate operation-specific rules and work through models. | Protocol handling and orchestration of entire use cases. |
| **Models** | Represent application data, meaningful state, and data invariants. Define the model-facing persistence boundary and mappings where needed. | Protocol concerns, workflow orchestration, and hidden I/O in constructors or property access. |
| **Storage** | Implement persistence, retrieval, queries, serialization, and other technical data-access operations. | Business workflow decisions and calls into higher-layer behavior. |

A layer describes a responsibility, not a requirement to use classes, frameworks, separate services, or separate deployments. Prefer the simplest structure that preserves these boundaries.

**Keep behavior flowing downward.**

A lower layer must not invoke or depend on the behavior of a higher layer. Controllers do not call processes. Models do not call controllers. Storage does not initiate business workflows.

Follow the established boundaries rather than bypassing them to complete a feature. A use case may stop at a layer when it needs nothing deeper. Do not manufacture meaningless wrappers simply to make every operation touch every layer.

Returning a result or error to a caller is normal downward invocation and return; it is not an upward call. Passive data contracts may be shared without creating upward behavioral dependencies or circular imports. Give shared contracts neutral ownership when necessary.

Use a composition root to assemble dependencies and register event subscribers. Keep business behavior out of that wiring.

**Events are the exception for upward communication.**

A lower layer may publish an event describing something that happened. It must not know which higher-layer components subscribe or require a particular subscriber to execute.

Subscribers enter their owning layer through a defined entry point and continue through the normal downward flow. Do not use events, callbacks, or a service locator to disguise an upward request that waits for higher-layer business logic to provide an answer.

Document event meaning and the delivery, ordering, duplication, and failure behavior that the supported use cases require.

**Make the architecture complete before filling in every implementation.**

Architectural completeness applies to the agreed scope. It does not mean building speculative infrastructure for every possible future feature.

Before implementing substantial behavior:

- Identify the intended use cases and assign responsibilities to layers.
- Define the entry points, inputs, outputs, errors, and relevant events.
- Establish the module structure, dependency wiring, and persistence boundaries.
- Make the application build, start, and shut down successfully.
- Track which capabilities are operational, stubbed, or disabled.

Every planned use case should have a coherent design through its required layers, even when some implementations are initially stubs. Empty folders and disconnected interfaces do not establish architectural completeness.

**Use stubs to preserve structure and expose incompleteness honestly.**

A stub must occupy its intended place in the architecture, conform to the intended contract, and be replaceable without restructuring its callers.

An unfinished operation must return an explicit unsupported or unavailable outcome, or remain visibly disabled. It must not report successful work that did not happen. Keep simulated success and sample data confined to clearly identified test or demonstration implementations.

Treat successful startup as evidence that the foundation runs, not evidence that stubbed business features work.

**Deliver milestones as complete architecture with an expanding feature set.**

Begin with a runnable architectural foundation: coherent layers, connected contracts, explicit stubs, and predictable handling of unsupported operations.

Then select a small set of key use cases for each milestone and complete them through every required layer. Include their meaningful failure paths and persistence behavior. Previously supported use cases must continue working.

Each milestone must leave:

- A system that builds and runs.
- Consistent layer responsibilities and dependency direction.
- A known set of operational use cases, verified end to end.
- An explicit inventory of remaining stubs, disabled capabilities, and limitations.
- No temporary shortcuts required to make the completed features function.

Maintain a compact capability table with the use case, implementation status, verification evidence, and remaining limitations.

**Repair boundaries before adding shortcuts.**

When a feature does not fit the existing design, inspect the responsibility assignments and contracts. Improve the affected boundaries coherently before adding the behavior.

Do not create one-off protocol-to-storage paths, duplicate business rules across layers, hide workflows inside models, or introduce upward calls with a promise to clean them up later. If the architecture needs to change, make that change explicit and apply it consistently to affected paths.

Before declaring a milestone complete, verify actual supported behavior and inspect the dependency direction. Tests that confirm placeholder responses establish stub behavior only; they do not establish feature completion.

Optimize for a system whose structure remains understandable as capabilities grow. Architectural completeness comes first; operational completeness expands deliberately, use case by use case.

**M1 runtime policy**

Resource budgets and server execution deadlines are report-only for M1. Report configured values and enforcement status explicitly; exceeding an advisory value must not reject otherwise valid work. Enforcement that is unfinished must be reported as unavailable, never presented as an operational guarantee. Detailed allocation and peak-memory guarantees are deferred to H1.

Request and identity validity, root confinement, cancellation, per-model ordering, and owned process/scratch cleanup remain operational requirements. Existing frame, JSON nesting, and cleanup traversal constraints remain enforced and must be disclosed. Caller timeouts and client limits are separate policies.

The H1 allocation and RSS guarantees are a plan, not implemented behavior:

1. Measure before enforcing: cgroup current/peak memory and OOM events, process-group RSS, elapsed and CPU time, scratch size, and active/queued work, attributed to source identity, scenario size, operation, phase, concurrency and platform. Report missing metrics as unknown.
2. Measure test generation, topology expansion, retained model data, serialization, decoding and query execution separately. Test size scaling and repeated resolve/release with the real worker rather than inferring limits from small examples or summing sampled RSS as an exact shared-memory total.
3. Keep advisory reporting until the measurements support a policy. Choose operation-specific estimates or admission policies only where a useful estimate exists, and remove duplicate retained representations and improve lifecycle cleanup before imposing ceilings.
4. Introduce opt-in enforcement through the existing service, process and controller boundaries. Distinguish caller deadlines, workflow cancellation, worker failure and executor kills, and specify how admitted work settles and how model identity, ordering, release and scratch ownership survive rejection or cancellation.
5. Validate actual limit breaches, cancellation races, multiple models, queued requests, restart recovery and heterogeneous platforms. A configured allowance is not an allocator or RSS guarantee; report an explicit unsupported outcome where a promised enforcement mechanism is not implemented.
