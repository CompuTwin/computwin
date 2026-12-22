# Security Policy

CompuTwin models hardware at many scales and can process sensitive topology,
cut-sheet, and inventory data. Treat customer datasets as confidential.

## Reporting A Vulnerability

Please do not open a public issue or discussion for a suspected vulnerability.
[Report it privately on GitHub](https://github.com/CompuTwin/computwin/security/advisories/new)
and include:

- affected component or command;
- reproduction steps;
- impact assessment;
- relevant logs or input files, with secrets removed.

## Secret Handling

- Do not commit API keys, OAuth secrets, tokens, kubeconfigs, private registry
  credentials, customer cut-sheets, or private deployment values.
- Store deployment secrets in environment variables, container runtime secret
  mounts, or a dedicated secret manager.
- Keep private deployment values containing real hosts, IPs, registry
  credentials, or storage endpoints outside the repository.

## Supported Versions

The project is pre-1.0. Security fixes are applied to the default branch unless
maintainers announce release branches.
