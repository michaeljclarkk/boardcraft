# Shared automation UI

The migration described here is complete in source: one retained panel, wizard, history and composer lives in `crates/boardcraft-ui/src/automation.rs`; every platform mounts it through the shared workspace. The client-specific screen implementations were deleted. Mobile layout and interaction rules are conditions in that implementation.

The current contract, remaining feature gaps and verified percentage belong to [Automation engine](automation.md). Live evidence and any unverified journeys belong to [the workflow register](../docs/workflows.md). This file does not authorize a separate Android renderer or a staged per-platform port.
