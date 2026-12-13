// Backend commands reject with a plain error *string* (see api/bridge.ts — the
// transport throws the backend's message string), but a
// thrown value is typed `unknown`, and a network/JS failure can be an Error or
// anything else. Normalise to a displayable string for ErrorScreen / toasts.
export const formatError = (error: unknown): string => {
  if (error == null) return "";
  if (typeof error === "string") return error;
  if (error instanceof Error) return error.message;
  return String(error);
};
