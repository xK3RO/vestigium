// Checks the viewer's own logic, without a browser: node --test tests/*.js
const { test } = require("node:test");
const assert = require("node:assert");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

// The viewer is a plain script for a page, so give it just enough of one to load.
const page = { document: { getElementById: () => ({ addEventListener() {} }) }, window: { addEventListener() {} } };
const viewer = vm.createContext(page);
vm.runInContext(fs.readFileSync(path.join(__dirname, "../viewer/timeline.js"), "utf8"), viewer);

function bytesOf(array) {
  return [...new Uint8Array(array.buffer)];
}

test("reads numbers of every type and size", () => {
  assert.equal(viewer.toText([255], "unsigned"), "255");
  assert.equal(viewer.toText([255], "signed"), "-1");
  assert.equal(viewer.toText(bytesOf(new Int16Array([-300])), "signed"), "-300");
  assert.equal(viewer.toText(bytesOf(new Float64Array([0.1])), "float"), "0.1");
  // this one is too big for an ordinary JavaScript number
  assert.equal(viewer.toText(bytesOf(new BigUint64Array([2n ** 63n + 1n])), "unsigned"), "9223372036854775809");
});

test("shows 32-bit decimals the short way", () => {
  for (const number of [28.4, -0.25, 0, 1e-45, 3.4028235e38, 16777216]) {
    assert.equal(viewer.toText(bytesOf(new Float32Array([number])), "float"), String(number));
  }
  assert.equal(viewer.toText(bytesOf(new Float32Array([NaN])), "float"), "NaN");
  assert.equal(viewer.toText(bytesOf(new Float32Array([-Infinity])), "float"), "-Infinity");
});

test("shows bytes when the size fits no number", () => {
  assert.equal(viewer.toText([1, 171, 0], "unsigned"), "01 ab 00");
  assert.equal(viewer.toText([1], "float"), "01");
  assert.equal(viewer.toText([16, 0, 0, 0], "hex"), "10 00 00 00");
});

test("shows the name of an enum value", () => {
  const names = { 1: "Open", 255: "Broken", "18446744073709551615": "Lost" };
  assert.equal(viewer.toText([1], "signed", names), "Open (1)");
  assert.equal(viewer.toText([255], "signed", names), "Broken (-1)");
  assert.equal(viewer.toText([7], "signed", names), "7");
  assert.equal(viewer.toText(Array(8).fill(255), "signed", names), "Lost (-1)");
  assert.equal(viewer.toText([1, 2, 3], "signed", names), "01 02 03");
});

test("finds the history below the program's own output", () => {
  const saved = fs.readFileSync(path.join(__dirname, "edge.json"), "utf8");
  assert.equal(viewer.findHistory(`hello\n{"not": "it"}\n${saved}`).vestigium, 1);
  assert.throws(() => viewer.findHistory("hello\n"), /no history/);
});

test("a crash keeps the value from before it", () => {
  const events = [{ value: [2], by: "program", function: "f" }, { trap: true, by: "program", function: "g" }, { value: [3], by: "host" }, { value: [0], by: "call" }, { value: [3], by: "return" }];
  const steps = viewer.listSteps({ start: [1], events });
  assert.deepEqual([...steps.map((step) => [step.before[0], step.after[0]])], [[1, 2], [2, 2], [2, 3], [3, 0], [0, 3]]);
  assert.deepEqual([...steps.map(viewer.writtenBy)], ["f", "the program crashed in g", "the host", "a new call starts", "back in an earlier call"]);
});
