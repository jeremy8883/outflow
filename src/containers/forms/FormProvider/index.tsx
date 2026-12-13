import { useCallback } from "react";
import type {
  SubmitHandler,
  FormProviderProps,
  FieldValues,
  SubmitErrorHandler,
  FieldErrors,
} from "react-hook-form";
import { FormProvider as FormProviderRaw } from "react-hook-form";

/**
 * Wrapper around react-hook-form's FormProvider component,
 * which also includes the native form element, because that's what we want 99.9% of the time.
 */
export const FormProvider = <
  TFieldValues extends FieldValues,
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  TContext = any,
  TTransformedValues = TFieldValues,
>({
  onSubmit,
  onInvalid,
  children,
  onKeyDown,
  className,
  style,
  noFormElement,
  ...form
}: FormProviderProps<TFieldValues, TContext, TTransformedValues> & {
  onSubmit: SubmitHandler<TTransformedValues>;
  onKeyDown?: React.KeyboardEventHandler<HTMLFormElement>;
  onInvalid?: SubmitErrorHandler<TFieldValues>;
  className?: string;
  style?: React.CSSProperties;
  /**
   * Skip rendering the wrapping `<form>` element. Use this when the form
   * provider sits inside markup that doesn't allow a form child (most
   * notably inside a `<tbody>`). Submit must be invoked programmatically
   * via `methods.handleSubmit(...)`.
   */
  noFormElement?: boolean;
}) => {
  const handleInvalid = useCallback(
    (errors: FieldErrors<TFieldValues>, event?: React.BaseSyntheticEvent) => {
      console.error("Form validation error: ", errors);
      onInvalid?.(errors, event);
    },
    [onInvalid],
  );
  return (
    <FormProviderRaw {...form}>
      {noFormElement ? (
        children
      ) : (
        <form
          noValidate
          onSubmit={form.handleSubmit(onSubmit, handleInvalid)}
          onKeyDown={onKeyDown}
          className={className}
          style={style}
        >
          {children}
        </form>
      )}
    </FormProviderRaw>
  );
};
