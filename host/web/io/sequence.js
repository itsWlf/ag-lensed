// @ts-check
// Frame numbers in file names, with the same rules as host/py/lensed_host/sequence.py.
// A frame file name is <prefix><separator><digits><extension> with separator "." or "_", for example plate.1001.exr or plate_1001.png.
// A pattern has %0Nd, %d, or one # per digit in place of the digits.

const FRAME_NAME = /^(.*[._])(\d+)(\.[^._]+)$/;
const PRINTF_NAME = /^(.*[._])%(0\d+)?d(\.[^._]+)$/;
const HASH_NAME = /^(.*[._])(#+)(\.[^._]+)$/;

// Splits a file name into {prefix, ext, padding, frame}, or returns null when it has no frame number; frame is null for a pattern.
function splitFrameName(name) {
  let m = FRAME_NAME.exec(name);
  if (m) return { prefix: m[1], ext: m[3], padding: m[2].length, frame: Number(m[2]) };
  m = PRINTF_NAME.exec(name);
  if (m) return { prefix: m[1], ext: m[3], padding: m[2] ? Number(m[2]) : 0, frame: null };
  m = HASH_NAME.exec(name);
  if (m) return { prefix: m[1], ext: m[3], padding: m[2].length, frame: null };
  return null;
}

// Formats a frame number with zeros to `padding` digits.
export function formatFrame(frame, padding) {
  return padding ? String(frame).padStart(padding, '0') : String(frame);
}

// Groups files (anything with a name) into sequences: files whose names share prefix, extension, and padding and differ in the frame number.
// Returns {sequences: [{name, prefix, ext, padding, frames: [numbers ascending], files: Map(frame -> file)}], singles: [file]}.
// A group of one file is a single; sequences are ordered by size, largest first.
export function groupFrames(files) {
  const groups = new Map();
  const singles = [];
  for (const file of files) {
    const parts = splitFrameName(file.name);
    if (!parts || parts.frame === null || formatFrame(parts.frame, parts.padding) !== file.name.slice(parts.prefix.length, file.name.length - parts.ext.length)) {
      singles.push(file);
      continue;
    }
    const key = `${parts.prefix}\u0000${parts.ext.toLowerCase()}\u0000${parts.padding}`;
    if (!groups.has(key)) groups.set(key, { prefix: parts.prefix, ext: parts.ext, padding: parts.padding, files: new Map() });
    groups.get(key).files.set(parts.frame, file);
  }
  const sequences = [];
  for (const g of groups.values()) {
    if (g.files.size === 1) {
      singles.push(...g.files.values());
      continue;
    }
    const frames = [...g.files.keys()].sort((a, b) => a - b);
    const token = g.padding ? `%0${g.padding}d` : '%d';
    sequences.push({ name: `${g.prefix}${token}${g.ext}`, prefix: g.prefix, ext: g.ext, padding: g.padding, frames, files: g.files });
  }
  sequences.sort((a, b) => b.frames.length - a.frames.length);
  return { sequences, singles };
}
