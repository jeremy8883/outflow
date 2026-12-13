import { memo, useEffect, useMemo, useRef, useState } from "react";
import { Combobox, InputBase, Table, useCombobox } from "@mantine/core";

import styles from "../../containers/DataTable/DataTable.module.css";
import type { User } from "../../api/users";

type Props = {
  name?: string;
  /** Selected owner (users.id) as a string, or null for unattributed. */
  value: string | null;
  onChange: (value: string | null) => void;
  onBlur?: () => void;
  /** The household's users, passed once from the grid (not subscribed per
   *  row) — same pattern as CategoryCell. */
  users: User[];
  placeholder?: string;
};

// Picks "no owner" — clears an attribution from the same dropdown.
const NOBODY_VALUE = "__nobody__";

// At rest the cell is a plain native input, mirroring CategoryCell: every
// visible row renders one, so it must stay cheap. The Combobox editor mounts
// only once the cell is focused.
const RestingOwnerCell = ({
  name,
  displayName,
  placeholder,
  onActivate,
}: {
  name?: string;
  displayName: string;
  placeholder?: string;
  onActivate: (open: boolean) => void;
}) => {
  // Click should pop the dropdown open on upgrade; keyboard focus shouldn't.
  const pointer = useRef(false);
  return (
    <Table.Td>
      <input
        name={name}
        className={styles.cellInputNative}
        value={displayName}
        placeholder={placeholder}
        readOnly
        onMouseDown={() => {
          pointer.current = true;
        }}
        onFocus={() => {
          onActivate(pointer.current);
          pointer.current = false;
        }}
      />
    </Table.Td>
  );
};

const OwnerEditor = ({
  name,
  value,
  onChange,
  onBlur,
  users,
  placeholder,
  autoOpen,
  onDone,
}: Props & { autoOpen: boolean; onDone: () => void }) => {
  const combobox = useCombobox({
    onDropdownClose: () => combobox.resetSelectedOption(),
  });

  useEffect(() => {
    if (autoOpen) combobox.openDropdown();
    // Mount-only — autoOpen is fixed for this editor instance.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const selected = useMemo(
    () => users.find((u) => String(u.id) === String(value)) ?? null,
    [users, value],
  );

  const handleOptionSubmit = (val: string) => {
    onChange(val === NOBODY_VALUE ? null : val);
    combobox.closeDropdown();
  };

  return (
    <Table.Td>
      <Combobox
        store={combobox}
        withinPortal
        onOptionSubmit={handleOptionSubmit}
      >
        <Combobox.Target>
          <InputBase
            name={name}
            autoFocus
            readOnly
            value={selected?.display_name ?? ""}
            placeholder={placeholder}
            variant="unstyled"
            classNames={{ input: styles.cellInput }}
            rightSection={<Combobox.Chevron />}
            rightSectionPointerEvents="none"
            onKeyDown={(e) => {
              // Enter opens the closed dropdown (stopPropagation keeps it from
              // submitting the draft row); when open, the combobox handles it.
              if (e.key === "Enter" && !combobox.dropdownOpened) {
                e.preventDefault();
                e.stopPropagation();
                combobox.openDropdown();
              }
            }}
            onClick={() => combobox.openDropdown()}
            onBlur={() => {
              combobox.closeDropdown();
              onBlur?.();
              // Drop back to the cheap resting cell once focus leaves.
              onDone();
            }}
          />
        </Combobox.Target>
        <Combobox.Dropdown style={{ minWidth: 180 }}>
          <Combobox.Options mah={280} style={{ overflowY: "auto" }}>
            <Combobox.Option value={NOBODY_VALUE}>
              <span style={{ fontStyle: "italic", opacity: 0.7 }}>Nobody</span>
            </Combobox.Option>
            {users.map((u) => (
              <Combobox.Option value={String(u.id)} key={u.id}>
                {u.display_name}
              </Combobox.Option>
            ))}
          </Combobox.Options>
        </Combobox.Dropdown>
      </Combobox>
    </Table.Td>
  );
};

/** Who made the purchase — a small fixed dropdown over the household's users
 *  plus "Nobody". Same resting/editing split as CategoryCell so virtualized
 *  rows stay cheap. */
const OwnerCellComponent = (props: Props) => {
  const { name, value, placeholder, users } = props;
  const [editing, setEditing] = useState<{ open: boolean } | null>(null);

  const displayName = useMemo(() => {
    if (value == null) return "";
    return users.find((u) => String(u.id) === String(value))?.display_name ?? "";
  }, [users, value]);

  if (!editing) {
    return (
      <RestingOwnerCell
        name={name}
        displayName={displayName}
        placeholder={placeholder}
        onActivate={(open) => setEditing({ open })}
      />
    );
  }
  return (
    <OwnerEditor
      {...props}
      autoOpen={editing.open}
      onDone={() => setEditing(null)}
    />
  );
};

export const OwnerCell = memo(OwnerCellComponent);
