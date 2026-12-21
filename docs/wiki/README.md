# CompuTwin wiki

The wiki is the product narrative: design + component specifications +
constraints → engine → system model → clients. Engineering status is in the
prioritized list. Public copy is not an
implementation test receipt.

## Reader paths

- `index.html`: product purpose, the design pipeline and repository starting points.
- `getting-started.html`: build, validate and view a Verilog design, then use facts.
- `learning-path.html`: guided small fabric, rack, hall and Life exercises, with agent prompts.
- `design-language.html`: modules, generate, pinouts, constraints and preferences.
- `rack-to-chip.html`: the configured eight-server example and exact internals.
- `how-it-works.html`: engine/client ownership and source-bound system-model facts.
- `vscode-project.html`: bind a design to application source and inspect the model.
- `playthrough.html`: a text walkthrough and independent runnable facts example.
- `status.html`: capability contracts and distinctions between kinds of evidence.
- `contributing.html`: canonical directory ownership and contribution boundaries.
- Application and case-study pages: client policies, numerical checks and measurements.

## Implementation acceptance

The learning path uses the current Verilog examples and direct CLI commands.
The V1 release qualified the design CLI and viewer. The separate system-model
service and editor clients remain product surfaces, with production acceptance
and editor release in v1.1. The developer-hall Life exercise has run against
source, while full-hall qualification, viewer interaction and the CompuTwin
rename candidate need their own checks. Track the wiki journeys under RT-ARCH-610
and its children; rerun them on the qualified release candidate.

The text walkthrough replaces the embedded old movie on the reader path. Old
rendering assets are not evidence of a Verilog run. Replace or remove them under
RT-ARCH-129/130 before packaging the final wiki; do not relabel old capture
receipts as proof of the new frontend. Existing numerical client results remain
scoped to their recorded facts and conditions.

## Preview and validation

From the repository root with Node 22.19 or later:

```sh
node scripts/preview_wiki.mjs
make test-docs-evidence
node --test tests/acceptance/case-studies/explorer.test.mjs tests/unit/wiki/browser.test.mjs
```

The preview serves `http://127.0.0.1:8000`. Browser tests use local Chrome;
`CHROME_BIN` selects another executable. Check links and fragments, desktop and
mobile layouts, and the target commands separately. Generated graphs, browser
profiles and logs belong outside the source tree.

## Authoring and evidence

Narrative HTML is maintained directly with shared `style.css`. Keep personal
paths, infrastructure identities, internal ticket numbers and operator logs out
of public pages. Include units and source evidence; distinguish configured facts,
unknowns, workload estimates and actual observations. Never invent a passing
benchmark or frontend qualification result to match the product narrative.

Generated numerical case pages are owned by `examples.case_studies.report`.
Preserve their measured data and upstream attribution; update their template
when changing generated navigation or terminology. The independent facts-client
example and its JSON inputs remain runnable without the new HDL frontend.
Publishing the site is a separate action from editing these sources.
