// Remembers the last directory a file was imported from, per account, with a
// global fallback ("whatever was last opened"). Persisted in localStorage so it
// survives between app launches.

const accountKey = (accountId: number) => `import-dir:${accountId}`;
const LAST_KEY = "import-dir:last";

const dirOf = (filePath: string): string => {
  const i = Math.max(filePath.lastIndexOf("/"), filePath.lastIndexOf("\\"));
  return i > 0 ? filePath.slice(0, i) : "";
};

/** Directory to start the file dialog in: this account's last, else the global
 *  last. A null account (the "all accounts" view) uses only the global last. */
export const loadLastImportDir = (
  accountId: number | null,
): string | undefined => {
  try {
    return (
      (accountId != null ? localStorage.getItem(accountKey(accountId)) : null) ??
      localStorage.getItem(LAST_KEY) ??
      undefined
    );
  } catch {
    return undefined;
  }
};

/** Remember the directory of `filePath` for this account (when known) and globally. */
export const saveLastImportDir = (
  accountId: number | null,
  filePath: string,
): void => {
  const dir = dirOf(filePath);
  if (!dir) return;
  try {
    if (accountId != null) localStorage.setItem(accountKey(accountId), dir);
    localStorage.setItem(LAST_KEY, dir);
  } catch {
    return;
  }
};
