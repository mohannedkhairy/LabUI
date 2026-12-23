# LabUI WebUI on Altare

This branch starts a fresh, single-owner library. It includes the Python WebUI and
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
4. Open the HTTPS address Altare provides and enter your password on the
   sign-in page. The device stays signed in for 30 days, until you choose
   **Sign out**. Changing `LABUI_PASSWORD` signs out every device. Scripts can
   use HTTP Basic with the user name **labui**. The unauthenticated health check
   returns only `ok`.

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
If storage does not survive a deploy, use this setup only for testing until you
have persistent storage.

## Back up and restore

**Settings → Backup** downloads one ZIP file with the databases, notes,
manuscripts and, if you wish, the PDFs. Provider keys are left out. Download a
backup before each new version. A restore first checks the whole file and keeps a
copy of the present records, without the PDFs, under **Copies made before a
restore**. Files that are not in the backup stay where they are.

Deleted manuscripts stay under **Writing projects → Trash** for 30 days. The
**Versions** button in the editor holds earlier texts of each section, also of
deleted sections. Neither replaces a backup, since both live on the same server.

## Try a branch without touching your library

Create a second app from the branch with the settings above, its own password and
its own data folder, and leave `LABUI_PUBLIC_URL` unset or set it to the address of
that second app. Your own app and its records are not involved.

## Connect an AI provider

No AI model runs on the server. Chat, writing help, summaries and
meaning-based paper search use your own account with a provider, which bills
you directly.

1. Open **Settings** in the LabUI sidebar.
2. Under **AI providers**, paste an API key and choose **Connect**.
3. Under **Models**, check the suggested model for each task, save, and use
   **Test**. A test sends one very small request.

| Provider | Chat and writing | Paper search (embeddings) | Search ranking (reranker) |
| --- | --- | --- | --- |
| OpenRouter | Yes | Yes | Yes |
| Alibaba Model Studio | Yes | Yes | Yes |
| OpenAI | Yes | Yes | No |
| Anthropic | Yes | No | No |
| Other OpenAI-compatible service | Depends on the service | Depends on the service | Depends on the service |

Providers can be mixed, for example Anthropic for chat and OpenRouter for
search. Without an embedding model, search matches keywords. Embeddings must
have 1,024 dimensions, or come from a model that can shorten them. After a
change of embedding model, LabUI asks for confirmation and embeds the library
again in the background.

An Alibaba key works only in its own region, so choose the region of the key or
enter its workspace address. Coding-plan and token-plan keys are not meant for
applications. Use a Model Studio API key.

Keys are kept in `rag/ai-settings.json` in the data folder, readable only by the
app's user, and are never sent back to the browser. If storage does not survive a
deploy, set `OPENROUTER_API_KEY`, `DASHSCOPE_API_KEY`, `OPENAI_API_KEY` or
`ANTHROPIC_API_KEY` as a production variable instead. A key saved in Settings
takes precedence over the variable.

**Settings → AI usage** adds up the requests and tokens of each model, and the cost
where the provider reports it. Text that you draft or revise in the editor goes to
your writing model only. It is not used for web searches or research memory.

By default, new papers are summarized and findings from chats are saved
automatically with the background model. Clear the checkbox under **Models** to
stop this. For current Claude models, Anthropic's automatic fallback is on: if a
safety check declines a request, another Claude model may answer it.

## Features and diagnostics

Uploaded PDFs are read without OCR, so scanned files need selectable text. The
library status reports files that could not be read. The entity graph needs a
local model and is not available here. The research map works. For official
Journal Impact Factors, use **Journals → Import JCR CSV** or configure
`JFR_CLARIVATE_API_KEY` as a production variable. See
[journal refresh](../docs/JOURNAL_RECOMMENDATIONS.md). Use `/healthz` for the
web service.

For a local check with the hosted dependencies, run
`python deploy/check_altare.py` from the repository root. It uses disposable
storage and simulated HTTPS requests. It does not contact Altare.

See [Altare App Hosting](https://docs.altare.gg/apps) for deployment settings,
logs, rollback and domains.
