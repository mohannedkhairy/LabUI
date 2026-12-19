import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";
import ManuscriptPreview from "./ManuscriptPreview";

const render = (draft: string) => renderToStaticMarkup(<ManuscriptPreview
  draft={draft} projectId="wp_fixture" follow={() => {}} select={() => {}}
  sections={["intro","methods"]} rows={[{
    n:1, paper_id:"paper_one", citation_key:"cai2024", aliases:["old_key"], title:"A <result>",
  }]} />);

it("numbers aliases once in references, links sections, and leaves examples literal", () => {
  const html = render("See @old_key @paper_one @cai2024. [[methods|How]] and [Methods](methods.md).\n\n`@paper_one` person@cai2024.com @unknown");
  expect(html.match(/href="\/research\/paper\/paper_one\/view\?page=1"/g)).toHaveLength(3);
  expect(html.match(/A &lt;result&gt;/g)).toHaveLength(1);
  expect(html).toContain("<button>How</button>");
  expect(html).toContain("<button>Methods</button>");
  expect(html).toContain("<code>@paper_one</code>");
  expect(html).toContain("person@cai2024.com");
  expect(html).toContain("@unknown");
});

it("renders math without executable HTML, remote image loads or embedded credentials", () => {
  const html = render("$x^2$\n\n![caption](https://example.org/private?token=secret)\n\n![local](/api/rag/projects/wp_other/assets/asset_abc)\n\n<script>alert(1)</script>");
  expect(html).toContain('class="katex"');
  expect(html).not.toMatch(/<img|secret|<script|wp_other/);
});
