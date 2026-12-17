// The status line's rule for which message it shows (docs/MODULES.md, Status line).
// A message without a step comes from a command, such as opening a file, and replaces whatever is shown.
// A message with a step comes from an automatic step of a load or an edit (an extraction, a frame read, the primary layer's plate), and does not replace an error of another step or of a command.
// An error replaces whatever is shown, and the step it names, or none, owns it until a later message replaces it.

// Returns status(message, isError, step), which calls show(message, isError) when the message is shown and returns whether it was.
// status.clear(step) empties the line while it shows an error of that step.
export function createStatus(show) {
  // The step of the error shown: undefined while no error is shown, null for an error of a command.
  let errorStep;
  function status(message, isError = false, step = null) {
    if (!isError && step !== null && errorStep !== undefined && errorStep !== step) return false;
    show(message, isError);
    errorStep = isError ? step : undefined;
    return true;
  }
  status.clear = (step) => {
    if (errorStep === step) status('', false, step);
  };
  return status;
}
