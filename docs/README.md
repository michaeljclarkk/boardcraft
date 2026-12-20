# Documentation guide

Documents answer current product and engineering questions. Git history is the record of how the project reached its present state.

## Which document answers which question

| Question | Read or update |
|---|---|
| What is the product, and how do I run it? | [README](../README.md). |
| How do I set up, build, run and verify a client? | [Development](development.md). |
| Which Rust toolchains, dependency patches and forks apply? | [Dependencies and toolchains](dependencies.md). |
| Where do product behaviour and verification live? | [Workflow register](workflows.md). |
| What is missing, excluded or unverified? | [Known gaps](gaps.md). |
| What are the current priorities? | [Roadmap](roadmap.md). |
| Where does a behaviour live? | [Architecture and owner map](architecture.md). Link to the smallest useful implementation entry point. |
| How does the browser client work? | [Browser client stack](web-client-stack.md). |
| How is the server intended to be deployed? | [Deployment shape](deployment.md). |
| What do I do when GPUI Kit lacks an interaction? | [Shared GPUI components](gpui-components.md). |
| What is parked until later? | [Deferred work](deferred.md). |

## Rules

1. **One owner per question.** State each fact in one place and link to it from others.
2. **Separate implemented from verified.** Say what exists, what a test covers and what was observed in the running application.
3. **Put evidence beside the claim.** Link the test or observation that proves it. An unexecuted check is unknown, not verified.
4. **Update in place.** Replace obsolete guidance rather than keeping parallel current and historical versions.
5. **Name only what we own.** Do not include private material, credentials, captures or machine-specific paths in committed documents. Name third-party products only when describing an integration or attribution.
6. **Write for maintainers.** Explain current behaviour and the reasons for technical constraints. Keep approval records, conversations and internal checklists out of public documentation.
7. **Keep documents short.** Link to the source of a fact instead of repeating it.

## Ownership

`architecture.md`, `development.md`, `dependencies.md`, `workflows.md`, `web-client-stack.md`, `gpui-components.md` and this file describe shared structure. Update them with the change that alters their subject. Feature work updates the matching workflow row, the shared-control register row and any focused feature note it adds.
