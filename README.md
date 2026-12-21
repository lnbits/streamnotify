# Stream Notify

Rust WASM migration of [lnbits/streamalerts](https://github.com/lnbits/streamalerts/tree/7b5df00b37c4abec94412635262bdfe8cca6cdac) for LNbits [dev 19b80723](https://github.com/lnbits/lnbits/commit/19b80723d1bc3a4207b03efc76819c7825fedb83). Use an isolated FakeWallet instance and disposable test data. No Python database import, registry change or release is included.

## Donation workflow

Create a Streamlabs service with a receiving wallet, minimum donation in sats and alert currency. For a Lightning service, you can also offer a receiving-ready on-chain wallet. Register the displayed callback in the test app. Connect generates an authorization URL with a single-use state valid for ten minutes. Open it through the LNbits prompt and refresh the dashboard after authorization. Share the public donation page or QR.

The server snapshots the conversion, channel and account before issuing a Lightning invoice or Bitcoin payment request. A private attempt ID binds the service, payment method, amount and donor details. Matching submissions reuse the original checkout. Reloading the donation page in the same tab recovers the pending receipt even after a lost response. Keep receipt links private. If issuance is uncertain, reconcile the order with the wallet before taking any action.

## Settlement and delivery

- Payment events, status checks and a rotating scan of one pending on-chain donation per minute converge on one paid record. On-chain settlement requires a recent core scan with the full amount confirmed. **Check settlement** refreshes an existing Lightning invoice or checks a reserved address. The payment QR disappears once any deposit is seen, including partial, unconfirmed or subsequently displaced deposits. A failed status check hides the payment request until the next successful check. Review missing funds with the receiving wallet before taking action.
- Streamlabs receives an alert only after settlement. Access tokens refresh on expiry or after a 401. The owner can retry a rejected alert. A changed channel or new authorization requires explicit review before donor details can be sent there.
- A sending or uncertain alert may already have reached Streamlabs. Check the provider record before any further action. Neither state triggers another alert.
- Export a page of donations to CSV or remove donor details after successful delivery. Archiving a paused service requires typing ARCHIVE. This permanently erases its credentials and prevents outstanding donations from producing alerts. Reconcile all payments first.

## Verification and limits

The simulated provider exercises OAuth state replay, token rotation, a 429 rejection, an owner retry, a 503 with unknown outcome and review after a changed authorization. A simulated receiving wallet tests duplicate address requests, partial payment, unconfirmed deposits, scheduled confirmation and duplicate alert prevention through the LNbits host. Chromium exercises service pause and resume, donation checkout, a lost response, reload, receipt recovery and removal of the Lightning QR after FakeWallet payment.

Live Streamlabs OAuth, alerts and on-chain scanner behavior remain unverified. Confirmation delays grow with the number of pending on-chain donations. Chain reorganizations require manual review. There is no StreamElements adapter. Credentials live in private owner-scoped extension storage without a separate encrypted vault. Never use live credentials in this build.

## Build and verification

Use Rust 1.96.1, Node.js 24 and Python 3.12. Set `LNBITS_CORE_PATH` to an absolute path to the clean LNbits checkout linked above. In that checkout, run `uv sync --locked`, `npm ci --ignore-scripts` and `npx playwright install chromium`. From this repository run

    rustup target add wasm32-wasip2
    make check
    make test-integration PYTHON="$LNBITS_CORE_PATH/.venv/bin/python"
    (cd dist && shasum -a 256 -c SHA256SUMS)

The CI verify job checks formatting, Clippy on native and WASI targets, Rust tests, the release component, ZIP integrity, Wasmtime exports, manifest permissions and activation on a disposable LNbits host. Chromium exercises the LNbits wrapper at 1440 and 390 pixels. The harness adapts code from LNbits OfflinePOS and Twenty One. See the included licenses. The original tile image is from the linked Python extension.
