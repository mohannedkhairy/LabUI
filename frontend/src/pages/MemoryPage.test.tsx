import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";
import { MemoryCard } from "./MemoryPage";

const row = {
  memory_id:"m", content:"<script>unsafe</script>", memory_type:"hypothesis",
  created_at:1, source_session:"chat/a?b", source_query:"<question>", indexed:0,
};
function card(writable:boolean, indexed=0, session:string|null=row.source_session) {
  return renderToStaticMarkup(<MemoryCard item={{...row,indexed,source_session:session}}
    writable={writable} busy={false} follow={() => {}} act={() => {}} />);
}
it("renders escaped research text and opens the correct source conversation", () => {
  const html=card(true);
  expect(html).toContain("&lt;script&gt;unsafe&lt;/script&gt;");
  expect(html).toContain("&lt;question&gt;");
  expect(html).toContain('href="/research/chat?session=chat%2Fa%3Fb"');
  expect(html).toContain("hypothesis");
  expect(html).toContain("Index for semantic search");
  expect(html).toContain("Delete memory");
});
it("hides mutations for read-only libraries and offers no fake source or duplicate indexing", () => {
  expect(card(false)).not.toContain("<button");
  const html=card(true,1,null);
  expect(html).not.toContain("Index for semantic search");
  expect(html).toContain("Semantically indexed");
  expect(html).not.toContain("Open conversation");
});
