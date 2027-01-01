// The dashboard's charts. Numbers come as JSON from the panel; names are
// written as text, never as markup.
(() => {
  const root = document.getElementById("charts");
  if (!root) return;

  const SECONDS = { "15m": 900, "30m": 1800, "1h": 3600, "6h": 21600, "24h": 86400 };
  const HEIGHT = 180;
  let range = "1h";

  const el = (tag, className, text) => {
    const node = document.createElement(tag);
    if (className) node.className = className;
    if (text !== undefined) node.textContent = text;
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

  // The colours are the design tokens, read once: uPlot needs real values.
  const token = (name) => getComputedStyle(document.documentElement).getPropertyValue(name).trim();

  // The same numbers as a table, for reading without colours or a pointer.
  function table(times, series) {
    const details = el("details", "mt-1");
    details.append(el("summary", "text-secondary", "⊞"));
    const box = el("div", "table-responsive acp-data");
    const made = el("table", "table table-sm");
    const head = el("tr");
    head.append(el("th", "", "⏱"), ...series.map((entry) => el("th", "text-end", entry.name)));
    const top = el("thead");
    top.append(head);
    made.append(top);
    const body = el("tbody");
    times.forEach((time, index) => {
      const row = el("tr");
      row.append(el("td", "", clock(time)));
      row.append(...series.map((entry) => el("td", "text-end", format(entry.values[index]))));
      body.append(row);
    });
    made.append(body);
    box.append(made);
    details.append(box);
    return details;
  }

  const plots = new Map();

  // With no pointer on a chart the legend shows the last reading.
  const rest = (u) => {
    if (u.cursor.idx == null && u.data[0].length) u.setLegend({ idx: u.data[0].length - 1 }, false);
  };

  function options(container, series, width, max, unit) {
    const mono = token("--cp-font-mono");
    const axis = {
      stroke: token("--cp-text-muted"),
      font: `11px ${mono}`,
      grid: { stroke: token("--cp-border-light"), width: 1 },
      ticks: { stroke: token("--cp-border-light"), width: 1 },
    };
    return {
      width,
      height: HEIGHT,
      padding: [8, 8, 0, 0],
      cursor: { points: { show: false } },
      hooks: { ready: [rest], setData: [rest], setScale: [rest], setCursor: [rest] },
      scales: {
        x: { time: true },
        y: { range: () => [0, max] },
      },
      axes: [
        { ...axis, values: (_, ticks) => ticks.map(clock) },
        { ...axis, size: 48, values: (_, ticks) => ticks.map((tick) => format(tick)) },
      ],
      series: [
        {
          label: document.documentElement.lang === "tr" ? "Zaman" : "Time",
          value: (_, raw) => (raw == null ? "" : clock(raw)),
        },
        ...series.map((entry, index) => ({
          label: entry.name,
          stroke: token(`--series-${index + 1}`),
          width: 2,
          points: { show: false },
          value: (_, raw) => (raw == null ? "" : `${format(raw)}${unit}`),
        })),
      ],
    };
  }

  function draw(container, times, series) {
    const open = container.querySelector("details")?.open;
    const unit = container.dataset.unit;
    series = series.map((entry) => ({ ...entry, name: translated(entry.name) }));
    if (times.length === 0 || series.length === 0) {
      plots.get(container)?.destroy();
      plots.delete(container);
      container.replaceChildren(el("p", "text-secondary mb-0", root.dataset.empty));
      return;
    }
    const width = Math.max(container.clientWidth, 240);
    const max =
      Number(container.dataset.max) || niceMax(Math.max(...series.flatMap((s) => s.values)));
    // The time axis is the chosen range, so a short history stays short.
    const end = times[times.length - 1];
    const data = [times, ...series.map((entry) => entry.values)];
    const key = `${range}|${series.map((entry) => entry.name).join(",")}|${max}`;
    let held = plots.get(container);
    if (!held || held.key !== key) {
      held?.plot.destroy();
      container.replaceChildren();
      const holder = el("div", "acp-plot");
      container.append(holder);
      const plot = new uPlot(options(container, series, width, max, unit), data, holder);
      held = { plot, key, holder };
      plots.set(container, held);
    } else {
      held.plot.setSize({ width, height: HEIGHT });
      held.plot.setData(data, false);
    }
    held.plot.setScale("x", { min: end - SECONDS[range], max: end });
    container.querySelector("details")?.remove();
    const rows = table(times, series);
    rows.open = Boolean(open);
    container.append(rows);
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
      const bar = el("div", "acp-bar acp-bg2");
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
    const latest = (list) => list?.reduce((sum, s) => sum + (s.values.at(-1) ?? 0), 0) ?? 0;
    const now = {
      cpu: latest(last.cpu),
      memory: latest(last.memory.slice(0, 1)),
      swap: latest(last.memory.slice(1, 2)),
      disk: last.disk_used_pct,
    };
    for (const [key, value] of Object.entries(now)) {
      const text = document.querySelector(`[data-now="${key}"]`);
      if (!text || !last.times.length) continue;
      text.textContent = `${Math.round(value)}%`;
      const bar = document.querySelector(`[data-now-bar="${key}"]`);
      bar.style.width = `${Math.min(value, 100)}%`;
      bar.dataset.level = value >= 92 ? "danger" : value >= 85 ? "warn" : "ok";
    }
    bars(document.getElementById("sites-memory"), last.sites, "memory_mb");
    bars(document.getElementById("sites-cpu"), last.sites, "cpu_pct");
    document.getElementById("disk-used").textContent = `${last.disk_used_pct}%`;
    const meter = document.getElementById("disk-bar");
    meter.style.width = `${Math.min(last.disk_used_pct, 100)}%`;
    meter.dataset.level = last.disk_used_pct >= 92 ? "danger" : last.disk_used_pct >= 85 ? "warn" : "ok";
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
  // Five minutes: enough to follow a server without adding to its load.
  every(loadMetrics, 300);
})();
