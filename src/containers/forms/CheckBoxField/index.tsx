import type { ChangeEventHandler, FocusEventHandler } from "react";
import { useId } from "react";
import type { FieldPath, FieldValues } from "react-hook-form";
import { get, useFormContext } from "react-hook-form";

import { Checkbox, type CheckboxProps } from "@mantine/core";

export type Props<TFieldValues extends FieldValues> = {
  disabled?: boolean;
  fieldPath: FieldPath<TFieldValues>;
  label?: string;
  maxLength?: number;
  onBlur?: FocusEventHandler<HTMLInputElement>;
  onChange?: ChangeEventHandler<HTMLInputElement>;
  className?: string;
  classNames?: CheckboxProps["classNames"];
};

export const CheckBoxField = <TFieldValues extends FieldValues>({
  disabled,
  fieldPath,
  label,
  onBlur,
  onChange,
  ...rest
}: Props<TFieldValues>) => {
  const { register, formState } = useFormContext<TFieldValues>();
  const id = useId();

  const errorMessage = (get(formState.errors, fieldPath) as
    | { message?: string }
    | undefined)?.message;

  return (
    <Checkbox
      type="checkbox"
      {...register(fieldPath, {
        onBlur,
        onChange,
      })}
      id={id}
      disabled={disabled}
      error={errorMessage}
      label={label}
      {...rest}
    />
  );
};
