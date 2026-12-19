# Project assistant

Open **Research & AI → Chat & agents → New chat → Project assistant** in the WebUI or desktop app. Choose a writing project or a manuscript. You can also start from the writing editor or manuscript record using its **Ask about** link. Save the draft first so the assistant can read the latest changes.

## Set up the project

1. Open **Edit research brief and papers**. Record your objectives, hypotheses, findings and open questions. Search for papers by title, author or citation key. Choose **Save brief**.
2. Check the sources you want to include. Use **Preview** to inspect each group. For a writing project, choose a saved section or use the overview. A linked tracker manuscript brings in its experiments, open tasks, highlights and paper links. Choose **Create manuscript** in the writing editor to establish that link. Use **Update manuscript** to copy later changes to the linked record.
3. Choose a suggested question or write your own, then choose **Use project**. For example, ask “Which of my results contradict the papers I selected, and what evidence would resolve the disagreement?”
4. Choose **Review** in the WebUI or **Review & send** on desktop. The preview panels you opened stay expanded. Check the question, model and sources before **Send question**. Cancel leaves the question available for editing. If the underlying records changed, reopen the review to refresh them.

For a results-only question, select **Research brief** and **Experiments and results**, expand their previews and uncheck **Search project papers**. Academic Chat can use the saved observations without an indexed paper. A generation model is still needed for an answer. Only retrieved paper excerpts have numbered citations.

To preserve an insight, reopen **Project assistant**, use **Add last answer to findings**, edit the text and save the brief. Check the original evidence before treating an answer as a finding.

## What the model receives

- The project title and checked text groups accompany the current question. The assistant uses the saved draft. It cannot see unsaved editor changes. Long excerpts show a truncation marker.
- **Search project papers** allows retrieval from pinned papers, draft citations, linked experiments, paper links and clips. Preview lists the eligible library papers. The exact passages depend on the question and are retrieved after sending. Without eligible papers, the assistant uses the checked project text alone. Uncheck paper search to work without an embedding service.
- If LM Studio cannot rerank the WebUI’s search results, a warning appears above the answer. The assistant still uses the selected papers and combines their title, keyword, vector and graph matches. The Rust engine keeps its explicit reranking setting.
- Project questions skip web search, shared research memory and automatic memory extraction. The configured model receives the selected text and any retrieved passages. Configured embedding and reranking services can process the question and candidate passages. Prior answers and excerpts may quote sensitive material.
- **Recent project discussions** includes up to four completed exchanges from the latest twelve project conversations, with a 4,000-character limit. Turn this off to omit previous discussions. Start a new chat to switch projects. Graph-scoped questions and external attachments remain separate.
- The overview samples up to 40 registered sections, 1,800 characters each and 6,000 characters total. A focused section can use all 6,000. The preview considers up to 12 experiments, 12 open tasks, 16 clips and 80 unique candidate paper IDs. The editable brief can pin 40 papers.

## Storage and compatibility

Writing projects and manuscript records have separate briefs. A linked writing project can read its manuscript's records, while each keeps its own findings and chat history. Each installation stores briefs and conversation associations in its own RAG data directory in `project-assistant.db`. Conversations remain in `memory.db`. There is no automatic synchronization between the WebUI and desktop libraries.

Both backends implement `GET` and `PUT /api/rag/project-context`, `GET /api/rag/project-context/preview` and the optional `project` field on `POST /api/rag/query`. The request contains the project key, group names, selected section and preview revision. The server reloads the selection and checks the revision before generation. Brief edits require the version read by the editor. The desktop requires a writable library for project conversations.
