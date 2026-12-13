// WebGPU adapter and device acquisition for the browser host.

// Thrown when the browser cannot provide a WebGPU device.
export class WebGPUUnavailableError extends Error {
  constructor(message) {
    super(message);
    this.name = 'WebGPUUnavailableError';
  }
}

// Requests a high performance adapter and a device with the storage limits and optional features the ghost renderer uses.
// Resolves to the GPUDevice, or rejects with a WebGPUUnavailableError that says what is missing.
export async function requestDevice() {
  if (typeof navigator === 'undefined' || !navigator.gpu) {
    throw new WebGPUUnavailableError(
      'WebGPU is not available in this browser. Use a recent Chrome or Edge on a machine with a supported GPU, served from http://127.0.0.1 or https.');
  }
  const adapter = await navigator.gpu.requestAdapter({ powerPreference: 'high-performance' });
  if (!adapter) {
    throw new WebGPUUnavailableError(
      'WebGPU is present but no GPU adapter was returned. The GPU may be blocklisted or hardware acceleration may be disabled.');
  }
  // The ghost grid is processed in chunks sized to the storage binding limit, so a larger limit means fewer passes.
  const want = ['maxStorageBufferBindingSize', 'maxBufferSize', 'maxComputeWorkgroupsPerDimension'];
  const requiredLimits = {};
  for (const name of want) {
    if (adapter.limits[name] !== undefined) requiredLimits[name] = adapter.limits[name];
  }
  // Ghost layers accumulate in rgba32float when blending into it is supported; renderer.js falls back to rgba16float otherwise.
  const requiredFeatures = ['float32-blendable'].filter((name) => adapter.features.has(name));
  let device;
  try {
    device = await adapter.requestDevice({ requiredLimits, requiredFeatures });
  } catch (err) {
    throw new WebGPUUnavailableError(`WebGPU device request failed: ${err && err.message ? err.message : err}`);
  }
  device.lost.then((info) => {
    if (info.reason !== 'destroyed') console.error(`WebGPU device lost: ${info.message}`);
  });
  device.addEventListener('uncapturederror', (event) => {
    console.error(`WebGPU error: ${event.error.message}`);
  });
  return device;
}
