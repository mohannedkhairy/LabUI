# LabUI WebUI on Altare

For the Rust dashboard, browser Settings, paid subscriber libraries and hosted AI, follow the [subscription deployment guide](subscriptions/README.md).

The private Python edition starts a fresh, single-owner library. It includes the Python WebUI and
uses the checked-in web assets. Your workstation, desktop app and existing research
data stay separate.

## Create the GitHub app

1. In [Altare](https://console.altare.gg/), choose **Apps → New app → GitHub repository**.
   Select **mohannedkhairy/LabUI** and **deploy/altare-web**.
2. Override automatic detection with the following settings. The repository also
   contains desktop and JavaScript projects, so check the selected runtime.

| Setting | Value |
| --- | --- |
| Runtime | Python 3.12 |
| Root | Repository root |
| Install | `python -m pip install -r deploy/requirements-altare.txt` |
| Build | Leave blank |
| Start | `python deploy/altare.py` |
| Health check | `/healthz` |
| Deployment policy | Ask me first |
| Previews | Off |

3. Add **LABUI_PASSWORD** to the app's production variables. Generate a unique,
   random password of at least 16 characters in a password manager. Keep it out
   of GitHub, logs and chat. The app refuses to start without it. If variables
   are only available after creating the app, save the variable under
   **Deployments → Settings** to start the next deploy.
4. Open the HTTPS address Altare provides. Sign in with **labui** and your
   password. Use a private browser window to verify the login prompt. The
   unauthenticated health check returns only `ok`.

The launcher reads `PORT` and the app's `ALTARE_URL`. Set `LABUI_PUBLIC_URL`
to the exact HTTPS origin if using a custom domain. The proxy must preserve
the original Host and send `X-Forwarded-Proto: https`. Use only the HTTPS
address. A raw port or different hostname will be rejected.

If the HTTPS address shows `Use the configured HTTPS address.` and the proxy
sends its own node name as Host, set `LABUI_PROXY_HOST` to that exact hostname
(for example `us-dal03.altare.global`). This also accepts plain HTTP requests
addressed to that node, so never enter the password on a raw `http://` port.
Remove the variable once the proxy preserves Host and protocol. Run one process
and one instance for SQLite and scheduled work.

## Check storage before adding real records

All library files live under `LABUI_DATA_DIR`, defaulting to
`.data/altare` under the repository root. A process restart reopens that
directory. A new deployment may replace the working directory. Confirm a
persistent folder with Altare and point `LABUI_DATA_DIR` there. Create a
throwaway note, redeploy the same branch and check that the note survives.
Keep separate backups. If storage does not survive a deploy, use this setup
only for testing until you have persistent storage.

## Features and diagnostics

The default profile runs Lab, equipment, Planner, notes, writing, submissions,
Scout, article refresh and text-based journal matching. It skips local AI
models, automatic PDF indexing, semantic search, chat and graph extraction.
The full-model readiness endpoint will report degraded status. Use
`/healthz` for the web service. For official Journal Impact Factors, use
**Journals → Import JCR CSV** or configure `JFR_CLARIVATE_API_KEY` as a
production variable. See [journal refresh](../docs/JOURNAL_RECOMMENDATIONS.md).

The full AI runtime needs a suitably sized machine, the root requirements,
graph language model, and a reachable private generation service. Only set
`LABUI_HOSTED_LIGHT=0` after provisioning those dependencies. See
[hosting](../docs/HOSTING.md). Never publish a workstation model port.

For a local check with the hosted dependencies, run
`python deploy/check_altare.py` from the repository root. It uses disposable
storage and simulated HTTPS requests. It does not contact Altare.

See [Altare App Hosting](https://docs.altare.gg/apps) for deployment settings,
logs, rollback and domains.
