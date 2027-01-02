// Shows a Vestigium history as a chart and a table.

// The program's own output can come before the history, so look for its line.
function findHistory(text) {
  const line = text.split("\n").find((line) => line.startsWith('{"vestigium":1,'));
  if (!line) {
    throw new Error("There is no history in this file. Did the replay use -D arg=json?");
  }
  return JSON.parse(line);
}

// Turns bytes into a number, or null if that type has no such size.
function toNumber(bytes, type) {
  const view = new DataView(new Uint8Array(bytes).buffer);
  const bits = bytes.length * 8;
  const wide = bits === 64 ? "Big" : "";
  const names = { unsigned: `get${wide}Uint${bits}`, signed: `get${wide}Int${bits}`, float: `getFloat${bits}` };
  const name = names[type];
  const number = name && typeof view[name] === "function" ? view[name](0, true) : null;
  return type === "float" && bits === 32 ? shorten(number) : number;
}

// JavaScript has no 32-bit floats, so 28.4 would show up as 28.399999618530273.
function shorten(number) {
  for (let digits = 1; digits < 9; digits++) {
    const short = Number(number.toPrecision(digits));
    if (Math.fround(short) === number) {
      return short;
    }
  }
  return number;
}

// An enum's history has a name for each number, which is written without its sign.
function toText(bytes, type, names = {}) {
  const number = toNumber(bytes, type);
  const name = names[toNumber(bytes, "unsigned")];
  if (name !== undefined) {
    return `${name} (${number})`;
  }
  return number === null ? bytes.map((byte) => byte.toString(16).padStart(2, "0")).join(" ") : String(number);
}

// One row per event, with the value before and after it.
function listSteps(history) {
  let before = history.start;
  return history.events.map((event) => {
    const step = { ...event, before, after: event.value ?? before };
    before = step.after;
    return step;
  });
}

function writtenBy(step) {
  if (step.by === "call" || step.by === "return") {
    return step.by === "call" ? "a new call starts" : "back in an earlier call";
  }
  const who = step.by === "program" ? step.function : step.by === "host" ? "the host" : "an unknown place";
  return step.trap ? `the program crashed in ${who}` : who;
}

function svg(name, attributes) {
  const node = document.createElementNS("http://www.w3.org/2000/svg", name);
  for (const [key, value] of Object.entries(attributes)) {
    node.setAttribute(key, value);
  }
  return node;
}

// The value holds until the next write, so the line moves in steps.
function drawChart(chart, history, steps, type, pick) {
  chart.style.display = type === "hex" || toNumber(history.start, type) === null ? "none" : "";
  const width = chart.clientWidth, height = chart.clientHeight;
  const values = [history.start, ...steps.map((step) => step.after)].map((bytes) => Number(toNumber(bytes, type)));
  chart.replaceChildren();
  const finite = values.filter(Number.isFinite);
  const low = finite.reduce((a, b) => Math.min(a, b)), high = finite.reduce((a, b) => Math.max(a, b));
  const x = (i) => 20 + (i / values.length) * (width - 40);
  const y = (value) => (high === low ? height / 2 : height - 25 - ((value - low) / (high - low)) * (height - 50));
  let path = "";
  values.forEach((value, i) => {
    path += Number.isFinite(value) ? `${path ? "L" : "M"}${x(i)} ${y(value)}H${x(i + 1)}` : "";
  });
  chart.append(svg("path", { d: path }));
  for (const [value, place] of [[high, 12], [low, height - 6]]) {
    const label = svg("text", { x: 20, y: place });
    label.textContent = value;
    chart.append(label);
  }
  steps.forEach((step, i) => {
    if (!step.trap && Number.isFinite(values[i + 1]) && steps.length <= 500) {
      const dot = svg("circle", { cx: x(i + 1), cy: y(values[i + 1]), r: 5, "data-step": i });
      dot.addEventListener("click", () => pick(i));
      chart.append(dot);
    }
  });
}

function drawTable(body, steps, type, names, pick) {
  body.replaceChildren(...steps.map((step, i) => {
    const row = document.createElement("tr");
    row.dataset.step = i;
    row.classList.toggle("trap", Boolean(step.trap));
    const values = step.trap ? ["", ""] : [step.before, step.after].map((bytes) => toText(bytes, type, names));
    for (const text of [i + 1, ...values, writtenBy(step), step.line ?? ""]) {
      row.insertCell().textContent = text;
    }
    row.addEventListener("click", () => pick(i));
    return row;
  }));
}

function pick(i) {
  document.querySelectorAll(".picked").forEach((node) => node.classList.remove("picked"));
  document.querySelectorAll(`[data-step="${i}"]`).forEach((node) => node.classList.add("picked"));
  document.querySelector(`tr[data-step="${i}"]`).scrollIntoView({ block: "nearest" });
}

let current = null;

function show() {
  if (current) {
    const type = document.getElementById("type").value;
    const steps = listSteps(current);
    document.getElementById("history").hidden = false;
    drawChart(document.getElementById("chart"), current, steps, type, pick);
    // another type was chosen by hand, so show only numbers
    const names = type === current.type ? current.names : {};
    drawTable(document.getElementById("rows"), steps, type, names, pick);
  }
}

async function openFile(event) {
  const error = document.getElementById("error");
  error.textContent = "";
  try {
    current = findHistory(await event.target.files[0].text());
    document.getElementById("type").value = current.type ?? "unsigned";
    show();
  } catch (problem) {
    error.textContent = problem.message;
  }
}

document.getElementById("file").addEventListener("change", openFile);
document.getElementById("type").addEventListener("change", show);
window.addEventListener("resize", show);
