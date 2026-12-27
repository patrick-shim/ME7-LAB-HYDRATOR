import type { ReactNode } from "react";
import { renderToStaticMarkup } from "react-dom/server";

/** For tests: the markup, with a text's key pieces read as part of its sentence. */
export const rendered = (node: ReactNode): string => renderToStaticMarkup(node).replace(/<b class="key">(.*?)<\/b>/g, "$1");
