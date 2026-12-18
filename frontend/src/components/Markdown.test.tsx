import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";
import Markdown from "./Markdown";

const render = (text: string) =>
  renderToStaticMarkup(<Markdown text={text} sourceNumbers={[1, 2, 3]} onCite={() => {}} />);

it("only creates jumps for complete groups in this answer's sources", () => {
  expect(render("Claim [1 – 3]")).toContain("Jump to sources 1, 2, 3");
  for (const value of ["[1 – 9]", "[1,9]", "[9]", "[2](https://example.com)", "`a[1]`"]) {
    expect(render(value)).not.toContain("<button");
  }
});
