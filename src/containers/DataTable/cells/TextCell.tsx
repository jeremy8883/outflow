import type { FocusEventHandler, Ref } from "react";

import { Table } from "@mantine/core";

import { TextInput } from "../../../components/TextInput";
import { CellError } from "../CellError";
import styles from "../DataTable.module.css";

type Props = {
  /** Form field name — kept on the input so tests and arrow-nav can target it. */
  name?: string;
  value: string;
  onChange: (value: string) => void;
  placeholder?: string;
  /** Validation message, shown as a red outline + hover icon (not inline). */
  error?: string;
  inputRef?: Ref<HTMLInputElement>;
  onBlur?: FocusEventHandler<HTMLInputElement>;
};

/** A plain controlled text cell. The grid drives value/onChange directly — no
 *  form library — see useTxRowForm. */
export const TextCell = ({
  name,
  value,
  onChange,
  placeholder,
  error,
  inputRef,
  onBlur,
}: Props) => (
  <Table.Td className={error ? styles.cellTdInvalid : undefined}>
    <TextInput
      ref={inputRef}
      name={name}
      value={value}
      placeholder={placeholder}
      onChange={(e) => onChange(e.currentTarget.value)}
      onBlur={onBlur}
      variant="unstyled"
      classNames={{ input: styles.cellInput }}
      rightSection={error ? <CellError message={error} /> : undefined}
      rightSectionPointerEvents="auto"
    />
  </Table.Td>
);
