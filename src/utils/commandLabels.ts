// Maps the raw command-log labels recorded by the Rust backend to friendly
// text for the undo/redo menu and notifications.
//
// Most labels are a plain dotted kind, e.g. "transaction.update". Commands that
// act on a batch append a count, e.g. "transaction.import:16", so the label can
// read "Import 16 transactions" rather than just "Import transactions". Unknown
// labels fall back to a tidied-up version of the raw string so a new command
// type is still readable before it's mapped here.

const pluralize = (n: number, noun: string): string =>
  `${n} ${noun}${n === 1 ? "" : "s"}`;

// Count-bearing commands: kind -> phrase built from the appended count.
const COUNT_LABELS: Record<string, (n: number) => string> = {
  "transaction.import": (n) => `Import ${pluralize(n, "transaction")}`,
  "transaction.wallet_sync": (n) => `Sync ${pluralize(n, "transaction")} from wallet`,
  "transaction.delete_many": (n) => `Delete ${pluralize(n, "transaction")}`,
  "balance.reconcile": (n) => `Add ${pluralize(n, "balance correction")}`,
};

// Plain commands: kind -> fixed phrase.
const COMMAND_LABELS: Record<string, string> = {
  "account.create": "Create account",
  "account.update": "Edit account",
  "account.delete": "Delete account",
  "category.create": "Create category",
  "category.update": "Edit category",
  "category.delete": "Delete category",
  "category_group.create": "Create category group",
  "category_group.update": "Rename category group",
  "category_group.delete": "Delete category group",
  "transaction.create": "Add transaction",
  "transaction.update": "Edit transaction",
  "transaction.delete": "Delete transaction",
  "transaction.delete_many": "Delete transactions",
  "transaction.import": "Import transactions",
  "transaction.wallet_sync": "Sync from wallet",
  "balance.reconcile": "Balance correction",
  "rule.create": "Create rule",
  "rule.update": "Edit rule",
  "rule.delete": "Delete rule",
  "rule.reorder": "Reorder rules",
  "rule.apply": "Apply rules",
};

export const friendlyCommandLabel = (label: string): string => {
  // Split off a trailing ":<count>" if present.
  const match = /^(.*):(\d+)$/.exec(label);
  const kind = match ? match[1] : label;
  const count = match ? Number(match[2]) : null;

  if (count != null && COUNT_LABELS[kind]) {
    return COUNT_LABELS[kind](count);
  }

  const known = COMMAND_LABELS[kind];
  if (known) return known;

  // Fallback: "some_entity.do_thing" -> "Some entity do thing".
  const words = kind.replace(/[._]/g, " ").trim();
  return words.charAt(0).toUpperCase() + words.slice(1);
};
