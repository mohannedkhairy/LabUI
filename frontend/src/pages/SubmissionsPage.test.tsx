import { renderToStaticMarkup } from "react-dom/server";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { expect, it } from "vitest";
import { activeJournal, JournalsPanel, PublicationPath } from "./SubmissionsPage";
import type { Journal } from "../types";

const active = { id: "live", name: "Original", publisher: "ACS", impact_factor: 4.2, metadata_json: '{"jcr_year":2025}' } as Journal;
const inactive = { ...active, id: "old", name: "Archive", metadata_json: '{"active":false}' };

function panel(readOnly: boolean) {
  const client = new QueryClient();
  client.setQueryData(["journals"], [active, inactive]);
  client.setQueryData(["journal-trash"], [{id: "removed", name: "<Removed>", article_count: 6}]);
  return renderToStaticMarkup(<QueryClientProvider client={client}>
    <JournalsPanel readOnly={readOnly}/>
  </QueryClientProvider>);
}

it("shows inactive journals in history and limits new attempts and refresh to active targets", () => {
  expect([active, inactive].filter(activeJournal)).toEqual([active]);
  const html = panel(false);
  expect(html).toContain("Inactive");
  expect(html).toContain("IF 4.2 (JCR 2025)");
  expect(html).toContain("Import JCR CSV");
  expect(html.match(/>Edit<\/button>/g)).toHaveLength(2);
  expect(html).toContain("Electronic ISSN");
  expect(html).toContain("Print ISSN");
  expect(html.match(/Refresh articles/g)).toHaveLength(1);
  expect(html).toContain("Journal trash (1)");
  expect(html).toContain("&lt;Removed&gt; (removed) · Articles 6");
  expect(html).toContain(">Restore</button>");
});

it("disables journal mutations for a read-only desktop library", () => {
  const html = panel(true);
  for (const label of ["Restore", "Edit", "Delete", "Refresh articles", "Import JCR CSV", "Refresh all active journals"]) {
    expect(html).toMatch(new RegExp('<button[^>]*disabled[^>]*>' + label + '</button>'));
  }
});

it("shows the revision handoff, review loop and optional proofs on the publication path", () => {
  const html = renderToStaticMarkup(<PublicationPath />);
  expect(html).toContain("Draft → Internal review → Supervisor approval → Submitted → Peer review → Revisions → Revision submitted → Accepted → Proofs → Published");
  expect(html).toContain("return to peer review or go straight to acceptance");
  expect(html).toContain("Proofs are optional");
});
