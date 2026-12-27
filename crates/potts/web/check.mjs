// Checks the wasm file and the page as far as that goes without a browser. Needs Node only:
//   node crates/potts/web/check.mjs
// Build the wasm file and fill out/web/ first, as README.md says.
// The exit code is 0 when everything holds. The step time is printed, not judged.

import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { Script, createContext } from "node:vm";

const read = (path, encoding) => readFile(new URL(path, import.meta.url), encoding);

// out/web/ is what the server shows. Its copies must be those of the latest build and page.
const bytes = await read("../out/web/gameofme_potts.wasm");
const page = await read("../out/web/index.html", "utf8");
const built = await read("../../../target/wasm32-unknown-unknown/release/gameofme_potts.wasm");
assert.ok(bytes.equals(built), "out/web/ has an old wasm file: copy it again");
assert.equal(page, await read("index.html", "utf8"), "out/web/ has an old page: copy it again");
const address = page.match(/^const WASM = "(.*)";$/m)?.[1];
assert.equal(address, "gameofme_potts.wasm", "the page asks for a file that out/web/ lacks");
console.log("ok  out/web/ holds the latest page and wasm file");

const { module, instance } = await WebAssembly.instantiate(bytes, {});
const wasm = instance.exports;
assert.deepEqual(WebAssembly.Module.imports(module), [], "the module imports something");
console.log(`ok  the wasm file loads without imports, ${bytes.length} bytes`);

// Before the first start, and after a start that is refused.
const answersNothing = () => {
  wasm.step();
  assert.deepEqual([wasm.step_count(), wasm.state_hash()], [0n, 0n]);
  assert.deepEqual([wasm.width(), wasm.height()], [0, 0]);
  assert.deepEqual([wasm.picture(), wasm.picture_len()], [0, 0]);
};
answersNothing();
assert.equal(wasm.start(7, 1n, 1), 0);
answersNothing();
console.log("ok  calls before a start do nothing");

const lines = (await read("hashes.txt", "utf8")).split("\n");
const cases = lines.filter((line) => line !== "" && !line.startsWith("#"));
assert.equal(cases.length, 4);
for (const line of cases) {
  const [cells, act, seed, steps, expected] = line.split(" ");
  assert.equal(wasm.start(Number(cells), BigInt(seed), act === "on" ? 1 : 0), 1);
  for (let i = 0; i < Number(steps); i += 1) {
    wasm.step();
  }
  assert.equal(wasm.step_count(), BigInt(steps));
  const hash = BigInt.asUintN(64, wasm.state_hash()).toString(16).padStart(16, "0");
  assert.equal(hash, expected, `the hash for ${cells} cell(s), Act ${act}`);

  const side = cells === "1" ? 200 : 256;
  assert.deepEqual([wasm.width(), wasm.height()], [side, side]);
  assert.equal(wasm.picture_len(), 0, "a new model has no picture yet");
  const address = wasm.picture();
  assert.equal(wasm.picture_len(), side * side * 4);
  const picture = new Uint8Array(wasm.memory.buffer, address, wasm.picture_len());
  const colours = new Set();
  let drawn = 0;
  for (let i = 0; i < picture.length; i += 4) {
    assert.equal(picture[i + 3], 255, "a pixel is not opaque");
    const colour = picture[i] << 16 | picture[i + 1] << 8 | picture[i + 2];
    colours.add(colour);
    drawn += colour === 0x10121a ? 0 : 1;
  }
  // The cells have about 500 sites each, and each has a body and an outline.
  const share = drawn / (Number(cells) * 500);
  assert.ok(share > 0.8 && share < 1.2, `${drawn} pixels show a cell`);
  assert.ok(colours.size > 2 * Number(cells), `${colours.size} colours`);
  console.log(`ok  ${cells} cell(s), Act ${act}: hash ${hash} after ${steps} steps, ` +
    `${drawn} pixels show a cell`);
}

const scripts = [...page.matchAll(/<script>(.*?)<\/script>/gs)];
assert.equal(scripts.length, 1);
const code = scripts[0][1];
new Script(code, { filename: "index.html" });
const used = new Set([...code.matchAll(/\bwasm\.(\w+)/g)].map((match) => match[1]));
assert.ok(used.size >= 5);
for (const name of used) {
  assert.ok(name in wasm, `the page uses wasm.${name}, which is not exported`);
}
const ids = new Set([...page.matchAll(/\bid="(\w+)"/g)].map((match) => match[1]));
for (const [, id] of code.matchAll(/\belement\("(\w+)"\)/g)) {
  assert.ok(ids.has(id), `the page has no element ${id}`);
}
console.log(`ok  the page's script parses, and its exports exist: ${[...used].join(", ")}`);

// The page's script on a stand-in for the browser. `faults` replaces exports of the wasm file and
// can be changed while the page runs; `served` is whether the server has the file.
const openPage = async (faults, served = true) => {
  const elements = new Map([...ids].map((id) => [id, {
    textContent: "", hidden: id === "message", style: {}, clientWidth: 800, clientHeight: 600,
    checked: true, value: id === "cells" ? "1" : "2", handlers: {},
    addEventListener(name, handler) { this.handlers[name] = handler; },
    getContext: () => ({ putImageData() {} }),
  }]));
  const exports = {};
  for (const [name, value] of Object.entries(wasm)) {
    exports[name] = typeof value !== "function" ? value
      : (...values) => (faults[name] ?? value)(...values);
  }
  const frames = [];
  const target = { addEventListener() {}, getElementById: (id) => elements.get(id) };
  new Script(code, { filename: "index.html" }).runInContext(createContext({
    document: target,
    window: target,
    performance,
    console: { error() {} },
    ImageData: class {},
    fetch: async () => ({
      ok: served, status: 404, statusText: "Not Found", arrayBuffer: async () => bytes,
    }),
    WebAssembly: { instantiate: async () => ({ instance: { exports } }) },
    requestAnimationFrame: (frame) => frames.push(frame),
  }));
  await new Promise((resolve) => setTimeout(resolve));
  return {
    element: (id) => elements.get(id),
    fire: (id, name) => elements.get(id).handlers[name](),
    frame: () => frames.shift()(performance.now()),
    waiting: () => frames.length,
  };
};
const trap = () => { throw new Error("a test error"); };
const assertRuns = (tab) => {
  assert.equal(tab.element("message").hidden, true, tab.element("message").textContent);
  assert.equal(tab.waiting(), 1);
};
const assertStopped = (tab, reason) => {
  const message = tab.element("message");
  assert.equal(message.hidden, false, "the error is not shown");
  assert.match(message.textContent, /^The run stopped because of an error: /);
  assert.ok(message.textContent.includes(reason), message.textContent);
  assert.equal(tab.element("pause").textContent, "Resume");
  assert.equal(tab.element("rate").textContent, "0");
  assert.equal(tab.element("bar").inert, true);
  // A frame that was already asked for does nothing and asks for no other.
  const count = tab.element("count").textContent;
  while (tab.waiting() > 0) {
    tab.frame();
  }
  assert.equal(tab.element("count").textContent, count);
};

for (const name of ["step", "picture"]) {
  const faults = {};
  const tab = await openPage(faults);
  tab.frame();
  assertRuns(tab);
  assert.notEqual(tab.element("count").textContent, "0");
  faults[name] = trap;
  tab.frame();
  assertStopped(tab, "a test error");
}
for (const [id, name, fault, reason] of [
  ["step", "click", { step: trap }, "a test error"],
  ["restart", "click", { start: () => 0 }, "refused to start"],
  ["next", "click", { start: () => 0 }, "refused to start"],
  ["cells", "change", { start: () => 0 }, "refused to start"],
  ["act", "change", { start: () => 0 }, "refused to start"],
]) {
  const faults = {};
  const tab = await openPage(faults);
  tab.fire(id, name);
  assertRuns(tab);
  Object.assign(faults, fault);
  tab.fire(id, name);
  assertStopped(tab, reason);
}
assertStopped(await openPage({ start: () => 0 }), "refused to start");
const unserved = await openPage({}, false);
assert.match(unserved.element("message").textContent, /^The model did not load: .*404/);
assert.equal(unserved.waiting(), 0);
console.log("ok  the page shows errors after loading, and stops");

for (const cells of [1, 50]) {
  wasm.start(cells, 1n, 1);
  for (let i = 0; i < 200; i += 1) {
    wasm.step();
  }
  let begin = performance.now();
  for (let i = 0; i < 1000; i += 1) {
    wasm.step();
  }
  const step = (performance.now() - begin) / 1000;
  begin = performance.now();
  for (let i = 0; i < 100; i += 1) {
    wasm.picture();
  }
  const picture = (performance.now() - begin) / 100;
  console.log(`    ${cells} cell(s): ${step.toFixed(2)} ms per step, ` +
    `${picture.toFixed(2)} ms per picture`);
}
