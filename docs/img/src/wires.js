// Draws arrows between elements: <svg class="wires"> plus data-wire="fromId>toId:side:color:label".
// side is h (left to right) or v (top to bottom). Runs before the screenshot.
window.addEventListener("load", () => {
  const frame = document.getElementById("frame");
  const svg = frame.querySelector("svg.wires");
  if (!svg) return;
  const box = el => { const f = frame.getBoundingClientRect(), r = el.getBoundingClientRect(); return { l: r.left - f.left, t: r.top - f.top, r: r.right - f.left, b: r.bottom - f.top, cx: (r.left + r.right) / 2 - f.left, cy: (r.top + r.bottom) / 2 - f.top }; };
  const ns = "http://www.w3.org/2000/svg";
  const defs = document.createElementNS(ns, "defs");
  svg.appendChild(defs);
  const marker = color => {
    const id = "m" + color.replace(/[^a-z0-9]/gi, "");
    if (!defs.querySelector("#" + id)) {
      const m = document.createElementNS(ns, "marker");
      m.setAttribute("id", id); m.setAttribute("viewBox", "0 0 10 10"); m.setAttribute("refX", "9"); m.setAttribute("refY", "5");
      m.setAttribute("markerWidth", "7"); m.setAttribute("markerHeight", "7"); m.setAttribute("orient", "auto-start-reverse");
      const p = document.createElementNS(ns, "path"); p.setAttribute("d", "M0,0 L10,5 L0,10 z"); p.setAttribute("fill", color);
      m.appendChild(p); defs.appendChild(m);
    }
    return id;
  };
  for (const spec of (svg.dataset.wires || "").split(";").map(s => s.trim()).filter(Boolean)) {
    const [ends, side = "h", color = "#8a98ad", label = "", dash = ""] = spec.split("|");
    const [from, to] = ends.split(">").map(id => box(document.getElementById(id)));
    const path = document.createElementNS(ns, "path");
    let d, lx, ly, anchor = "middle";
    if (side === "h") {
      const x1 = from.r + 4, y1 = from.cy, x2 = to.l - 6, y2 = to.cy, mx = (x1 + x2) / 2;
      d = `M${x1},${y1} C${mx},${y1} ${mx},${y2} ${x2},${y2}`; lx = mx; ly = (y1 + y2) / 2 - 8;
    } else if (side === "v") {
      const x1 = from.cx, y1 = from.b + 4, x2 = to.cx, y2 = to.t - 6, my = (y1 + y2) / 2;
      d = `M${x1},${y1} C${x1},${my} ${x2},${my} ${x2},${y2}`; lx = (x1 + x2) / 2 + 10; ly = my + 5; anchor = "start";
    } else { // u: from the bottom of one back up into the bottom of another
      const x1 = from.cx, y1 = from.b + 4, x2 = to.cx, y2 = to.b + 6, low = Math.max(y1, y2) + 46;
      d = `M${x1},${y1} C${x1},${low} ${x2},${low} ${x2},${y2}`; lx = (x1 + x2) / 2; ly = low - 4;
    }
    path.setAttribute("d", d); path.setAttribute("fill", "none"); path.setAttribute("stroke", color); path.setAttribute("stroke-width", "2.2");
    if (dash) path.setAttribute("stroke-dasharray", "6 5");
    path.setAttribute("marker-end", `url(#${marker(color)})`);
    svg.appendChild(path);
    if (label) {
      const t = document.createElementNS(ns, "text");
      t.setAttribute("x", lx); t.setAttribute("y", ly); t.setAttribute("text-anchor", anchor);
      t.setAttribute("font-family", "Barlow SC"); t.setAttribute("font-size", "14"); t.setAttribute("font-style", "italic"); t.setAttribute("fill", color);
      t.setAttribute("paint-order", "stroke"); t.setAttribute("stroke", "#ffffff"); t.setAttribute("stroke-width", "5");
      t.textContent = label; svg.appendChild(t);
    }
  }
  document.body.dataset.ready = "1";
});
