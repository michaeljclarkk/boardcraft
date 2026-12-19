# Browser client stack: GPUI on WebAssembly

The browser client is the Rust/WASM application in [`crates/web`](../crates/web), served by `boardcraft-server` under `/web/`.

## Owners

- **View:** the same `boardcraft_ui::workspace::Workspace` used by Windows and Android, drawn in one GPUI Kit canvas with embedded fonts and assets and shared ordinary/masked text inputs. Trunk supplies the bootstrap page and generated wasm-bindgen glue; neither owns product logic.
- **Controls:** Windows, Android and the browser target GPUI Kit `=0.11.0`. Put missing shared interactions in [`boardcraft-ui`](../crates/boardcraft-ui), with a GPUI Kit test and a synthetic example. The shared crate must build natively and for `wasm32-unknown-unknown` without database or native-window dependencies; shared screens consume domain records through the shared transport contracts. Do not mirror controls in the DOM.
- **Server adapter:** `boardcraft-server` serves the bundle with COOP/COEP isolation. The HttpOnly cookie and exact-origin binding select a server-owned bearer. The server checks current access; the store commits the change. The shared UI owns drafts and pending edits.

## Verification

Run `boardcraft-server` with the built web bundle, open [http://127.0.0.1:5085/](http://127.0.0.1:5085/), and use **Computer Use** to exercise the workflow and record the action and visible result. Use **GPUI Kit tests** for control behavior. These are the only UI verification mechanisms; do not build a browser driver, use OCR or CDP, or substitute another harness.

Keep the locked WASM build and the [server contract tests](../crates/boardcraft-server/tests/loopback_board_access.rs). For example, when editing one of two identically titled rows, check the visible selection and focus with Computer Use, then compare the requested UUID, unchanged peer, order and committed revision through independent server/store reads. A passing build, Kit test or store check cannot supply a missing live observation.
