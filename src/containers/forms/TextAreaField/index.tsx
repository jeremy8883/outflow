import type { ChangeEventHandler, FocusEventHandler } from "react";
import type { FieldPath, FieldValues } from "react-hook-form";
import { get, useFormContext } from "react-hook-form";
import { TextArea } from "../../../components/TextArea";

export type Props<TFieldValues extends FieldValues> = {
  disabled?: boolean;
  fieldPath: FieldPath<TFieldValues>;
  label?: string;
  maxLength?: number;
  optional?: boolean;
  defaultValue?: string;
  className?: string;
  minRows?: number;
  maxRows?: number;
  autosize?: boolean;
  autoFocus?: boolean;
  onBlur?: FocusEventHandler<HTMLTextAreaElement>;
  onChange?: ChangeEventHandler<HTMLTextAreaElement>;
  onFocus?: FocusEventHandler<HTMLTextAreaElement>;
  rightSection?: React.ReactNode;
  resize?: "none" | "both" | "horizontal" | "vertical";
};

export const TextAreaField = <TFieldValues extends FieldValues>({
  disabled,
  fieldPath,
  label,
  maxLength,
  onBlur,
  onChange,
  onFocus,
  autosize,
  defaultValue,
  ...rest
}: Props<TFieldValues>) => {
  const { register, formState } = useFormContext<TFieldValues>();

  const errorMessage = (get(formState.errors, fieldPath) as
    | { message?: string }
    | undefined)?.message;

  return (
    <TextArea
      {...register(fieldPath, {
        onBlur,
        onChange,
      })}
      label={label}
      onFocus={onFocus}
      autosize={autosize}
      maxLength={maxLength}
      disabled={disabled}
      defaultValue={defaultValue}
      error={errorMessage}
      {...rest}
    />
  );
};
