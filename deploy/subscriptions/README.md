# Hosted LabUI subscriptions

The existing Altare GitHub app can serve as the public entry point. It verifies a Clerk session and the paid user plan on each workspace request. Each subscriber receives a dedicated Rust engine and persistent library. The React dashboard, settings and tools run in the subscriber's browser. GitHub builds the engine and browser assets.

## Set up billing and identity

1. In [Clerk](https://clerk.com/docs/js-frontend/guides/billing/for-b2c), configure a production instance for the app's public domain, enable sign-up, and enable Billing for **Users**. Connect your Stripe payment account. Create one public paid recurring plan and choose its price. Use test mode for the first checkout.
2. Copy the publishable key, PEM JWT public key and paid plan slug. The gateway accepts Clerk v2 session tokens issued for its own HTTPS origin. During signing-key rotation update the public key in the gateway.
3. Only offer the paid plan configured below. Use the Clerk account menu for payment methods and cancellations. When the plan expires, access ends on the next session-token refresh. The library stays assigned to that account.

## Add workspace capacity

The **Altare subscription workspace** GitHub Actions workflow builds and tests a Linux image on pushes to this branch. Open its successful run and use its commit tag to pin a release. If the GHCR package is private, supply read-only registry credentials in Altare.

Create one [Altare Docker App](https://docs.altare.gg/apps/docker) per available subscription. Choose the following settings.

| Setting | Value |
| --- | --- |
| Image | `ghcr.io/mohannedkhairy/labui-workspace:<commit-sha>` |
| Port | `8080` |
| Data folder | `/data`, writable by UID 10001 |
| Start command | Use the image default |
| Previews | Off |
| LABUI_TOKEN | Generate a different random alphanumeric secret of at least 32 characters for each worker |
| LABUI_AI_KEY | An [Altare AI Platform](https://docs.altare.gg/inference) **API-credit** key dedicated to this workspace, with a spend limit and allowed models |
| LABUI_CHAT_MODEL | A text-generation model ID allowed by that key |
| LABUI_EMBED_MODEL | An embedding model ID allowed by that key |
| LABUI_EMBED_DIM | The number of dimensions returned by that embedding model |

Use a funded API-credit key for hosted application traffic. Configure quotas in the provider account. Uploading a paper sends extracted passages to the hosted embedding service. In Settings, the subscriber chooses whether chat and findings extraction may send research context. Text-based journal matching works on a fresh worker. Dense journal matching requires the SPECTER2 ONNX bundle in `/data/library/jfr/models/specter2-base-onnx`. Optional OCR assets belong in the workspace's model directory. A publisher-authorized Clarivate key can be supplied as `LABUI_DESKTOP_CLARIVATE_API_KEY` or the subscriber can import an official JCR CSV.

## Switch the public app

In the **existing GitHub app**, keep branch `deploy/altare-web`, Python 3.12, the repository root, start command `python deploy/altare.py` and health check `/healthz`. Set the install command to `python -m pip install -r deploy/requirements-subscriptions.txt`. Configure the following production variables together.

| Variable | Value |
| --- | --- |
| LABUI_EDITION | `subscriptions` |
| LABUI_PUBLIC_URL | The public HTTPS origin registered with Clerk, without a trailing slash |
| LABUI_PROXY_HOST | Keep the exact Altare proxy hostname if the working app needs it |
| CLERK_PUBLISHABLE_KEY | Clerk publishable key for that instance |
| CLERK_JWT_PUBLIC_KEY | Corresponding PEM verification key. Literal `\n` is accepted |
| LABUI_PAID_PLAN | Clerk paid user plan slug, e.g. `labui-pro` |
| LABUI_WORKERS | Ordered JSON array of workspace URLs and their private tokens |

For example, the shape of the pool variable is:

```json
[{"url":"https://workspace-01.go.altare.global","token":"REPLACE_WITH_THE_PRIVATE_WORKER_TOKEN"}]
```

Deploy the gateway and visit `/account`. Sign in, reserve capacity, and complete a test checkout. Open the dashboard and confirm Settings shows **Subscription**. Save a note, redeploy the worker, and reopen the note. Sign in as a second test subscriber and verify their library is separate. Test cancellation at the end of a paid period before enabling live payments.

## Operate the pool

Append new workers as capacity grows. The gateway checks the pool in order and holds a workspace for an hour when a signed-in user opens checkout. The first paid workspace request binds the volume to the Clerk user ID. The gateway fails closed if it cannot verify workers. Keep assigned workers online, with the same persistent data folder, and back up the entire volume including `.subscriber.sqlite`. Restore the entire volume together. Treat a change of Clerk instance as an account migration. For a departing subscriber, follow your retention policy before retiring their worker. Each new subscriber needs a fresh volume.

Changing the public app to subscription mode starts new subscriber libraries. Back up any existing owner library before changing the live configuration. The existing owner deployment remains available by selecting its previous install command and `LABUI_EDITION=private`.
