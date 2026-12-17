// @ts-check
// Reads a CSV file of reflectance against wavelength into a {type: "table"} coating, and states what was read.
// Pure module, no DOM: the rig panel gives the text of the file and its name.

import { parseReflectanceCsv } from '../../../core/coatings.js';

// Every wavelength of a file must reach this many nanometers; a value below it is in another unit, such as micrometers, or is misread.
export const MIN_WAVELENGTH_NM = 100;

// Returns the table coating of a file's text, or throws an Error that says what is wrong with the file.
/** @param {string} text @param {string} name */
export function coatingFromFile(text, name) {
  const table = parseReflectanceCsv(text);
  const wrong = table.wavelengthsNm.find((nm) => !(nm >= MIN_WAVELENGTH_NM && Number.isFinite(nm)));
  if (wrong !== undefined) throw new Error(`the wavelengths must be in nanometers, ${MIN_WAVELENGTH_NM} or more; the file has ${wrong}`);
  return { type: 'table', ...table, source: name };
}

// Returns the number of points, the wavelength range, and the reflectance range in percent of a table coating, so a file read in the wrong unit shows.
/** @param {{ wavelengthsNm: number[], reflectance: number[] }} coating */
export function describeTable({ wavelengthsNm, reflectance }) {
  const percent = (/** @type {number} */ v) => `${Number((v * 100).toPrecision(3))} %`;
  const low = Math.min(...reflectance);
  const high = Math.max(...reflectance);
  const count = wavelengthsNm.length;
  const waves = count === 1 ? `${wavelengthsNm[0]} nm` : `${wavelengthsNm[0]} to ${wavelengthsNm[count - 1]} nm`;
  return `${count} point${count === 1 ? '' : 's'}, ${waves}, reflectance ${low === high ? percent(low) : `${percent(low)} to ${percent(high)}`}`;
}
