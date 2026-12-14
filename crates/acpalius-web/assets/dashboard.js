// The dashboard's charts. Numbers come as JSON from the panel; names are
// written as text, never as markup.
(() => {
  const root = document.getElementById("charts");
  if (!root) return;

  const NS = "http://www.w3.org/2000/svg";
  const SECONDS = { "15m": 900, "30m": 1800, "1h": 3600, "6h": 21600, "24h": 86400 };
  const HEIGHT = 180;
  const PAD = { top: 8, right: 8, bottom: 20, left: 40 };
  let range = "1h";

  const el = (tag, className, text) => {
    const node = document.createElement(tag);
    if (className) node.className = className;
    if (text !== undefined) node.textContent = text;
    return node;
  };
  const svg = (tag, attributes) => {
    const node = document.createElementNS(NS, tag);
    for (const [name, value] of Object.entries(attributes)) node.setAttribute(name, value);
    return node;
  };
  const clock = (seconds) =>
    new Date(seconds * 1000).toLocaleTimeString(document.documentElement.lang, {
      hour: "2-digit",
      minute: "2-digit",
    });
  // The next 1, 2 or 5 times a power of ten above the largest value.
  const niceMax = (value) => {
    if (value <= 0) return 1;
    const power = 10 ** Math.floor(Math.log10(value));
    return [1, 2, 5, 10].map((step) => step * power).find((step) => step >= value);
  };
  const format = (value) => (Math.round(value * 100) / 100).toString();
  // The daemon names series in English; a network one starts with its interface.
  const translated = (name) => {
    const words = name.split(" ");
    const known = words.pop();
    words.push(root.getAttribute(`data-name-${known}`) ?? known);
    return words.join(" ");
  };

  function legend(series, unit) {
    const list = el("div", "acp-legend");
    series.forEach((entry, index) => {
      const item = el("span", "acp-legend-item");
      item.append(el("span", `acp-key acp-bg${index + 1}`), el("span", "", entry.name));
      const last = entry.values[entry.values.length - 1];
      item.append(el("strong", "", `${format(last)}${unit}`));
      list.append(item);
    });
    return list;
  }

  // The same numbers as a table, for reading without colours or a pointer.
  function table(times, series) {
    const details = el("details", "mt-1");
    details.append(el("summary", "text-secondary", "⊞"));
    const box = el("div", "table-responsive acp-data");
    const made = el("table", "table table-sm");
    const head = el("tr");
    head.append(el("th", "", "⏱"), ...series.map((entry) => el("th", "text-end", entry.name)));
    made.append(head);
    times.forEach((time, index) => {
      const row = el("tr");
      row.append(el("td", "", clock(time)));
      row.append(...series.map((entry) => el("td", "text-end", format(entry.values[index]))));
      made.append(row);
    });
    box.append(made);
    details.append(box);
    return details;
  }

  function draw(container, times, series) {
    const open = container.querySelector("details")?.open;
    const unit = container.dataset.unit;
    series = series.map((entry) => ({ ...entry, name: translated(entry.name) }));
    container.replaceChildren();
    if (times.length === 0 || series.length === 0) {
      container.append(el("p", "text-secondary mb-0", root.dataset.empty));
      return;
    }
    container.append(legend(series, unit));

    const width = Math.max(container.clientWidth, 240);
    const max =
      Number(container.dataset.max) || niceMax(Math.max(...series.flatMap((s) => s.values)));
    const inner = width - PAD.left - PAD.right;
    const plot = HEIGHT - PAD.top - PAD.bottom;
    // The time axis is the chosen range, so a short history stays short.
    const end = times[times.length - 1];
    const seconds = SECONDS[range];
    const start = end - seconds;
    const x = (time) => PAD.left + ((time - start) / seconds) * inner;
    const y = (value) => PAD.top + plot - (Math.min(value, max) / max) * plot;

    const chart = svg("svg", { width, height: HEIGHT, role: "img" });
    for (const share of [0, 0.5, 1]) {
      const at = y(max * share);
      chart.append(
        svg("line", { class: "acp-grid", x1: PAD.left, x2: width - PAD.right, y1: at, y2: at }),
      );
      const label = svg("text", { class: "acp-tick", x: PAD.left - 6, y: at + 4, "text-anchor": "end" });
      label.textContent = format(max * share);
      chart.append(label);
    }
    for (const [time, anchor] of [[start, "start"], [start + seconds / 2, "middle"], [end, "end"]]) {
      const label = svg("text", { class: "acp-tick", x: x(time), y: HEIGHT - 4, "text-anchor": anchor });
      label.textContent = clock(time);
      chart.append(label);
    }
    series.forEach((entry, index) => {
      const points = entry.values.map((value, i) => `${x(times[i])},${y(value)}`);
      // A lone point still shows.
      if (points.length === 1) points.push(points[0]);
      chart.append(svg("polyline", { class: `acp-line acp-s${index + 1}`, points: points.join(" ") }));
    });
    const cross = svg("line", { class: "acp-cross", x1: 0, x2: 0, y1: PAD.top, y2: PAD.top + plot });
    chart.append(cross);

    const tip = el("div", "acp-tip");
    tip.hidden = true;
    const holder = el("div", "acp-plot");
    holder.append(chart, tip);
    holder.addEventListener("pointermove", (event) => {
      const at = event.clientX - chart.getBoundingClientRect().left;
      let nearest = 0;
      times.forEach((time, i) => {
        if (Math.abs(x(time) - at) < Math.abs(x(times[nearest]) - at)) nearest = i;
      });
      const position = x(times[nearest]);
      cross.setAttribute("x1", position);
      cross.setAttribute("x2", position);
      cross.classList.add("acp-shown");
      tip.replaceChildren(el("div", "text-secondary", clock(times[nearest])));
      series.forEach((entry, index) => {
        const row = el("div", "acp-legend-item");
        row.append(el("span", `acp-key acp-bg${index + 1}`), el("span", "", entry.name));
        row.append(el("strong", "ms-auto", `${format(entry.values[nearest])}${unit}`));
        tip.append(row);
      });
      tip.hidden = false;
      const left = position > width / 2 ? position - tip.offsetWidth - 10 : position + 10;
      tip.style.left = `${left}px`;
    });
    holder.addEventListener("pointerleave", () => {
      tip.hidden = true;
      cross.classList.remove("acp-shown");
    });
    container.append(holder);
    const data = table(times, series);
    data.open = Boolean(open);
    container.append(data);
  }

  // One measure per list, so one colour and no legend.
  function bars(box, sites, field) {
    const ordered = [...sites].sort((a, b) => b[field] - a[field]).slice(0, 5);
    box.replaceChildren();
    if (ordered.length === 0) {
      box.append(el("p", "text-secondary mb-0", root.dataset.empty));
      return;
    }
    const max = Math.max(...ordered.map((site) => site[field]), 1);
    for (const site of ordered) {
      const row = el("div", "acp-bar-row");
      const track = el("div");
      const bar = el("div", "acp-bar acp-bg1");
      bar.style.width = `${(site[field] / max) * 100}%`;
      track.append(bar);
      row.append(el("span", "", site.user), track, el("strong", "", format(site[field])));
      box.append(row);
    }
  }

  let last = null;
  function paint() {
    if (!last) return;
    for (const container of root.querySelectorAll("[data-chart]")) {
      // Leave a chart alone while it is being read.
      if (container.querySelector(".acp-plot:hover")) continue;
      draw(container, last.times, last[container.dataset.chart]);
    }
    bars(document.getElementById("sites-memory"), last.sites, "memory_mb");
    bars(document.getElementById("sites-cpu"), last.sites, "cpu_pct");
    document.getElementById("disk-used").textContent = `${last.disk_used_pct}%`;
  }

  async function json(url) {
    const response = await fetch(url, { headers: { accept: "application/json" } });
    if (!response.ok) throw new Error(response.status);
    return response.json();
  }

  async function loadMetrics() {
    const asked = range;
    try {
      const metrics = await json(`/dashboard/metrics?range=${asked}`);
      if (asked !== range) return;
      last = metrics;
      paint();
    } catch {
      for (const container of root.querySelectorAll("[data-chart]")) {
        container.replaceChildren(el("p", "text-secondary mb-0", root.dataset.down));
      }
    }
  }

  document.getElementById("ranges").addEventListener("click", (event) => {
    const button = event.target.closest("[data-range]");
    if (!button) return;
    range = button.dataset.range;
    for (const other of button.parentElement.children) {
      other.classList.toggle("active", other === button);
    }
    loadMetrics();
  });
  window.addEventListener("resize", paint);

  const every = (work, seconds) => {
    work();
    setInterval(() => {
      if (!document.hidden) work();
    }, seconds * 1000);
  };
  every(loadMetrics, 10);
})();
