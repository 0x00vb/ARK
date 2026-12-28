// A chart, drawn once for every place that shows one: a workbook, a section, a plugin. It takes the
// shape `ark-files` reads from a workbook: a type, and series with categories and values.

import { h } from "./dom.js";

const NS = "http://www.w3.org/2000/svg";
const SERIES = ["var(--accent)", "var(--seg-2)", "var(--seg-1)", "var(--seg-3)", "var(--seg-5)", "var(--seg-6)"];

function svg(name, attrs = {}, ...children) {
  const el = document.createElementNS(NS, name);
  for (const [key, value] of Object.entries(attrs)) el.setAttribute(key, value);
  for (const child of children.flat()) if (child != null) el.append(child instanceof Node ? child : document.createTextNode(String(child)));
  return el;
}

const number = (n) => Number(n).toLocaleString(undefined, { maximumFractionDigits: 2 });

export function chartFigure(chart, remote = false) {
  if (chart.type === "unsupported" || !(chart.series || []).some((s) => s.values?.length)) {
    return h("figure.sh-chart.unsupported", h("figcaption", h("h2", chart.title || "Chart unavailable"), h("p", `${chart.type === "unsupported" ? "This chart type" : "This chart"} is not shown here.`)));
  }
  const canvas = svg("svg", { viewBox: "0 0 720 360", role: "img", "aria-label": `${chart.title}, ${chart.type} chart` });
  canvas.append(svg("title", {}, chart.title));
  if (["pie", "doughnut"].includes(chart.type)) drawPie(canvas, chart);
  else if (["bar", "column"].includes(chart.type)) drawBars(canvas, chart, chart.type === "bar");
  else drawLines(canvas, chart);
  const pie = ["pie", "doughnut"].includes(chart.type);
  const legendItems = pie ? (chart.series[0].categories || chart.series[0].values.map((_, i) => String(i + 1))) : chart.series;
  const legend = h("ul.sh-chart-legend", legendItems.map((item, i) => h("li",
    h("span.sh-chart-key", { style: { "--series": SERIES[i % SERIES.length] }, dataset: { shape: String(i % 3), dash: String(i % 4) } }),
    h("span", pie ? item : (item.name || `Series ${i + 1}`)))));
  const categories = chart.series?.find((s) => s.categories?.length)?.categories || [];
  const rows = Array.from({ length: Math.max(categories.length, ...chart.series.map((s) => s.values?.length || 0)) }, (_, i) =>
    h("tr", h("th", categories[i] || String(i + 1)), chart.series.map((s) => h("td", s.values?.[i] == null ? "" : number(s.values[i])))));
  const table = h("table.sr-only", { "aria-label": `${chart.title} data` },
    h("thead", h("tr", h("th", "Category"), chart.series.map((s, i) => h("th", s.name || `Series ${i + 1}`)))), h("tbody", rows));
  const points = Math.max(...chart.series.map((s) => s.values?.length || 0));
  return h("figure.sh-chart", h("figcaption", h("h2", chart.title), h("p", `${chart.sheet} · ${points.toLocaleString()} point${points === 1 ? "" : "s"}`)),
    h("div.sh-chart-canvas", canvas), legend,
    chart.sampled ? h("p.sh-chart-note", { role: "status" }, "Showing a representative sample of 1,000 points.") : null,
    remote ? h("p.sh-chart-note", "To open or change this chart in its original app, use the computer that holds this project.") : null,
    table);
}

function domain(chart) {
  const values = chart.series.flatMap((s) => s.values || []).filter(Number.isFinite);
  let min = Math.min(0, ...values), max = Math.max(0, ...values);
  if (min === max) max = min + 1;
  return { min, max, y: (v) => 310 - (v - min) / (max - min) * 268 };
}

function axes(canvas, d, categories, horizontal = false) {
  canvas.append(svg("line", { x1: 56, y1: 310, x2: 690, y2: 310, class: "axis" }), svg("line", { x1: 56, y1: 30, x2: 56, y2: 310, class: "axis" }));
  if (!horizontal) {
    for (let i = 0; i <= 4; i++) {
      const y = 310 - i * 67;
      canvas.append(svg("line", { x1: 56, y1: y, x2: 690, y2: y, class: "grid" }), svg("text", { x: 48, y: y + 4, "text-anchor": "end", class: "tick" }, number(d.min + (d.max - d.min) * i / 4)));
    }
  }
  const step = Math.max(1, Math.ceil(categories.length / 8));
  categories.forEach((label, i) => {
    if (i % step) return;
    const x = 56 + (i + 0.5) / Math.max(1, categories.length) * 634;
    const text = String(label);
    canvas.append(svg("text", { x, y: 332, "text-anchor": "middle", class: "tick" }, text.length > 14 ? `${text.slice(0, 13)}…` : text));
  });
}

function drawBars(canvas, chart, horizontal = false) {
  const categories = chart.series.find((s) => s.categories?.length)?.categories || chart.series[0].values.map((_, i) => String(i + 1));
  const d = domain(chart);
  if (horizontal) {
    const values = chart.series.flatMap((s) => s.values || []).filter(Number.isFinite);
    const min = Math.min(0, ...values), max = Math.max(0, ...values);
    const x = (v) => 150 + (v - min) / Math.max(1e-9, max - min) * 540;
    const group = 280 / Math.max(1, categories.length);
    const height = Math.max(2, group * 0.72 / chart.series.length);
    for (let i = 0; i <= 4; i++) {
      const gx = 150 + i * 135;
      canvas.append(svg("line", { x1: gx, y1: 30, x2: gx, y2: 310, class: "grid" }), svg("text", { x: gx, y: 332, "text-anchor": "middle", class: "tick" }, number(min + (max - min) * i / 4)));
    }
    const zero = x(0);
    canvas.append(svg("line", { x1: zero, y1: 30, x2: zero, y2: 310, class: "axis" }));
    chart.series.forEach((series, si) => series.values.forEach((value, i) => {
      const y = 30 + i * group + group * 0.14 + si * height;
      canvas.append(svg("rect", { x: Math.min(x(value), zero), y, width: Math.max(1, Math.abs(x(value) - zero)), height, fill: SERIES[si % SERIES.length], rx: 1.5 }, svg("title", {}, `${categories[i] || i + 1}: ${number(value)}`)));
    }));
    const step = Math.max(1, Math.ceil(categories.length / 9));
    categories.forEach((label, i) => {
      if (i % step) return;
      const text = String(label);
      canvas.append(svg("text", { x: 142, y: 30 + (i + .5) * group + 4, "text-anchor": "end", class: "tick" }, text.length > 15 ? `${text.slice(0, 14)}…` : text));
    });
    return;
  }
  axes(canvas, d, categories);
  const group = 634 / Math.max(1, categories.length);
  const width = Math.max(2, group * 0.72 / chart.series.length);
  chart.series.forEach((series, si) => series.values.forEach((value, i) => {
    const x = 56 + i * group + group * 0.14 + si * width;
    const zero = d.y(0), y = d.y(value);
    canvas.append(svg("rect", { x, y: Math.min(y, zero), width, height: Math.max(1, Math.abs(zero - y)), fill: SERIES[si % SERIES.length], rx: 1.5 }, svg("title", {}, `${categories[i] || i + 1}: ${number(value)}`)));
  }));
}

function marker(x, y, index, title) {
  const color = SERIES[index % SERIES.length];
  const shape = index % 3;
  if (shape === 1) return svg("rect", { x: x - 3.5, y: y - 3.5, width: 7, height: 7, fill: color, transform: `rotate(45 ${x} ${y})` }, svg("title", {}, title));
  if (shape === 2) return svg("path", { d: `M${x} ${y - 4} L${x + 4} ${y + 3.5} L${x - 4} ${y + 3.5} Z`, fill: color }, svg("title", {}, title));
  return svg("circle", { cx: x, cy: y, r: 3.5, fill: color }, svg("title", {}, title));
}

function drawLines(canvas, chart) {
  const categories = chart.series.find((s) => s.categories?.length)?.categories || chart.series[0].values.map((_, i) => String(i + 1));
  const d = domain(chart);
  axes(canvas, d, categories);
  chart.series.forEach((series, si) => {
    const xs = series.x_values?.length ? series.x_values : series.values.map((_, i) => i);
    const xmin = Math.min(...xs), xmax = Math.max(...xs);
    const x = (v, i) => series.x_values?.length ? 56 + (v - xmin) / Math.max(1e-9, xmax - xmin) * 634 : 56 + (i + 0.5) / Math.max(1, series.values.length) * 634;
    const pts = series.values.map((v, i) => `${x(xs[i], i)},${d.y(v)}`).join(" ");
    if (chart.type === "area") canvas.append(svg("polygon", { points: `56,${d.y(0)} ${pts} 690,${d.y(0)}`, fill: SERIES[si % SERIES.length], opacity: 0.16 }));
    canvas.append(svg("polyline", { points: pts, fill: "none", stroke: SERIES[si % SERIES.length], "stroke-width": 2.2, "stroke-dasharray": ["", "7 4", "2 3", "10 3 2 3"][si % 4] }));
    series.values.forEach((v, i) => canvas.append(marker(x(xs[i], i), d.y(v), si, `${series.name}: ${number(v)}`)));
  });
}

function drawPie(canvas, chart) {
  const series = chart.series[0];
  const values = series.values.map((v) => Math.max(0, v));
  const total = values.reduce((a, b) => a + b, 0) || 1;
  let angle = -Math.PI / 2;
  values.forEach((value, i) => {
    const next = angle + value / total * Math.PI * 2;
    const r = 120, x1 = 360 + Math.cos(angle) * r, y1 = 180 + Math.sin(angle) * r, x2 = 360 + Math.cos(next) * r, y2 = 180 + Math.sin(next) * r;
    const large = next - angle > Math.PI ? 1 : 0;
    canvas.append(svg("path", { d: `M360 180 L${x1} ${y1} A${r} ${r} 0 ${large} 1 ${x2} ${y2} Z`, fill: SERIES[i % SERIES.length], stroke: "var(--bg)", "stroke-width": 2 },
      svg("title", {}, `${series.categories?.[i] || i + 1}: ${number(value)}`)));
    angle = next;
  });
  if (chart.type === "doughnut") canvas.append(svg("circle", { cx: 360, cy: 180, r: 62, fill: "var(--bg)" }));
}
