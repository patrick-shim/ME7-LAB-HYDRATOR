/** How a page scrolls to something for you: smoothly, unless the system asks for less motion. */
export const scrollBehavior = (): ScrollBehavior => window.matchMedia?.("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth";
