# Stream Notify

Rust WASM migration of [lnbits/streamalerts](https://github.com/lnbits/streamalerts/tree/7b5df00b37c4abec94412635262bdfe8cca6cdac) for LNbits [dev 65ac92cb](https://github.com/lnbits/lnbits/commit/65ac92cb83845e841560c122f2f4f53720c8f9ae). Use an isolated FakeWallet instance and disposable test data. No Python database import, registry change or release is included.

## Donation workflow

Create a Streamlabs service with a receiving wallet, minimum donation in sats and alert currency. Register the displayed callback in the test app. Connect generates an authorization URL with a single-use state valid for ten minutes. Open the URL in another tab and refresh the dashboard after authorization. Share the public donation page or QR.

The server snapshots the conversion before invoicing. Each service takes Lightning or confirmed on-chain payments according to its receiving wallet. Payment events and receipt checks converge on the same paid record. The alert can be sent only after settlement. Access tokens refresh on expiry or after a 401. The owner can retry a rejected alert, redact a delivered donation or archive a paused service and erase its credentials.

## Recovery and test coverage

The simulated provider exercises OAuth state replay, token rotation, a 429 rejection, an owner retry, a 503 with unknown outcome and duplicate suppression. Chromium exercises service pause and resume, donation checkout and invoice status. Keep receipt URLs private. Before archiving, reconcile outstanding donations. A sending or uncertain alert may already have reached Streamlabs. Check the provider record before any further action. An interrupted invoice in the issuing state requires manual reconciliation.

## Limits

Live Streamlabs OAuth, alerts and on-chain scanner settlement remain unverified. On-chain receipts require a ready LNbits wallet and a status check after confirmation. The UI archives services and removes donor details while preserving financial records. There is no StreamElements adapter. Credentials live in private owner-scoped extension storage without a separate encrypted vault. Never use live credentials in this build.

## Build and verification

Use Rust 1.96.1, Node.js 24 and Python 3.12. Set `LNBITS_CORE_PATH` to an absolute path to the clean LNbits checkout linked above. In that checkout, run `uv sync --locked`, `npm ci --ignore-scripts` and `npx playwright install chromium`. From this repository run

    rustup target add wasm32-wasip2
    make check
    make test-integration PYTHON="$LNBITS_CORE_PATH/.venv/bin/python"
    (cd dist && shasum -a 256 -c SHA256SUMS)

The CI verify job checks formatting, Clippy on native and WASI targets, Rust tests, the release component, ZIP integrity, Wasmtime exports, manifest permissions and activation on a disposable LNbits host. Chromium exercises the LNbits wrapper at 1440 and 390 pixels. The harness adapts code from LNbits OfflinePOS and Twenty One. See the included licenses. The original tile image is from the linked Python extension.
