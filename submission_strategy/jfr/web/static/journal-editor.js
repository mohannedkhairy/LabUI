// Shared by the WebUI and the desktop renderer. Only changed fields are sent.
const fields = [
  ["name", "Journal name", "text", true],
  ["publisher", "Publisher", "text", true],
  ["publisher_family", "Publisher family", "text", true],
  ["issn_print", "Print ISSN"],
  ["issn_electronic", "Electronic ISSN"],
  ["impact_factor", "Impact factor", "number"],
  ["access_model", "Access model", {subscription:"Subscription", hybrid:"Hybrid open access", full:"Fully open access"}],
  ["society_affiliation", "Society affiliation"],
  ["abstract_format", "Abstract format", {"":"Unspecified", flat:"Unstructured", structured_hmf:"Structured (HMF)"}],
  ["submission_url", "Submission URL"],
  ["scope_statement", "Journal scope", "textarea"],
];

function element(tag, text = "") {
  const node = document.createElement(tag);
  node.textContent = text;
  return node;
}

export function editJournal(id, token) {
  return new Promise(resolve => {
    const dialog = element("dialog");
    dialog.className = "journal-editor";
    dialog.setAttribute("aria-label", "Edit journal");
    const form = element("form");
    const heading = element("header");
    const identity = element("p", id);
    heading.append(element("h2", "Edit journal"), identity,
      element("p", "This updates the journal across submission history. Its articles stay linked."));
    const grid = element("fieldset");
    const controls = {};
    for (const [key, title, type = "text", required = false] of fields) {
      const label = element("label", title + (required ? " *" : ""));
      if (["name", "submission_url", "scope_statement"].includes(key)) label.className = "wide";
      const control = element(typeof type === "object" ? "select" : type === "textarea" ? "textarea" : "input");
      if (typeof type === "object") {
        for (const [value, text] of Object.entries(type)) control.add(new Option(text, value));
      } else if (type === "textarea") {
        control.rows = 3;
      } else {
        control.type = type;
        if (type === "number") { control.min = "0"; control.step = "any"; }
      }
      control.name = key;
      control.required = required;
      controls[key] = control;
      label.append(control);
      if (key === "publisher_family") label.append(element("small", "Used by journal recommendation rules."));
      grid.append(label);
    }

    const status = element("p");
    status.setAttribute("role", "status");
    const actions = element("footer");
    const cancel = element("button", "Cancel");
    const reload = element("button", "Reload latest");
    const save = element("button", "Save changes");
    cancel.type = reload.type = "button";
    save.type = "submit";
    actions.append(reload, cancel, save);
    form.append(heading, grid, status, actions);
    dialog.append(form);

    const path = "/api/journals/" + encodeURIComponent(id) + "/edit";
    const headers = token ? {Authorization: "Bearer " + token} : {};
    const initial = {};
    let revision, loading = false, saving = false;
    const changed = () => Object.keys(initial).filter(key => controls[key].value !== initial[key]);
    const canDiscard = () => !changed().length || window.confirm("Discard your unsaved journal changes?");
    function update() {
      grid.disabled = loading || saving || !revision;
      save.disabled = grid.disabled || !changed().length;
      cancel.disabled = saving;
      reload.disabled = loading || saving;
    }
    function finish(result) {
      dialog.close();
      dialog.remove();
      window.removeEventListener("beforeunload", protect);
      window.removeEventListener("labui:before-navigate", navigate);
      resolve(result);
    }
    function protect(event) {
      if (saving || changed().length) { event.preventDefault(); event.returnValue = true; }
    }
    function navigate(event) {
      if (event.defaultPrevented) return;
      if (saving || !canDiscard()) event.preventDefault();
      else finish(null);
    }
    async function request(changes) {
      const response = await fetch(path, {
        method: changes ? "PATCH" : "GET", cache: "no-store",
        headers: changes ? {...headers, "Content-Type": "application/json"} : headers,
        body: changes ? JSON.stringify(changes) : undefined,
      });
      const data = await response.json();
      if (!response.ok || data.id !== id || !data.revision) {
        throw Error(typeof data.detail === "string" ? data.detail : "Could not load or save this journal.");
      }
      return data;
    }
    async function load() {
      if (loading || saving || !canDiscard()) return;
      loading = true;
      status.textContent = "Loading journal…";
      reload.hidden = true;
      update();
      try {
        const data = await request();
        if (!dialog.open) return;
        revision = data.revision;
        identity.textContent = id + (data.inactive ? " · Inactive" : "");
        for (const [key, control] of Object.entries(controls)) {
          control.value = String(data[key] ?? "");
          initial[key] = control.value;
        }
        status.textContent = "";
      } catch (error) {
        status.textContent = error.message;
        reload.hidden = false;
      } finally {
        loading = false;
        update();
        if (dialog.open && revision) controls.name.focus();
      }
    }
    form.onsubmit = async event => {
      event.preventDefault();
      if (saving || loading || !revision || !changed().length) return;
      const changes = {base_revision: revision};
      for (const key of changed()) {
        const value = controls[key].value.trim();
        changes[key] = !value ? null : key === "impact_factor" ? Number(value) : value;
      }
      saving = true;
      status.textContent = "Saving…";
      update();
      try {
        finish(await request(changes));
      } catch (error) {
        status.textContent = error.message;
        reload.hidden = false;
        saving = false;
        update();
      }
    };
    form.oninput = update;
    cancel.onclick = () => { if (!saving && canDiscard()) finish(null); };
    dialog.oncancel = event => { event.preventDefault(); cancel.onclick(); };
    reload.onclick = load;
    document.body.append(dialog);
    window.addEventListener("beforeunload", protect);
    window.addEventListener("labui:before-navigate", navigate);
    dialog.showModal();
    load();
  });
}
