import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { HuntingQueries } from "./components/HuntingQueries";

const query = { title: "AI agents Defender found on e7lab-abc123", purpose: "The same check the app makes.", text: "// AI agents\nAgentsInfo\n| where Platform == \"LocalAgents\"" };

describe("advanced hunting queries on a step", () => {
  it("shows each query whole, with a Copy button and the way to advanced hunting", () => {
    const html = renderToStaticMarkup(<HuntingQueries queries={[query]} open onError={() => undefined} />);
    expect(html).toContain("Watch it in Defender advanced hunting (1 query)");
    expect(html).toContain("Copy query");
    expect(html).toContain("Open advanced hunting");
    expect(html).toContain("| where Platform == &quot;LocalAgents&quot;");
    expect(html).toContain("<details class=\"hunt\" open=\"\">");
  });

  it("stays folded on a step that is not waiting for you", () => {
    const html = renderToStaticMarkup(<HuntingQueries queries={[query, { ...query, title: "Every local AI agent" }]} open={false} onError={() => undefined} />);
    expect(html).toContain("(2 queries)");
    expect(html).not.toContain("open=\"\"");
  });
});
