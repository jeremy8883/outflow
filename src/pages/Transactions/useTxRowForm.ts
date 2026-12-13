import { useCallback, useState } from "react";

import { formSchema, type FormValues } from "./schema";

export type FieldErrors = Partial<Record<keyof FormValues, string>>;

const fieldsEqual = (a: FormValues, b: FormValues): boolean =>
  a.date === b.date &&
  a.description === b.description &&
  a.category_id === b.category_id &&
  a.outflow === b.outflow &&
  a.inflow === b.inflow &&
  a.notes === b.notes &&
  a.owner_id === b.owner_id;

/**
 * The transactions grid renders one of these per row instead of a full
 * react-hook-form instance. A row only ever holds seven string fields and saves
 * on blur, so RHF's machinery (resolvers, field arrays, controllers) was pure
 * overhead multiplied across hundreds of rows. This keeps the same behaviour —
 * dirty tracking, Zod validation on commit, outflow/inflow exclusivity, reset —
 * in plain state.
 *
 * Cells are controlled: each keystroke re-renders this one row, which is cheap
 * (the heavy CategoryCell is memoised so it only re-renders when its own value
 * changes).
 */
export const useTxRowForm = (initial: FormValues) => {
  const [values, setValues] = useState<FormValues>(initial);
  const [errors, setErrors] = useState<FieldErrors>({});
  // The saved snapshot the dirty check compares against. Kept in state (not a
  // ref) so it's safe to read during render; reset updates it alongside values.
  const [baseline, setBaseline] = useState<FormValues>(initial);

  const isDirty = !fieldsEqual(values, baseline);

  const setField = useCallback(
    <K extends keyof FormValues>(name: K, value: FormValues[K]) => {
      setValues((prev) => {
        const next = { ...prev, [name]: value };
        // Outflow and inflow are mutually exclusive — entering a positive value
        // on one side clears the other (mirrors the old AmountCells behaviour).
        if (name === "outflow" && value && Number(value) > 0) next.inflow = "";
        if (name === "inflow" && value && Number(value) > 0) next.outflow = "";
        return next;
      });
      // Clear a stale error on the field being edited.
      setErrors((prev) => (prev[name] ? { ...prev, [name]: undefined } : prev));
    },
    [],
  );

  // Reset both the values and the dirty baseline — used on Escape (revert to
  // `values`) and when the row's tx changes from outside (refetch).
  const reset = useCallback((next: FormValues) => {
    setBaseline(next);
    setValues(next);
    setErrors({});
  }, []);

  // Validate the current values; on success returns the parsed data, on failure
  // records per-field messages and returns null.
  const validate = useCallback((): FormValues | null => {
    const result = formSchema.safeParse(values);
    if (result.success) {
      setErrors({});
      return result.data;
    }
    const next: FieldErrors = {};
    for (const issue of result.error.issues) {
      const key = issue.path[0] as keyof FormValues | undefined;
      if (key && !next[key]) next[key] = issue.message;
    }
    setErrors(next);
    return null;
  }, [values]);

  return { values, errors, isDirty, setField, reset, validate };
};
