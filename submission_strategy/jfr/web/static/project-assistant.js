// Shared by the Python WebUI and the bundled desktop renderer. Data from
// papers, notes, past answers and titles is rendered as literal text.
const labels = {
  brief: "Research brief", manuscript: "Claim and manuscript", draft: "Saved draft excerpts",
  experiments: "Experiments and results", tasks: "Open tasks", clips: "Highlights and notes",
  discussion: "Recent project discussions", papers: "Search project papers",
};
const fields = { objectives: "Objectives", hypothesis: "Hypotheses", findings: "Saved findings", questions: "Open questions" };
const defaults = ["brief", "manuscript", "draft", "experiments", "discussion", "papers"];
const starters = [
  "Which results support my hypothesis, and what evidence is still missing?",
  "Compare my experimental results with the linked papers. Identify conflicting evidence and give page references.",
  "What is missing from my discussion section? Separate published findings from my observations.",
  "Based on the open questions and recent experiments, what should I investigate next?",
];
function el(tag, text, cls) {
  const node = document.createElement(tag);
  if (text) node.textContent = text;
  if (cls) node.className = cls;
  return node;
}
function button(text, action, cls) {
  const node = el("button", text, cls);
  node.type = "button";
  node.onclick = action;
  return node;
}
async function api(path, token, data) {
  const headers = token ? { Authorization: "Bearer " + token } : {};
  if (data) headers["Content-Type"] = "application/json";
  const response = await fetch("/api/rag/" + path, {
    headers, method: data ? "PUT" : "GET", cache: "no-store",
    body: data ? JSON.stringify(data) : undefined,
  });
  const value = await response.json();
  if (!response.ok) throw Error(typeof value.detail === "string" ? value.detail : "The project could not be loaded or saved.");
  return value;
}

export function openProject({token, current, locked, question, model, answer}) {
  return new Promise(resolve => {
    const dialog = el("dialog", "", "project-assistant");
    dialog.setAttribute("aria-label", "Project assistant");
    const review = !!question;
    const top = el("header");
    top.append(el("h2", review ? "Review project context" : "Project assistant"));
    const select = el("select");
    select.setAttribute("aria-label", "Research project");
    select.disabled = true;
    select.add(new Option("Choose a writing project or manuscript", ""));
    const content = el("div", "", "pa-content");
    const status = el("p", "Loading projects…", "pa-status");
    status.setAttribute("role", "status");
    const foot = el("footer");
    const submit = button(review ? "Send question" : "Use project", apply, "pa-primary");
    submit.disabled = true;
    let snapshot = null, dirty = false, saving = false, sequence = 0, checks = {}, previews = {}, starter;
    const warn = text => { status.textContent = text; };
    const selection = () => ({
      parts: Object.keys(checks).filter(k => checks[k].checked && !checks[k].disabled),
      expanded: Object.keys(previews).filter(k => previews[k].open),
      starter: starter?.value || "",
    });
    function finish(result) {
      if (saving || (dirty && !window.confirm("Discard the unsaved changes to the project brief?"))) return;
      dialog.close();
      dialog.remove();
      window.removeEventListener("beforeunload", protect);
      window.removeEventListener("labui:before-navigate", navigate);
      resolve(result);
    }
    function navigate(event) {
      if (event.defaultPrevented) return;
      finish(null);
      if (dialog.open) event.preventDefault();
    }
    function protect(e) { if (dirty || saving) { e.preventDefault(); e.returnValue = true; } }
    function apply() {
      if (!snapshot || submit.disabled || dirty || saving) return;
      finish({ key: snapshot.key, title: snapshot.title, manuscript: snapshot.manuscript_id,
        revision: snapshot.revision, section:snapshot.section, ...selection() });
    }
    function update() {
      const { parts } = selection();
      submit.disabled = !parts.length || dirty || saving;
      const search = parts.includes("papers") && snapshot.papers.length;
      warn(saving ? "Saving brief…" : dirty ? "Save the brief to refresh your preview." :
        !parts.length ? "Select at least one source or add a research brief." :
        (search ? "Only matching passages from the listed papers can be added." : "Paper search is off.") +
        " Web search and global memory are off.");
    }
    function render(data, previous) {
      snapshot = data;
      checks = {};
      previews = {};
      starter = undefined;
      content.replaceChildren();
      if (review) {
        content.append(el("p", question, "pa-question"),
          el("p", "Send the question, project title and checked context to " + (model || "the configured model") + "."));
      }
      const card = el("details", "", "pa-brief");
      card.open = !review && !data.groups.brief;
      card.append(el("summary", "Edit research brief and papers"));
      const inputs = {};
      const ids = [...data.profile.papers];
      const changed = () => { dirty = true; update(); };
      const form = el("fieldset");
      for (const [name, label] of Object.entries(fields)) {
        const field = el("label",label);
        const input = inputs[name] = el("textarea");
        input.value = data.profile[name];
        input.rows = name === "findings" ? 4 : 2;
        input.maxLength = name === "findings" ? 4000 : 2000;
        input.oninput = changed;
        field.append(input);
        form.append(field);
      }
      if (answer && current?.key === data.key) {
        form.append(button("Add last answer to findings", () => {
          const field = inputs.findings;
          const text = [field.value,answer].filter(Boolean).join("\n\n");
          if (text.length > field.maxLength) { warn("Copy a shorter passage into Saved findings."); return; }
          field.value = text;
          changed();
          field.focus();
        }));
      }
      const pinned = el("div", "", "pa-pins");
      const redraw = () => {
        pinned.replaceChildren();
        for (const id of ids) {
          const title = data.papers.find(p => p.id === id)?.title || id;
          pinned.append(button("Remove · " + title, () => { ids.splice(ids.indexOf(id), 1); redraw(); changed(); }));
        }
      };
      redraw();
      const search = el("input");
      search.type = "search";
      search.placeholder = "Find a paper by title, author or citation key";
      search.setAttribute("aria-label","Find a project paper");
      const results = el("div","","pa-pins");
      let request = 0;
      search.oninput = () => {
        const n = ++request, q = search.value.trim();
        results.replaceChildren();
        if (q.length < 2) return;
        setTimeout(async () => {
          if (n !== request || !search.isConnected) return;
          try {
            const value = await api("cite/search?limit=6&q=" + encodeURIComponent(q),token);
            if (n !== request) return;
            for (const p of value.papers.filter(p=>p.paper_id)) {
              results.append(button("+ " + (p.title || p.paper_id), () => {
                if (ids.length >= 40) { warn("A brief can pin up to 40 papers."); return; }
                if (!ids.includes(p.paper_id)) { ids.push(p.paper_id); redraw(); changed(); }
                results.replaceChildren(); search.value = ""; request++;
              }));
            }
            if (!results.children.length) results.textContent = "No indexed paper found.";
          } catch (e) { if (n === request) results.textContent = e.message; }
        }, 200);
      };
      form.append(el("strong","Pinned papers"), pinned, search, results,
        button("Save brief", async () => {
          const profile = Object.fromEntries(Object.entries(inputs).map(([key,input])=>[key,input.value]));
          profile.papers = ids;
          saving = true; form.disabled = true; select.disabled = true; update();
          try {
            await api("project-context",token,{key:data.key, version:data.version, profile});
            dirty = false;
            const next = selection();
            // Include a newly written brief without re-enabling unchecked sources.
            if (checks.brief.disabled) next.parts.push("brief");
            await load(data.key, data.section, next);
          } catch (e) { warn(e.message); }
          finally {
            saving = false; form.disabled = false; select.disabled = locked || review;
            if (!dirty && snapshot) update();
          }
        },"pa-primary"));
      card.append(form);
      content.append(card,el("h3","Include with this question"));
      const state = previous || (current?.key === data.key ? current : {});
      const chosen = state.parts || defaults;
      if (data.sections.length) {
        const section = el("select");
        section.setAttribute("aria-label","Draft section");
        section.add(new Option("Draft overview · saved sections",""));
        for (const item of data.sections) section.add(new Option(item.title,item.slug));
        section.value = data.section;
        section.onchange = () => {
          if (dirty || saving) { section.value = data.section; warn("Save your brief before switching sections."); return; }
          const next = selection();
          if (!next.parts.includes("draft")) next.parts.push("draft");
          load(data.key, section.value, next);
        };
        content.append(section);
      }
      for (const [key,label] of Object.entries(labels)) {
        const text = data.groups[key] || "";
        const papers = key === "papers" ? data.papers : [];
        const row = el("div","","pa-row");
        const check = checks[key] = el("input");
        check.type = "checkbox";
        check.disabled = !text && !papers.length;
        check.checked = !check.disabled && chosen.includes(key);
        check.onchange = update;
        const title = el("label");
        title.append(check,document.createTextNode(label + (papers.length ? " (" + papers.length + ")" : "")));
        row.append(title);
        if (check.disabled) row.append(el("small","No saved items"));
        else {
          const details = previews[key] = el("details");
          details.open = !!state.expanded?.includes(key);
          const summary = el("summary","Preview");
          summary.setAttribute("aria-label","Preview " + label);
          details.append(summary);
          if (text) details.append(el("pre",text));
          if (papers.length) {
            details.append(el("p","Only matching passages from these papers can be retrieved. The question goes to the configured retrieval services."));
            for (const p of papers) details.append(el("p",p.title + " · " + p.id));
          }
          row.append(details);
        }
        content.append(row);
      }
      if (!data.manuscript_id) content.append(el("p","Choose Create manuscript in the writing editor to link this project and include experiments, tasks and clips."));
      if (!review) {
        starter = el("select");
        starter.setAttribute("aria-label","Suggested question");
        starter.add(new Option("Optional · start with a research question",""));
        for (const text of starters) starter.add(new Option(text,text));
        starter.value = previous?.starter || "";
        content.append(starter);
      }
      update();
    }
    async function load(key, section = "", previous) {
      const n = ++sequence;
      snapshot = null; submit.disabled = true; content.replaceChildren();
      warn(key ? "Reading saved project data…" : "Choose a project. Create one in Writing projects if needed.");
      if (!key) return;
      try {
        const data = await api("project-context/preview?key=" + encodeURIComponent(key) + "&section=" + encodeURIComponent(section),token);
        if (n === sequence && dialog.open) render(data,previous);
      } catch(e) {
        if (n !== sequence) return;
        warn(e.message);
        if (section) content.append(button("Return to draft overview",()=>load(key,"",previous)));
        else content.append(button("Retry",()=>load(key,"",previous)));
      }
    }
    select.onchange = () => {
      if (dirty && !window.confirm("Discard the unsaved changes to the project brief?")) { select.value=snapshot.key; return; }
      dirty = false; load(select.value);
    };
    window.addEventListener("beforeunload", protect);
    window.addEventListener("labui:before-navigate", navigate);
    dialog.oncancel = e => { e.preventDefault(); finish(null); };
    foot.append(button("Cancel",()=>finish(null)),submit);
    top.append(select);
    dialog.append(top,content,status,foot);
    document.body.append(dialog);
    dialog.showModal();
    api("project-context",token).then(rows => {
      for (const item of rows) {
        const prefix = item.key.startsWith("writing:") ? "Writing · " : "Manuscript · ";
        select.add(new Option(prefix + item.title,item.key));
      }
      select.disabled = locked || review;
      if (!rows.length) {
        select.disabled = true;
        warn("Create a writing project or manuscript in Writing & Publishing, then reopen Project assistant.");
        return;
      }
      select.value = current?.key || "";
      if (current?.key && !select.value) { warn("Project unavailable. Start a new conversation to change projects."); return; }
      load(select.value,current?.section);
    }).catch(e=>warn(e.message));
  });
}
