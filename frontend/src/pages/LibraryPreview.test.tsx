import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";
import { OrganizationPreview } from "./LibraryPage";

it("shows evidence and unresolved titles without controls that change the library", () => {
  const html = renderToStaticMarkup(<OrganizationPreview preview={{
    folder_suggestions: [{ paper_id: "one", title: "Salt", folder_id: "f", folder_name: "<Salt>", matched_terms: ["salt"] }],
    title_repairs: [
      { paper_id: "one", current: "⠁ Salt", suggested: "Salt", source_paper_id: "two", reason: "Same DOI" },
      { paper_id: "three", current: "F�ow", suggested: null, source_paper_id: null, reason: "Check PDF" },
    ],
  }} />);
  expect(html).toContain("Folder suggestions (1)");
  expect(html).toContain("&lt;Salt&gt;");
  expect(html).toContain("Title terms matched");
  expect(html).toContain("Title repairs (2)");
  expect(html).toContain("Suggested title — Salt");
  expect(html).toContain("Source paper two");
  expect(html).toContain("Manual review needed");
  expect(html).not.toMatch(/<button|<form/);
});
