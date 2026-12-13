// Animated rig values: the `animation` section of a rig document (docs/schema/animation.md).
// A channel names one numeric field of the rig by its path and gives its value per frame from its own keys or from a named input of the host.
// The evaluating functions call the Rust core (engine/lensed-core/src/animation.rs) through the WebAssembly module of core/wasm.js; the editing functions change a document in place.

import { wasm } from './wasm.js';

// The interpolations of a key, in the order a control lists them.
export const INTERPOLATIONS = ['linear', 'smooth', 'hold'];

// The inputs a host gives by these names: the focal length in mm, the focus distance in mm, and the f-number of its camera.
export const CAMERA_INPUTS = ['focalLength', 'focusDistance', 'fNumber'];

// The animated values of a rig document at a frame: a list of [path, value], one per enabled channel that has a value.
// `inputs` is the host's inputs by name, {focalLength: 50}.
export function animatedValues(rig, frame, inputs = {}) {
  if (!hasChannels(rig)) return [];
  return JSON.parse(wasm().animation_values(JSON.stringify(rig), frame, JSON.stringify(inputs)));
}

// The rig document at a frame: a copy with the value of every enabled channel written at its path, or the document itself when no channel has a value.
export function rigAtFrame(rig, frame, inputs = {}) {
  if (!hasChannels(rig)) return rig;
  if (animatedValues(rig, frame, inputs).length === 0) return rig;
  return JSON.parse(wasm().animation_document(JSON.stringify(rig), frame, JSON.stringify(inputs)));
}

// The names of the inputs the enabled channels of a rig document read.
export function inputNames(rig) {
  if (!hasChannels(rig)) return [];
  return JSON.parse(wasm().animation_inputs(JSON.stringify(rig)));
}

// True when the document has a channel.
export function hasChannels(rig) {
  return Array.isArray(rig?.animation?.channels) && rig.animation.channels.length > 0;
}

// True when the document has an enabled channel, so its values may change from frame to frame.
export function isAnimated(rig) {
  return hasChannels(rig) && rig.animation.channels.some((c) => c.enabled !== false);
}

// The channel of a path, or undefined.
export function channelOf(rig, path) {
  return rig?.animation?.channels?.find((c) => c.path === path);
}

// The channel of a path, made with no keys and added to the document when it has none.
export function ensureChannel(rig, path) {
  rig.animation ??= { channels: [] };
  rig.animation.channels ??= [];
  let channel = channelOf(rig, path);
  if (!channel) {
    channel = { path, enabled: true, source: 'keys', keys: [] };
    rig.animation.channels.push(channel);
  }
  return channel;
}

// Removes the channel of a path, and the section when it was the last one.
export function removeChannel(rig, path) {
  if (!hasChannels(rig)) return;
  rig.animation.channels = rig.animation.channels.filter((c) => c.path !== path);
  if (rig.animation.channels.length === 0) delete rig.animation;
}

// Sets the key of a path at a frame to a value, in frame order, keeping the interpolation of a key already there; the channel reads its keys from then on.
export function setKey(rig, path, frame, value, interpolation = 'linear') {
  const channel = ensureChannel(rig, path);
  channel.source = 'keys';
  delete channel.solve;
  channel.keys ??= [];
  const at = channel.keys.find((k) => k.frame === frame);
  if (at) at.value = value;
  else {
    channel.keys.push({ frame, value, interpolation });
    channel.keys.sort((a, b) => a.frame - b.frame);
  }
  return channel;
}

// Where the value of a path comes from, as the rig panel and the quick panel list it: 'fixed' (the document's own value), 'keys', or 'camera' (an input of the host).
export function animationMode(rig, path) {
  const c = channelOf(rig, path);
  if (!c || c.enabled === false) return 'fixed';
  return c.source === 'input' ? 'camera' : 'keys';
}

// Sets a path's value as a control edits it: the key at a frame while the path reads keys, the document's own value otherwise.
// The path is dotted names without list indices (iris.fNumber, lens.zoom.position).
// A focus distance set while sensor.z is a number also sets sensor.z to "auto", since only an automatic sensor plane focuses at sensor.focusDistanceMm (docs/schema/sensor.md).
export function setAnimated(rig, path, frame, value) {
  if (path === 'sensor.focusDistanceMm' && rig.sensor && rig.sensor.z !== undefined && rig.sensor.z !== 'auto') rig.sensor.z = 'auto';
  if (animationMode(rig, path) === 'keys') {
    setKey(rig, path, frame, value);
    return;
  }
  const keys = path.split('.');
  let o = rig;
  for (const k of keys.slice(0, -1)) {
    if (o[k] == null || typeof o[k] !== 'object') o[k] = {};
    o = o[k];
  }
  o[keys[keys.length - 1]] = value;
}

// The zoom position at which the lens of a rig document has the effective focal length focalMm at a frame, or null for a lens without lens.zoom.
// It is the solve of a lens.zoom.position channel that reads a focal length (zoom_for_focal_length of engine/lensed-core/src/animation.rs), with the frame's other animated values in place; a focal length past the range's ends gives the nearer end.
export function zoomForFocalLength(rig, frame, focalMm) {
  if (!rig?.lens?.zoom || !(focalMm > 0)) return null;
  const path = 'lens.zoom.position';
  const posed = structuredClone(rig);
  const channels = (posed.animation?.channels || []).filter((c) => c.path !== path);
  channels.push({ path, enabled: true, source: 'input', input: 'focalLength', solve: 'focalLength' });
  posed.animation = { channels };
  const hit = animatedValues(posed, frame, { focalLength: focalMm }).find(([p]) => p === path);
  return hit ? hit[1] : null;
}

// Removes the key of a path at a frame; a channel left without keys stays, and writes nothing.
export function removeKey(rig, path, frame) {
  const channel = channelOf(rig, path);
  if (channel?.keys) channel.keys = channel.keys.filter((k) => k.frame !== frame);
}

// The camera input each animatable field follows: the input's name, and for the zoom position the focal length it solves for.
export const CAMERA_CHANNELS = {
  'iris.fNumber': { input: 'fNumber' },
  'sensor.focusDistanceMm': { input: 'focusDistance' },
  'lens.zoom.position': { input: 'focalLength', solve: 'focalLength' },
};

// Makes the channel of a path follow the host camera's input for it (CAMERA_CHANNELS).
export function followCamera(rig, path) {
  const c = CAMERA_CHANNELS[path];
  if (!c) throw new Error(`animation: ${path} has no camera input`);
  const channel = setInput(rig, path, c.input);
  if (c.solve) channel.solve = c.solve;
  else delete channel.solve;
  return channel;
}

// Makes the channel of a path read the host's input of a name, times scale plus offset.
export function setInput(rig, path, input, scale = 1, offset = 0) {
  const channel = ensureChannel(rig, path);
  channel.source = 'input';
  channel.input = input;
  channel.scale = scale;
  channel.offset = offset;
  return channel;
}
