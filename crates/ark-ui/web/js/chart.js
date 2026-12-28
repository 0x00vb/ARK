// A chart, drawn once for every place that shows one: a workbook, a section, a plugin. It takes the
// shape `ark-files` reads from a workbook: a type, and series with categories and values. It is
// drawn at the width it has, so its text keeps its size.

import { h } from "./dom.js";
import { NUMBERS } from "./numbers.js";

const NS = "http://www.w3.org/2000/svg";
const SERIES = ["var(--accent)", "var(--seg-2)", "var(--seg-1)", "var(--seg-3)", "var(--seg-5)", "var(--seg-6)"];
const HEIGHT = 300, TOP = 12, FOOT = 28, LINE = 34, GAP = 8;
/// The widest a column gets.
const COLUMN = 44;

function svg(name, attrs = {}, ...children) {
  const el = document.createElementNS(NS, name);
  for (const [key, value] of Object.entries(attrs)) if (value != null) el.setAttribute(key, value);
  for (const child of children.flat()) if (child != null) el.append(child instanceof Node ? child : document.createTextNode(String(child)));
  return el;
}

const number = (n) => Number(n).toLocaleString(NUMBERS, { maximumFractionDigits: 2 });
const compact = new Intl.NumberFormat(NUMBERS, { notation: "compact", maximumFractionDigits: 1 });
const color = (i) => SERIES[i % SERIES.length];

let ruler;
function widthOf(text, size = 11) {
  ruler ||= document.createElement("canvas").getContext("2d");
  ruler.font = `${size}px ${getComputedStyle(document.body).fontFamily}`;
  return ruler.measureText(text).width;
}

/// `text`, cut to `room`. The whole of it is in the tip.
function fit(text, room, size) {
  if (widthOf(text, size) <= room) return text;
  let kept = [...text];
  while (kept.length > 1 && widthOf(`${kept.join("")}…`, size) > room) kept.pop();
  return `${kept.join("").trimEnd()}…`;
}

/// Round values from below the smallest to above the largest, zero among them. Whole ones for
/// whole values: half of something counted is not there.
export function ticks(values, wanted = 4) {
  const known = values.filter(Number.isFinite);
  const low = Math.min(0, ...known), high = Math.max(0, ...known);
  const rough = (high - low || 1) / wanted, unit = 10 ** Math.floor(Math.log10(rough));
  const step = Math.max(known.every(Number.isInteger) ? 1 : 0, [1, 2, 5, 10].map((n) => n * unit).find((n) => n >= rough));
  const from = Math.floor(low / step + 1e-9), to = Math.max(from + 1, Math.ceil(high / step - 1e-9));
  return Array.from({ length: to - from + 1 }, (_, i) => Number(((from + i) * step).toPrecision(12)));
}

const categoriesOf = (chart) => chart.series.find((s) => s.categories?.length)?.categories || (chart.series[0].x_values?.length ? chart.series[0].x_values.map(number) : chart.series[0].values.map((_, i) => String(i + 1)));
const valuesOf = (chart) => chart.series.flatMap((s) => s.values);

/// A drawing that follows the width of its place; `put` draws a chart in it. A series may bring
/// `texts`, its values as they are written, and the chart `names`, its categories in full. With
/// `press`, each mark is a button that calls it with its place.
export function plot() {
  let chart = null, press = null, names = [];
  const tip = h("div.chart-tip", { hidden: true, "aria-hidden": "true" });
  const place = h("div.chart-plot", tip);
  const said = (series, i) => series.texts?.[i] ?? (series.values[i] == null ? "" : number(series.values[i]));
  let focus = 0, width = 0;

  const show = (i, x, y) => {
    tip.replaceChildren(h("span.chart-tip-name", names[i] ?? ""), ...chart.series.filter((s) => s.values[i] != null).map((s) =>
      h("span.chart-tip-line", chart.series.length > 1 ? [h("span.chart-tip-key", { style: { "--series": color(chart.series.indexOf(s)) } }), h("span.chart-tip-series", s.name)] : null, h("strong", said(s, i)))));
    tip.hidden = false;
    // Over the mark, or beside it when there is no room over it.
    const wide = tip.offsetWidth, over = y >= tip.offsetHeight + GAP, aside = COLUMN / 2 + GAP;
    const left = over ? x - wide / 2 : x + aside + wide > width ? x - aside - wide : x + aside;
    tip.style.left = `${Math.min(Math.max(left, 0), Math.max(0, width - wide))}px`;
    tip.style.top = `${over ? y - tip.offsetHeight - GAP : y}px`;
  };
  const hide = () => { tip.hidden = true; for (const on of place.querySelectorAll("[data-on]")) delete on.dataset.on; };

  /// What is pressed and pointed at: the whole band of a category, not only its mark.
  function band(i, box, at, marks) {
    const label = `${names[i]}: ${chart.series.filter((s) => s.values[i] != null).map((s) => (chart.series.length > 1 ? `${s.name} ${said(s, i)}` : said(s, i))).join(", ")}`;
    const el = svg("g", { class: "chart-band", "data-at": i, ...(press ? { role: "button", tabindex: i === focus ? 0 : -1, "aria-label": label } : {}) },
      svg("rect", { ...box, class: "chart-hit", rx: 6 }), marks);
    // Nothing to add where the name and the value are written whole.
    const on = () => { hide(); el.dataset.on = ""; if (at) show(i, ...at); };
    el.addEventListener("pointerenter", on);
    // A finger that lifts leaves what it asked for.
    el.addEventListener("pointerleave", (e) => { if (press || e.pointerType !== "touch") hide(); });
    if (press) {
      el.addEventListener("click", () => press(i));
      el.addEventListener("focus", () => { for (const other of place.querySelectorAll(".chart-band")) other.setAttribute("tabindex", other === el ? 0 : -1); focus = i; if (el.matches(":focus-visible")) on(); });
      el.addEventListener("blur", hide);
      el.addEventListener("keydown", (e) => {
        if (e.key === "Enter" || e.key === " ") { e.preventDefault(); press(i); return; }
        const all = [...place.querySelectorAll(".chart-band")], here = all.indexOf(el);
        const to = { ArrowRight: here + 1, ArrowDown: here + 1, ArrowLeft: here - 1, ArrowUp: here - 1, Home: 0, End: all.length - 1 }[e.key];
        if (to === undefined) return;
        e.preventDefault(); e.stopPropagation();
        all[to]?.focus();
      });
    }
    return el;
  }

  function draw() {
    const had = place.contains(document.activeElement), pie = ["pie", "doughnut"].includes(chart.type);
    const canvas = svg("svg", { role: press ? "group" : "img", "aria-label": chart.title, focusable: "false" });
    const height = pie ? drawPie(canvas, chart, width) : chart.type === "bar" ? drawBars(canvas, chart, width, band, said) : chart.type === "scatter" ? drawPoints(canvas, chart, width) : drawUpright(canvas, chart, width, band);
    canvas.setAttribute("viewBox", `0 0 ${width} ${height}`);
    canvas.setAttribute("height", height);
    hide();
    place.replaceChildren(canvas, tip);
    if (had) place.querySelector(`[data-at="${focus}"]`)?.focus();
  }

  new ResizeObserver(([box]) => {
    const now = Math.round(box.contentRect.width);
    if (now && now !== width) requestAnimationFrame(() => { width = now; draw(); });
  }).observe(place);
  return { element: place, put: (next, pressed = null) => {
    chart = next; press = pressed; names = chart.names || categoriesOf(chart);
    focus = Math.min(focus, Math.max(0, names.length - 1));
    if (width) draw();
  } };
}

/// What each colour and shape is. Nothing for one series: the title says it.
function legendOf(items) {
  return h("ul.sh-chart-legend", { hidden: items.length < 2 }, items.map((item, i) => h("li",
    h("span.sh-chart-key", { style: { "--series": color(i) }, dataset: { shape: String(i % 3), dash: String(i % 4) } }), h("span", item))));
}

/// A chart with its legend, drawn again in place.
export function figure() {
  const { element, put } = plot(), whole = h("div.chart", element);
  return { element: whole, put: (chart, press) => { 
    put(chart, press);
    // The drawing stays where it is: moved, it would lose the focus.
    while (element.nextSibling) element.nextSibling.remove();
    whole.append(legendOf(chart.series.map((s) => s.name)), ...(press ? [] : [chartTable(chart, chart.title)]));
  } };
}

/// The values at the side, with a line across at each. Gives the scale and where the marks start.
function side(canvas, chart, width) {
  const steps = ticks(valuesOf(chart)), low = steps[0], high = steps.at(-1);
  const texts = steps.map((v) => compact.format(v));
  const left = Math.ceil(Math.max(...texts.map((t) => widthOf(t)))) + GAP;
  const y = (v) => HEIGHT - FOOT - (v - low) / (high - low) * (HEIGHT - FOOT - TOP);
  steps.forEach((v, i) => canvas.append(svg("line", { x1: left, x2: width, y1: y(v), y2: y(v), class: v === 0 ? "axis" : "grid" }),
    svg("text", { x: left - GAP, y: y(v) + 4, "text-anchor": "end", class: "tick" }, texts[i])));
  return { left, y };
}

/// Names under the marks, as many as fit without touching.
function under(canvas, names, x, slot) {
  const room = Math.min(110, Math.max(...names.map((n) => widthOf(n))));
  const every = Math.max(1, Math.ceil((room + 12) / slot));
  names.forEach((name, i) => { if (i % every === 0) canvas.append(svg("text", { x: x(i), y: HEIGHT - 8, "text-anchor": "middle", class: "tick" }, fit(name, 110))); });
}

/// A bar from zero, round only at its end.
function bar(x, y, w, h, end, fill) {
  const r = Math.min(4, w / 2, h / 2);
  const d = {
    top: `M${x} ${y + h}V${y + r}Q${x} ${y} ${x + r} ${y}H${x + w - r}Q${x + w} ${y} ${x + w} ${y + r}V${y + h}Z`,
    bottom: `M${x} ${y}V${y + h - r}Q${x} ${y + h} ${x + r} ${y + h}H${x + w - r}Q${x + w} ${y + h} ${x + w} ${y + h - r}V${y}Z`,
    right: `M${x} ${y}H${x + w - r}Q${x + w} ${y} ${x + w} ${y + r}V${y + h - r}Q${x + w} ${y + h} ${x + w - r} ${y + h}H${x}Z`,
    left: `M${x + w} ${y}H${x + r}Q${x} ${y} ${x} ${y + r}V${y + h - r}Q${x} ${y + h} ${x + r} ${y + h}H${x + w}Z`,
  }[end];
  return svg("path", { d, fill, class: "chart-mark" });
}

/// Columns, lines and areas: categories along the foot.
function drawUpright(canvas, chart, width, band) {
  const names = categoriesOf(chart), { left, y } = side(canvas, chart, width);
  const slot = (width - left) / Math.max(1, names.length), x = (i) => left + (i + 0.5) * slot;
  const columns = chart.type === "column", many = chart.series.length;
  const wide = Math.max(1, Math.min(COLUMN, (slot * 0.72 - (many - 1) * 2) / many));
  under(canvas, names, x, slot);
  if (!columns) chart.series.forEach((series, si) => {
    // A value that is not there breaks the line.
    const runs = [[]];
    series.values.forEach((v, i) => { if (v == null) runs.push([]); else runs.at(-1).push([x(i), y(v)]); });
    for (const run of runs.filter((r) => r.length)) {
      const points = run.map((p) => p.join(",")).join(" ");
      if (chart.type === "area") canvas.append(svg("polygon", { points: `${run[0][0]},${y(0)} ${points} ${run.at(-1)[0]},${y(0)}`, fill: color(si), opacity: 0.14 }));
      canvas.append(svg("polyline", { points, class: "chart-line", stroke: color(si), "stroke-dasharray": ["", "7 4", "2 3", "10 3 2 3"][si % 4] }));
    }
  });
  names.forEach((_, i) => {
    const marks = chart.series.map((series, si) => {
      const v = series.values[i];
      if (v == null) return null;
      if (!columns) return marker(x(i), y(v), si, slot < 40);
      if (v === 0) return null;
      const from = x(i) - (many * wide + (many - 1) * 2) / 2 + si * (wide + 2);
      return bar(from, Math.min(y(v), y(0)), wide, Math.max(1, Math.abs(y(0) - y(v))), v < 0 ? "bottom" : "top", color(si));
    });
    const high = Math.min(...chart.series.map((s) => y(Math.max(0, s.values[i] ?? 0))));
    canvas.append(band(i, { x: x(i) - slot / 2, y: TOP, width: slot, height: HEIGHT - FOOT - TOP }, [x(i), high], marks));
  });
  return HEIGHT;
}

/// One line for each category, its name before and its value after.
function drawBars(canvas, chart, width, band, said) {
  const names = categoriesOf(chart), many = chart.series.length, thick = many > 1 ? 10 : 16;
  const line = Math.max(LINE, many * (thick + 2) + 12);
  const texts = chart.series.flatMap((s) => s.values.map((_, i) => said(s, i)));
  const left = Math.min(width * 0.36, Math.max(...names.map((n) => widthOf(n, 13))) + 20);
  const right = Math.max(...texts.map((t) => widthOf(t, 13))) + GAP;
  const values = valuesOf(chart).filter(Number.isFinite), low = Math.min(0, ...values), high = Math.max(0, ...values);
  const before = low < 0 ? right : 0;
  const x = (v) => left + before + (v - low) / (high - low || 1) * Math.max(24, width - left - before - right);
  if (low < 0) canvas.append(svg("line", { x1: x(0), x2: x(0), y1: 0, y2: names.length * line, class: "axis" }));
  names.forEach((name, i) => {
    const top = i * line, first = top + (line - many * (thick + 2) + 2) / 2;
    const shown = fit(name, left - 18, 13);
    const marks = [svg("text", { x: 4, y: top + line / 2 + 4.5, class: "chart-name" }, shown)];
    chart.series.forEach((series, si) => {
      const v = series.values[i];
      if (v == null) return;
      const y = first + si * (thick + 2), from = Math.min(x(v), x(0)), w = Math.abs(x(v) - x(0));
      if (w) marks.push(bar(from, y, Math.max(1, w), thick, v < 0 ? "left" : "right", color(si)));
      marks.push(svg("text", { x: v < 0 ? from - 6 : from + w + 6, y: y + thick / 2 + 4.5, "text-anchor": v < 0 ? "end" : "start", class: "chart-value" }, said(series, i)));
    });
    canvas.append(band(i, { x: 0, y: top, width, height: line }, shown === name && many === 1 ? null : [left, top], marks));
  });
  return Math.max(1, names.length) * line;
}

function marker(x, y, index, quiet = false) {
  const at = { fill: color(index), class: quiet ? "chart-dot quiet" : "chart-dot" };
  const shape = index % 3;
  if (shape === 1) return svg("rect", { x: x - 4, y: y - 4, width: 8, height: 8, transform: `rotate(45 ${x} ${y})`, ...at });
  if (shape === 2) return svg("path", { d: `M${x} ${y - 4.5} L${x + 4.5} ${y + 4} L${x - 4.5} ${y + 4} Z`, ...at });
  return svg("circle", { cx: x, cy: y, r: 4, ...at });
}

function drawPoints(canvas, chart, width) {
  const { left, y } = side(canvas, chart, width);
  const across = chart.series.map((s) => (s.x_values?.length ? s.x_values : s.values.map((_, i) => i + 1)));
  const steps = ticks(across.flat()), low = steps[0], high = steps.at(-1), x = (v) => left + GAP + (v - low) / (high - low) * (width - left - 3 * GAP);
  for (const v of steps) canvas.append(svg("text", { x: x(v), y: HEIGHT - 8, "text-anchor": "middle", class: "tick" }, compact.format(v)));
  chart.series.forEach((series, si) => series.values.forEach((v, i) => {
    if (v == null) return;
    const mark = marker(x(across[si][i]), y(v), si);
    mark.append(svg("title", {}, `${series.name}: ${number(across[si][i])}, ${number(v)}`));
    canvas.append(mark);
  }));
  return HEIGHT;
}

/// The chart of a workbook, with its title, legend and the table that says it in words.
export function chartFigure(chart, remote = false) {
  if (chart.type === "unsupported" || !(chart.series || []).some((s) => s.values?.length)) {
    return h("figure.sh-chart.unsupported", h("figcaption", h("h2", chart.title || "Chart unavailable"), h("p", `${chart.type === "unsupported" ? "This chart type" : "This chart"} is not shown here.`)));
  }
  const pie = ["pie", "doughnut"].includes(chart.type);
  const legend = legendOf(pie ? categoriesOf(chart) : chart.series.map((s, i) => s.name || `Series ${i + 1}`));
  const { element, put } = plot();
  put({ ...chart, title: `${chart.title}, ${chart.type} chart` });
  const points = Math.max(...chart.series.map((s) => s.values?.length || 0));
  return h("figure.sh-chart", h("figcaption", h("h2", chart.title), h("p", `${chart.sheet} · ${points.toLocaleString(NUMBERS)} point${points === 1 ? "" : "s"}`)),
    element, legend,
    chart.sampled ? h("p.sh-chart-note", { role: "status" }, "Showing a representative sample of 1,000 points.") : null,
    remote ? h("p.sh-chart-note", "To open or change this chart in its original app, use the computer that holds this project.") : null,
    chartTable(chart, chart.title));
}

/// The same in a table, for who does not see the drawing.
function chartTable(chart, title) {
  const categories = chart.series.find((s) => s.categories?.length)?.categories || [];
  const rows = Array.from({ length: Math.max(categories.length, ...chart.series.map((s) => s.values?.length || 0)) }, (_, i) =>
    h("tr", h("th", categories[i] || String(i + 1)), chart.series.map((s) => h("td", s.texts?.[i] ?? (s.values?.[i] == null ? "" : number(s.values[i]))))));
  return h("table.sr-only", { "aria-label": `${title} data` },
    h("thead", h("tr", h("th", "Category"), chart.series.map((s, i) => h("th", s.name || `Series ${i + 1}`)))), h("tbody", rows));
}

function drawPie(canvas, chart, width) {
  const series = chart.series[0], cx = width / 2, cy = HEIGHT / 2, r = Math.min(120, width / 2 - GAP);
  const values = series.values.map((v) => Math.max(0, v || 0)), total = values.reduce((a, b) => a + b, 0) || 1;
  const at = (angle) => `${cx + Math.cos(angle) * r} ${cy + Math.sin(angle) * r}`;
  let angle = -Math.PI / 2;
  values.forEach((value, i) => {
    const title = svg("title", {}, `${series.categories?.[i] || i + 1}: ${number(value)}`), look = { fill: color(i), stroke: "var(--bg)", "stroke-width": 2 };
    const next = angle + value / total * Math.PI * 2;
    // An arc back to where it starts draws nothing.
    if (value === total) canvas.append(svg("circle", { cx, cy, r, ...look }, title));
    else if (value) canvas.append(svg("path", { d: `M${cx} ${cy} L${at(angle)} A${r} ${r} 0 ${next - angle > Math.PI ? 1 : 0} 1 ${at(next)} Z`, ...look }, title));
    angle = next;
  });
  if (chart.type === "doughnut") canvas.append(svg("circle", { cx, cy, r: r / 2, fill: "var(--bg)" }));
  return HEIGHT;
}
