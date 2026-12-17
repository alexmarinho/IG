/**
 * The homepage's in-browser race (docs/index.html, section #m-run).
 *
 * The page runs `docs/engine/race-worker.js`, a classic worker, against the
 * published `docs/engine/ig_core.wasm` and the CSVs in `docs/engine/instances/`.
 * These tests load that exact worker file into a fresh realm with the browser
 * globals it uses (`self`, `fetch`, `WebAssembly`, `MessageChannel`), talk to it
 * through its message protocol, and check what the page relies on: every
 * reported cost prices out independently, the traces end where the board ends,
 * the slice size changes nothing, a newer run or a cancel silences the old one,
 * and the twelve-seed panel agrees with single runs.
 *
 * The page also keeps its own copy of the per-instance figures; the last test
 * holds that copy to the generated stats and the catalog.
 */
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync, existsSync } from "node:fs";
import path from "node:path";
import vm from "node:vm";
import { fileURLToPath } from "node:url";
import { evaluateSchedule, parseMasclib } from "../../src/data/instance.js";
import { INSTANCE_BY_ID } from "../../src/data/catalog.js";
import { INSTANCE_STATS } from "../../src/generated/instance-stats.js";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "..", "..");
const engineDir = path.join(root, "docs", "engine");
const workerFile = path.join(engineDir, "race-worker.js");
const CLOSURE_TOLERANCE = 0.051;
const METHODS = 6;

const csvOf = (name) => readFileSync(path.join(engineDir, "instances", `${name}.csv`), "utf8");

/** One worker in its own realm, as the page creates it. */
function startWorker() {
  const posted = [];
  const waiters = [];
  const sandbox = {
    console,
    performance,
    TextEncoder,
    WebAssembly,
    MessageChannel,
    setTimeout,
    clearTimeout,
    /* The worker fetches relative to its own file, exactly as on the page. */
    fetch: async (url) => {
      const file = path.join(engineDir, String(url));
      if (!file.startsWith(engineDir + path.sep) || !existsSync(file)) return new Response("", { status: 404 });
      const type = file.endsWith(".wasm") ? "application/wasm" : "text/csv";
      return new Response(readFileSync(file), { status: 200, headers: { "content-type": type } });
    },
  };
  sandbox.self = sandbox;
  sandbox.postMessage = (message) => {
    /* a real worker structured-clones every message; so does this one */
    posted.push(structuredClone(message));
    for (const w of [...waiters]) if (w.check()) waiters.splice(waiters.indexOf(w), 1);
  };
  vm.createContext(sandbox);
  vm.runInContext(readFileSync(workerFile, "utf8"), sandbox, { filename: workerFile });

  return {
    posted,
    send(message) { sandbox.onmessage({ data: message }); },
    /** Resolve with the first message after `from` that matches. */
    waitFor(match, { from = 0, timeout = 60_000 } = {}) {
      return new Promise((resolve, reject) => {
        const timer = setTimeout(() => reject(new Error("the worker never sent the expected message")), timeout);
        const w = {
          check() {
            const hit = posted.slice(from).find(match);
            if (!hit) return false;
            clearTimeout(timer);
            resolve(hit);
            return true;
          },
        };
        if (!w.check()) waiters.push(w);
      });
    },
    close() {
      sandbox.chan?.port1.close();
      sandbox.chan?.port2.close();
    },
  };
}

let nextToken = 100;
/** Run one race to the end; return every message it produced. */
async function race(worker, job) {
  const token = nextToken++;
  const from = worker.posted.length;
  worker.send({ cmd: "race", token, d: 2, accept: 0, permute: 1, ...job });
  const done = await worker.waitFor((m) => m.token === token && (m.type === "done" || m.type === "error"), { from });
  assert.equal(done.type, "done", done.error);
  return { token, done, messages: worker.posted.slice(from).filter((m) => m.token === token) };
}

const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

test("a race runs to the end and every number the page shows prices out independently", async (t) => {
  const worker = startWorker();
  t.after(() => worker.close());
  const name = "STC_NCOS_31";
  const instance = parseMasclib(csvOf(name), name);
  const { done, messages } = await race(worker, { inst: name, seed: 7, budget: 30_000, slice: 400 });

  const types = messages.map((m) => m.type);
  assert.deepEqual(types.slice(0, 2), ["engine", "ready"], "the engine loads, then the file");
  assert.equal(types.at(-1), "done");
  assert.ok(types.slice(2, -1).every((type) => type === "frame"), "only frames between ready and done");

  const engine = messages[0];
  assert.equal(engine.wasmBytes, readFileSync(path.join(engineDir, "ig_core.wasm")).length);

  /* the schedule strip's data, in the engine's job order (ids ascending) */
  const ready = messages[1];
  assert.equal(ready.n, instance.n);
  assert.deepEqual(ready.fam, instance.jobs.map((job) => job.family));
  assert.deepEqual(ready.proc, instance.jobs.map((job) => job.processingTime));
  assert.equal(ready.csvBytes, Buffer.byteLength(csvOf(name)));

  assert.equal(done.snaps.length, METHODS);
  for (const snap of done.snaps) {
    assert.ok(snap.flags & 1, "every method reports itself done");
    assert.ok(Number.isFinite(snap.best), "every method has a solution");
    assert.ok(snap.evals > 0);
  }

  /* leaders: every method at the minimum, and only those */
  const best = Math.min(...done.snaps.map((s) => s.best));
  assert.deepEqual(done.leaders, done.snaps.map((s, m) => (s.best === best ? m : -1)).filter((m) => m >= 0));
  assert.equal(done.winner, done.leaders[0]);

  /* the drawn schedule is the winner's best, and it costs what the board says */
  const bestLen = done.snaps[done.winner].bestLen;
  assert.equal(done.order.length, instance.n);
  const drawn = done.order.slice(0, bestLen);
  assert.equal(new Set(drawn).size, bestLen, "no job is scheduled twice");
  assert.ok(drawn.every((i) => Number.isInteger(i) && i >= 0 && i < instance.n));
  const priced = evaluateSchedule(instance, drawn.map((i) => instance.jobs[i].id));
  assert.ok(Math.abs(priced.breakdown.total - best) <= CLOSURE_TOLERANCE,
    `board ${best} vs independent pricing ${priced.breakdown.total}`);
  assert.ok(priced.rows.every((row) => row.feasible), "every scheduled job meets its hard deadline");

  /* the replay reads the traces: they must end exactly where the board ends */
  assert.equal(done.traces.length, METHODS);
  done.traces.forEach((trace, m) => {
    assert.ok(trace.length > 0, `method ${m} has a trace`);
    for (let k = 1; k < trace.length; k++) {
      assert.ok(trace[k][0] >= trace[k - 1][0], "evaluations never go back");
      assert.ok(trace[k][1] < trace[k - 1][1], "each point is an improvement");
    }
    assert.equal(trace.at(-1)[1], done.snaps[m].best);
    assert.ok(trace.at(-1)[0] <= done.snaps[m].evals);
  });

  /* the per-method clocks are slices of the race's own clock */
  assert.equal(done.ms.length, METHODS);
  assert.ok(done.ms.every((ms) => ms >= 0));
  assert.ok(done.ms.reduce((a, b) => a + b, 0) <= done.elapsed + 1e-6);
});

test("the slice size changes no result", async (t) => {
  const worker = startWorker();
  t.after(() => worker.close());
  const job = { inst: "NCOS_31", seed: 3, budget: 20_000 };
  const fine = (await race(worker, { ...job, slice: 200 })).done;
  const coarse = (await race(worker, { ...job, slice: 5_000 })).done;
  const result = (d) => [d.snaps.map((s) => [s.best, s.evals, s.bestLen]), d.traces, d.leaders, d.order];
  assert.deepEqual(result(coarse), result(fine));
});

test("a tie names every method at the minimum, not the first one listed", async (t) => {
  const worker = startWorker();
  t.after(() => worker.close());
  /* a small file every method solves to the same cost */
  const { done } = await race(worker, { inst: "NCOS_05", seed: 1, budget: 5_000, slice: 200 });
  const best = Math.min(...done.snaps.map((s) => s.best));
  const atBest = done.snaps.map((s, m) => (s.best === best ? m : -1)).filter((m) => m >= 0);
  assert.ok(atBest.length > 1, "precondition: this file ends in a tie");
  assert.deepEqual(done.leaders, atBest);
  assert.equal(done.winner, atBest[0]);
});

test("a newer run silences the older one, and a cancel silences the run", async (t) => {
  const worker = startWorker();
  t.after(() => worker.close());

  const first = nextToken++, second = nextToken++;
  const from = worker.posted.length;
  worker.send({ cmd: "race", token: first, inst: "NCOS_15", seed: 1, budget: 5_000, slice: 200, d: 2, accept: 0, permute: 1 });
  worker.send({ cmd: "race", token: second, inst: "NCOS_15", seed: 1, budget: 5_000, slice: 200, d: 2, accept: 0, permute: 1 });
  await worker.waitFor((m) => m.token === second && m.type === "done", { from });
  assert.equal(worker.posted.slice(from).filter((m) => m.token === first).length, 0,
    "the superseded run sends nothing at all");

  const running = nextToken++;
  const start = worker.posted.length;
  worker.send({ cmd: "race", token: running, inst: "STC_NCOS_31", seed: 1, budget: 2_000_000, slice: 2_000, d: 2, accept: 0, permute: 1 });
  await worker.waitFor((m) => m.token === running && m.type === "ready", { from: start });
  worker.send({ cmd: "cancel", token: nextToken++ });
  const silent = worker.posted.length;
  await pause(150);
  assert.equal(worker.posted.length, silent, "nothing arrives after the cancel");
  assert.ok(!worker.posted.slice(start).some((m) => m.type === "done"), "the cancelled run never finishes");
});

test("the seeds panel agrees with single runs at the same seeds", async (t) => {
  const worker = startWorker();
  t.after(() => worker.close());
  const name = "NCOS_15";
  const target = INSTANCE_BY_ID[name].referenceBest;
  const job = { inst: name, budget: 4_000, slice: 200, d: 2, accept: 0, permute: 1 };

  const token = nextToken++;
  const from = worker.posted.length;
  worker.send({ cmd: "seeds", token, seed: 11, count: 3, target, ...job });
  await worker.waitFor((m) => m.token === token && m.type === "seedsDone", { from });
  const seeds = worker.posted.slice(from).filter((m) => m.token === token && m.type === "seed");
  assert.deepEqual(seeds.map((s) => [s.index, s.seed]), [[0, 11], [1, 12], [2, 13]]);

  for (const seed of seeds) {
    const { done } = await race(worker, { ...job, seed: seed.seed });
    assert.equal(seed.cost, Math.min(...done.snaps.map((s) => s.best)));
    assert.deepEqual(seed.leaders, done.leaders);
    const firstHit = done.traces.map((trace) => (trace.find((point) => point[1] <= target) || [0])[0]);
    assert.deepEqual(seed.hits, firstHit, "first evaluation at the record, per method");
  }
});

test("a file the page cannot fetch is reported, not raced", async (t) => {
  const worker = startWorker();
  t.after(() => worker.close());
  const token = nextToken++;
  worker.send({ cmd: "race", token, inst: "NO_SUCH_FILE", seed: 1, budget: 1_000, slice: 200, d: 2, accept: 0, permute: 1 });
  const reply = await worker.waitFor((m) => m.token === token && (m.type === "error" || m.type === "done"));
  assert.equal(reply.type, "error");
  assert.match(reply.error, /HTTP 404 for NO_SUCH_FILE\.csv/);
});

test("the homepage's per-instance figures match the generated stats and the catalog", () => {
  const html = readFileSync(path.join(root, "docs", "index.html"), "utf8");
  const literal = html.match(/var RUN_STATS=(\{[\s\S]*?\n {2}\});/);
  assert.ok(literal, "docs/index.html still declares RUN_STATS");
  const RUN_STATS = JSON.parse(literal[1].replace(/,\s*\}$/, "}"));
  assert.ok(Object.keys(RUN_STATS).length > 0);

  const fromStats = ["n", "families", "horizon", "maxDue", "procMean", "releaseMean", "dueMean", "weightMean",
    "setupMean", "setupMax"];
  for (const [id, row] of Object.entries(RUN_STATS)) {
    const stats = INSTANCE_STATS[id];
    assert.ok(stats, `${id} has generated stats`);
    assert.ok(existsSync(path.join(engineDir, "instances", `${id}.csv`)), `${id} has a CSV the race can fetch`);
    fromStats.forEach((key, i) => assert.equal(row[i], stats[key] ?? 0, `${id} ${key}`));
    assert.equal(row[12], stats.tightPct, `${id} tightPct`);
    assert.equal(row[13], stats.rejRatio, `${id} rejRatio`);
    assert.equal(row[14], stats.loadRatio, `${id} loadRatio`);
    assert.equal(row[16], stats.possibilities, `${id} possibilities`);
    assert.deepEqual(row[17], stats.procBins, `${id} procBins`);

    /* the changeover-cost pair, read from the CSV the way the stats read times */
    const instance = parseMasclib(csvOf(id), id);
    const costs = [];
    instance.setupCost.forEach((line, from) => line.forEach((cost, to) => {
      if (from !== to && from < instance.familyCount) costs.push(cost);
    }));
    const mean = costs.length ? Math.round(costs.reduce((a, b) => a + b, 0) / costs.length) : 0;
    assert.equal(row[10], mean, `${id} mean changeover cost`);
    assert.equal(row[11], costs.length ? Math.round(Math.max(...costs)) : 0, `${id} dearest changeover`);

    assert.equal(row[15], INSTANCE_BY_ID[id]?.referenceBest ?? 0, `${id} published record`);
  }
});
