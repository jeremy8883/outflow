import type { ChangeEventHandler, FocusEventHandler } from "react";
import type { FieldPath, FieldValues } from "react-hook-form";
import { get, useFormContext } from "react-hook-form";

import { PasswordInput, type TextInputProps } from "@mantine/core";
import { TextInput } from "../../../components/TextInput";
import mergeRefs from "merge-refs";

export type Props<TFieldValues extends FieldValues> = {
  disabled?: boolean;
  fieldPath: FieldPath<TFieldValues>;
  label?: React.ReactNode;
  maxLength?: number;
  optional?: boolean;
  type?: "text" | "email" | "tel" | "url" | "password" | "number";
  step?: number;
  min?: number;
  defaultValue?: string;
  autoFocus?: boolean;
  autoComplete?: string;
  className?: string;
  description?: string;
  placeholder?: string;
  variant?: TextInputProps["variant"];
  classNames?: TextInputProps["classNames"];
  inputRef?: React.Ref<HTMLInputElement>;
  onBlur?: FocusEventHandler<HTMLInputElement>;
  onChange?: ChangeEventHandler<HTMLInputElement>;
  onFocus?: FocusEventHandler<HTMLInputElement>;
  id?: string;
};

export const TextField = <TFieldValues extends FieldValues>({
  disabled,
  fieldPath,
  label,
  maxLength,
  onBlur,
  onChange,
  onFocus,
  autoFocus,
  type = "text",
  defaultValue,
  autoComplete,
  inputRef,
  ...rest
}: Props<TFieldValues>) => {
  const { register, formState } = useFormContext<TFieldValues>();

  const errorMessage = (get(formState.errors, fieldPath) as
    | { message?: string }
    | undefined)?.message;

  const Comp = type === "password" ? PasswordInput : TextInput;

  const { ref: registerRef, ...restRegister } = register(fieldPath, {
    onBlur,
    onChange,
  });

  return (
    <Comp
      {...restRegister}
      ref={mergeRefs(inputRef, registerRef)}
      label={label}
      onFocus={onFocus}
      maxLength={maxLength}
      disabled={disabled}
      type={type}
      defaultValue={defaultValue}
      autoFocus={autoFocus}
      autoComplete={autoComplete}
      error={errorMessage}
      {...rest}
    />
  );
};
