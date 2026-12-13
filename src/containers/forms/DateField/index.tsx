import type { ChangeEventHandler, FocusEventHandler } from "react";
import { useRef } from "react";
import type { FieldPath, FieldValues } from "react-hook-form";
import { get, useController, useFormContext } from "react-hook-form";

import mergeRefs from "merge-refs";
import { DateInput } from "../../../components/DateInput";
import type { DateInputProps } from "@mantine/dates";
import type { CalendarLevel } from "@mantine/dates";

export type Props<TFieldValues extends FieldValues> = {
  disabled?: boolean;
  fieldPath: FieldPath<TFieldValues>;
  label?: React.ReactNode;
  maxLength?: number;
  optional?: boolean;
  autoFocus?: boolean;
  autoComplete?: string;
  className?: string;
  description?: string;
  inputRef?: React.Ref<HTMLInputElement>;
  onBlur?: FocusEventHandler<HTMLInputElement>;
  onChange?: ChangeEventHandler<HTMLInputElement>;
  onFocus?: FocusEventHandler<HTMLInputElement>;
  id?: string;
  valueFormat?: string;
  clearable?: boolean;
  placeholder?: string;
  minDate?: string | null;
  maxDate?: string | null;
  defaultLevel?: CalendarLevel;
  maxLevel?: CalendarLevel;
  variant?: DateInputProps["variant"];
  classNames?: DateInputProps["classNames"];
  popoverProps?: DateInputProps["popoverProps"];
};

export const DateField = <TFieldValues extends FieldValues>({
  disabled,
  fieldPath,
  label,
  maxLength,
  onBlur: _onBlur,
  onChange: _onChange,
  onFocus,
  autoFocus,
  autoComplete,
  inputRef,
  clearable = true,
  minDate,
  maxDate,
  ...rest
}: Props<TFieldValues>) => {
  const { formState, control } = useFormContext<TFieldValues>();
  const {
    field: { ref, value, onChange: fieldOnChange, onBlur: fieldOnBlur, name },
  } = useController<TFieldValues>({ name: fieldPath, control });

  const internalRef = useRef<HTMLInputElement>(null);

  const errorMessage = (get(formState.errors, fieldPath) as
    | { message?: string }
    | undefined)?.message;

  return (
    <DateInput
      // Mantine emits a YYYY-MM-DD string, or null when cleared. Keep the form
      // value a string ("" when empty) so it stays in sync with the schema —
      // an empty/invalid date then surfaces as a validation error.
      onChange={(next) => {
        fieldOnChange(next ?? "");
        // Clearing via the cross: re-focus the field so the picker reopens for
        // immediate re-entry (focus opens the calendar).
        if (next == null) {
          requestAnimationFrame(() => internalRef.current?.focus());
        }
      }}
      // Chain RHF's blur (marks the field touched) with the caller's onBlur —
      // for grid cells that's the save-on-blur. Forgetting the latter is why
      // editing a date didn't persist.
      onBlur={(e) => {
        fieldOnBlur();
        _onBlur?.(e);
      }}
      name={name}
      ref={mergeRefs(inputRef, ref, internalRef)}
      label={label}
      onFocus={onFocus}
      maxLength={maxLength}
      disabled={disabled}
      value={value}
      error={errorMessage}
      autoFocus={autoFocus}
      autoComplete={autoComplete}
      clearable={clearable}
      minDate={minDate || undefined}
      maxDate={maxDate || undefined}
      {...rest}
    />
  );
};
