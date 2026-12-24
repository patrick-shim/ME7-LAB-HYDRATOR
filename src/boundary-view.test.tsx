import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { Boundary } from "./components/Boundary";

const failed = (whole: boolean) => {
  const boundary = new Boundary({ children: <p>page</p>, whole });
  Object.assign(boundary.state, Boundary.getDerivedStateFromError(new Error("rows is null")));
  return renderToStaticMarkup(<>{boundary.render()}</>);
};

describe("a page that fails while it is drawn", () => {
  it("says so with the reason and a way on, instead of leaving the window empty", () => {
    expect(renderToStaticMarkup(<Boundary><p>page</p></Boundary>)).toBe("<p>page</p>");
    expect(failed(false)).toMatch(/role="alert".*This page could not be shown\..*<code>rows is null<\/code>.*Show the page again<\/button>/s);
    expect(failed(true)).toMatch(/The window could not be shown\..*Open the window again<\/button>/s);
  });

  it("knows a failure that carries no error", () => {
    expect(Boundary.getDerivedStateFromError(undefined).error).not.toBeNull();
  });
});
