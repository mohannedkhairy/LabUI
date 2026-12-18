import { useId } from "react";

export const blankDetails = { authors:"", corresponding_author:"", target_journal:"", file_links:"" };
type Details = typeof blankDetails;

function lines(text: string) {
  return text.split(/\r?\n/).map(s => s.trim()).filter(Boolean);
}

export function manuscriptDetails(form: Details) {
  return {
    authors: lines(form.authors),
    corresponding_author: form.corresponding_author.trim(),
    target_journal: form.target_journal.trim(),
    file_links: lines(form.file_links),
  };
}

export function ManuscriptDetails({ form, onChange }: {
  form: Details;
  onChange: (data: Details) => void;
}) {
  const namesId = useId();
  const field = (key: keyof Details) => ({
    name:key, value:form[key], className:"settings-field mt-1",
    onChange:(event: React.ChangeEvent<HTMLInputElement | HTMLTextAreaElement>) =>
      onChange({ ...form, [key]:event.target.value }),
  });
  return <fieldset className="grid gap-3 border-t border-[var(--line)] pt-3">
    <legend className="pr-2 font-medium">Authors and submission plans (optional)</legend>
    <label>Authors <span className="settings-muted text-xs">One per line, in byline order</span>
      <textarea {...field("authors")} rows={3} /></label>
    <label>Corresponding author<input {...field("corresponding_author")} list={namesId}
      placeholder="Use the same name as in Authors" /></label>
    <datalist id={namesId}>{lines(form.authors).map((name,i) => <option key={i} value={name} />)}</datalist>
    <label>Target journal<input {...field("target_journal")} /></label>
    <label>File links <span className="settings-muted text-xs">One HTTP or HTTPS address per line</span>
      <textarea {...field("file_links")} rows={3} spellCheck={false} /></label>
  </fieldset>;
}
