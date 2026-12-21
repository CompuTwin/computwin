# Commercial Boundary

## CompuTwin Core OSS

- Deterministic spec expansion
- Graph output
- Validation
- Static render
- Local project workspace
- Local cut-sheet import
- Embedded read-only viewer intended for isolated local use
- Local single-project blast-radius and cable failure analysis
- Local desired-vs-observed diff from files
- Manually invoked watch loops and user-configured provider/notifier adapters;
  adapter credentials remain the local operator's responsibility
- Local event history and a locally designated baseline pointer; neither is an
  organizational approval or audit record
- Diagnostic schedules, labels, BOMs, face sheets, and work-order projections;
  Core does not issue or authorize field work

The viewer server binds IPv4 loopback `127.0.0.1` only (IPv6 loopback is not
bound), sends no CORS grants, and rejects requests whose `Host` or browser
`Origin` does not exactly name the bound loopback authority. Core has no remote
serving mode; see
RT-ARCH-042.

## CompuTwin Enterprise

- Multi-user server
- Auth, SSO, RBAC
- Organization and workspace isolation
- Postgres and object-store persistence
- Durable organizational audit
- Review, approval, scheduling, and controlled work-order issuance
- Scheduled continuous reconciliation
- Live integrations with managed credentials and secrets
- Enterprise importers
- AI agent workflows
- Marketplace and private registries
- Deployment packaging and support
