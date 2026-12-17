// @ts-check
// What the viewport does after a native frame fails.

// The start of the messages of the engine's depth of field stage (engine/lensed-gpu/src/dof.rs).
const DOF_ERROR = 'depthOfField: ';

// Native frames in a row that may fail before the browser engine takes over.
export const NATIVE_TRIES = 2;

// The message of a depth of field stage error, without its start, or null for another failure.
export function dofError(err) {
  const message = String(err?.message ?? err ?? '');
  const at = message.indexOf(DOF_ERROR);
  return at < 0 ? null : message.slice(at + DOF_ERROR.length);
}

// "keep" for a depth of field error: the settings of the scene cause it, so the native engine stays on and the next change draws again.
// "retry" for another failure while fewer than NATIVE_TRIES frames in a row have failed, this one counted in `failed`: the engine starts again for the next frame.
// "browser" after that.
export function nativeFailureAction(err, failed) {
  if (dofError(err) !== null) return 'keep';
  return failed < NATIVE_TRIES ? 'retry' : 'browser';
}
