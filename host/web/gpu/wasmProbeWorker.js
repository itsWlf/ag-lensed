// Traces field probe jobs for host/web/gpu/wasmPackWorker.js, with the WebAssembly module of the Rust engine.
// {type: "start", glue, module} instantiates the module from the compiled WebAssembly.Module; `glue` is the URL of its JavaScript glue.
// {type: "lens", id, rig} registers the rig (JSON text) of lens key `id`, and {type: "drop", id} forgets it.
// {type: "image", path, width, height, rgba} keeps the texture image of `path` (8 bit RGBA, a Uint8Array) for the starburst patterns of lens contamination.
// {type: "job", id, lens, k, from, to, input} traces paths `from` to `to` - 1 of field bucket `k` of lens `lens`; `input` is the job's input (a Uint8Array) or undefined.
// The answer is {type: "result", id, bytes}, with `bytes` the Uint8Array ScenePacker.insertProbes takes (transferred), or null when the job failed.
// {type: "stage", kind, id, rig, lambdas, bucket, lamp} runs a job of ScenePacker.nextStageJob on a rig (JSON text): the lens blur atlas for kind "lensBlur", the lens contamination model for "contamination", the glare kernel of the geometry `lambdas` holds for "glare", or for "starburst" a pattern at the wavelengths `lambdas` (a Float64Array), the iris pattern, with `lamp` the iris pattern of that lamp spectrum, or with `bucket` ([spectrum, k, b]) that field bucket.
// The answer is {type: "stage", kind, id, bytes}: the Uint8Array ScenePacker.insertStageJob takes, or null.
// {type: "die"} closes the Worker without an error event, for the check of the pack Worker's job timeout.

let tracer = null;
let start = null;
const starting = new Promise((resolve, reject) => { start = { resolve, reject }; });
starting.catch(() => {});
let started = false;

self.onmessage = async (event) => {
  const m = event.data;
  if (m.type === 'die') {
    self.close();
    return;
  }
  if (m.type === 'start') {
    if (started) return;
    started = true;
    try {
      const glue = await import(m.glue);
      await glue.default({ module_or_path: m.module });
      tracer = new glue.ProbeTracer();
      start.resolve();
    } catch (err) {
      start.reject(err);
    }
    return;
  }
  try {
    await starting;
    if (m.type === 'lens') tracer.lens(m.id, m.rig);
    else if (m.type === 'drop') tracer.dropLens(m.id);
    else if (m.type === 'image') tracer.setImage(m.path, m.width, m.height, m.rgba);
    else if (m.type === 'job') {
      const bytes = tracer.trace(m.lens, m.k, m.from, m.to, m.input ?? undefined);
      self.postMessage({ type: 'result', id: m.id, bytes }, [bytes.buffer]);
    } else if (m.type === 'stage') {
      const bytes = tracer.stage(m.kind, m.rig ?? undefined, m.lambdas ?? undefined, m.bucket ?? undefined, m.lamp ?? undefined);
      self.postMessage({ type: 'stage', kind: m.kind, id: m.id, bytes }, [bytes.buffer]);
    }
  } catch (err) {
    if (m.type === 'job') self.postMessage({ type: 'result', id: m.id, bytes: null, message: String((err && err.message) || err) });
    else if (m.type === 'stage') self.postMessage({ type: 'stage', kind: m.kind, id: m.id, bytes: null, message: String((err && err.message) || err) });
  }
};
