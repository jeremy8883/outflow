import type { FocusEventHandler } from "react";
import type { FieldPath, FieldValues } from "react-hook-form";
import { get, useController, useFormContext } from "react-hook-form";
import { Select } from "../../../components/Select";
import type { ComboboxData, SelectProps } from "@mantine/core";

export type Props<TFieldValues extends FieldValues> = {
  disabled?: boolean;
  fieldPath: FieldPath<TFieldValues>;
  label?: React.ReactNode;
  maxLength?: number;
  optional?: boolean;
  autoFocus?: boolean;
  className?: string;
  description?: string;
  placeholder?: string;
  options: ComboboxData;
  onBlur?: FocusEventHandler<HTMLInputElement>;
  onChange?: (value: string | null) => void;
  onFocus?: FocusEventHandler<HTMLInputElement>;
  searchable?: boolean;
  tooltip?: string | null;
  limit?: number;
  clearable?: boolean;
  allowDeselect?: boolean;
  variant?: SelectProps["variant"];
  classNames?: SelectProps["classNames"];
  comboboxProps?: SelectProps["comboboxProps"];
};

// Select component docs:
//   https://mantine.dev/core/select/
export const SelectField = <TFieldValues extends FieldValues>({
  disabled,
  fieldPath,
  label,
  maxLength,
  onBlur,
  onChange,
  autoFocus,
  options,
  optional: _optional,
  allowDeselect = false,
  ...rest
}: Props<TFieldValues>) => {
  const { control, formState } = useFormContext<TFieldValues>();
  const {
    field: { ref, value, onChange: fieldOnChange, onBlur: fieldOnBlur, name },
  } = useController({ name: fieldPath, control });

  const errorMessage = (get(formState.errors, fieldPath) as
    | { message?: string }
    | undefined)?.message;

  return (
    <Select
      label={label}
      data={options}
      error={errorMessage}
      maxLength={maxLength}
      disabled={disabled}
      ref={ref}
      name={name}
      value={value ?? null}
      autoFocus={autoFocus}
      allowDeselect={allowDeselect}
      onChange={(v) => {
        fieldOnChange(v);
        onChange?.(v);
      }}
      onBlur={(event) => {
        fieldOnBlur();
        onBlur?.(event);
      }}
      {...rest}
    />
  );
};
