import { memo, useEffect, useMemo, useRef, useState } from "react";
import { Combobox, InputBase, Table, useCombobox } from "@mantine/core";

import styles from "../../containers/DataTable/DataTable.module.css";
import { showErrorNotification } from "../../utils/notifications";
import type { Category, CategoryGroup } from "../../types";

type Props = {
  name?: string;
  /** Selected category id as a string, or null. */
  value: string | null;
  onChange: (value: string | null) => void;
  placeholder?: string;
  onBlur?: () => void;
  /** Category data + creator are passed in once from the grid rather than
   *  subscribed to per row — at hundreds of rows the per-row queries were the
   *  dominant mount cost. */
  categories: Category[];
  groups: CategoryGroup[];
  onCreateCategory: (name: string) => Promise<Category>;
};

const CREATE_VALUE = "__create__";
// Picks "no category" — lets a categorised row be explicitly cleared from the
// same dropdown. `onChange(null)` is the uncategorised state.
const UNCATEGORIZE_VALUE = "__uncategorize__";

type Section = {
  key: string;
  label: string | null;
  items: Category[];
};

// At rest the cell is a plain native input — no Combobox store, no Popover, no
// section memos. Every visible (and overscanned) row renders one of these, so
// keeping it cheap is what makes scrolling a big ledger smooth. The full editor
// only mounts once the cell is focused.
const RestingCategoryCell = ({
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
  // Did a pointer start this focus? A click should open the dropdown on upgrade;
  // keyboard focus (arrow-nav / tab) should just focus, not pop it open.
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

// The full combobox editor, mounted only while the cell is focused.
const CategoryEditor = ({
  name,
  value,
  onChange,
  placeholder,
  onBlur,
  categories,
  groups,
  onCreateCategory,
  autoOpen,
  onDone,
}: Props & { autoOpen: boolean; onDone: () => void }) => {
  const combobox = useCombobox({
    onDropdownClose: () => combobox.resetSelectedOption(),
  });

  // Open on mount when the upgrade came from a click (autoOpen); a keyboard
  // focus leaves it closed.
  useEffect(() => {
    if (autoOpen) combobox.openDropdown();
    // Mount-only — autoOpen is fixed for this editor instance.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const selected = useMemo(() => {
    if (value == null) return null;
    return categories.find((c) => String(c.id) === String(value)) ?? null;
  }, [categories, value]);

  // `search` only drives filtering / display while the dropdown is open.
  // Outside of editing, the input shows the current selection's name.
  const [search, setSearch] = useState("");
  const displayValue = combobox.dropdownOpened ? search : (selected?.name ?? "");

  const trimmed = search.trim();
  const lower = trimmed.toLowerCase();
  // System categories (e.g. "Correction") aren't user-pickable. They stay in
  // `categories` so an already-assigned one still resolves its name above.
  const filtered = useMemo(() => {
    const pickable = categories.filter((c) => !c.system);
    return lower
      ? pickable.filter((c) => c.name.toLowerCase().includes(lower))
      : pickable;
  }, [categories, lower]);
  const hasExact = useMemo(
    () => categories.some((c) => c.name.toLowerCase() === lower),
    [categories, lower],
  );
  const canCreate = trimmed.length > 0 && !hasExact;

  const sections = useMemo<Section[]>(() => {
    const byGroup = new Map<number | "none", Category[]>();
    for (const c of filtered) {
      const key: number | "none" = c.group_id ?? "none";
      const list = byGroup.get(key) ?? [];
      list.push(c);
      byGroup.set(key, list);
    }
    const out: Section[] = [];
    for (const g of groups) {
      const items = byGroup.get(g.id);
      if (items?.length) {
        out.push({ key: `g${g.id}`, label: g.name, items });
      }
    }
    const ungrouped = byGroup.get("none");
    if (ungrouped?.length) {
      // Only render the "Ungrouped" header when there are real groups above —
      // otherwise it's just a flat list and a header is noise.
      out.push({
        key: "ungrouped",
        label: out.length > 0 ? "Ungrouped" : null,
        items: ungrouped,
      });
    }
    return out;
  }, [filtered, groups]);

  // Show the "Uncategorized" option only when not searching — while typing the
  // user is looking for a real category, so it'd just be noise.
  const showUncategorize = trimmed.length === 0;

  const handleOptionSubmit = async (val: string) => {
    if (val === CREATE_VALUE) {
      try {
        const created = await onCreateCategory(trimmed);
        onChange(String(created.id));
      } catch (e) {
        showErrorNotification(String(e), "Couldn't create category");
      }
    } else if (val === UNCATEGORIZE_VALUE) {
      onChange(null);
    } else {
      onChange(val);
    }
    setSearch("");
    combobox.closeDropdown();
  };

  return (
    <Table.Td>
      <Combobox
        store={combobox}
        // Render in a portal (Mantine's default, but explicit here) so the
        // dropdown escapes the row's clipped, virtualized cell instead of being
        // truncated by it.
        withinPortal
        onOptionSubmit={(val) => {
          void handleOptionSubmit(val);
        }}
      >
        <Combobox.Target>
          <InputBase
            name={name}
            autoFocus
            value={displayValue}
            placeholder={placeholder}
            variant="unstyled"
            classNames={{ input: styles.cellInput }}
            rightSection={<Combobox.Chevron />}
            rightSectionPointerEvents="none"
            onKeyDown={(e) => {
              // Enter opens the dropdown when it's closed. stopPropagation keeps
              // it from also submitting the draft row. When already open, let the
              // combobox handle Enter to pick the highlighted option.
              if (e.key === "Enter" && !combobox.dropdownOpened) {
                e.preventDefault();
                e.stopPropagation();
                setSearch("");
                combobox.openDropdown();
              }
            }}
            onPaste={(e) => {
              // Pasting an exact category name selects it outright — lets you go
              // row-by-row "down, paste, down, paste" to reuse a category. If it
              // doesn't match any existing category we let the paste fall through
              // to onChange, which opens the dropdown with the "+ Create" option
              // (the normal typing behaviour).
              const text = e.clipboardData.getData("text").trim();
              if (!text) return;
              const match = categories.find(
                (c) => !c.system && c.name.toLowerCase() === text.toLowerCase(),
              );
              if (match) {
                e.preventDefault();
                onChange(String(match.id));
                setSearch("");
                combobox.closeDropdown();
              }
            }}
            onChange={(e) => {
              combobox.openDropdown();
              combobox.updateSelectedOptionIndex();
              setSearch(e.currentTarget.value);
            }}
            onClick={() => combobox.openDropdown()}
            onFocus={(e) => {
              // Select the shown text so typing replaces it (typing opens the
              // dropdown via onChange). `search` is deliberately left alone: a
              // refocus mid-session (see onBlur) resumes the typed filter.
              e.currentTarget.select();
            }}
            onBlur={(e) => {
              combobox.closeDropdown();
              // Auto-save any *submitted* edit; the typed filter itself never
              // dirties the row, so this can run on every blur.
              onBlur?.();
              // A blur with no successor element (relatedTarget null) is not
              // the user leaving the cell — on phones it's the scroll gesture
              // or the keyboard dismissing. Keep the editor (and the typed
              // filter) mounted so tapping back resumes the session; only a
              // real focus move ends it.
              if (e.relatedTarget !== null) {
                setSearch("");
                // Drop back to the cheap resting cell once focus truly leaves.
                onDone();
              }
            }}
          />
        </Combobox.Target>
        {/* Min width keeps the menu readable even though the cell is narrow;
            max height + scroll stops a long category list from running off
            the screen. */}
        <Combobox.Dropdown style={{ minWidth: 260 }}>
          <Combobox.Options mah={280} style={{ overflowY: "auto" }}>
            {sections.length === 0 && !canCreate && !showUncategorize && (
              <Combobox.Empty>No categories</Combobox.Empty>
            )}
            {showUncategorize && (
              <Combobox.Option value={UNCATEGORIZE_VALUE}>
                <span style={{ fontStyle: "italic", opacity: 0.7 }}>
                  Uncategorized
                </span>
              </Combobox.Option>
            )}
            {sections.map((section) => {
              const opts = section.items.map((c) => (
                <Combobox.Option value={String(c.id)} key={c.id}>
                  {c.name}
                </Combobox.Option>
              ));
              return section.label ? (
                <Combobox.Group label={section.label} key={section.key}>
                  {opts}
                </Combobox.Group>
              ) : (
                <Combobox.Group key={section.key}>{opts}</Combobox.Group>
              );
            })}
            {canCreate && (
              <Combobox.Option value={CREATE_VALUE}>
                + Create &ldquo;{trimmed}&rdquo;
              </Combobox.Option>
            )}
          </Combobox.Options>
        </Combobox.Dropdown>
      </Combobox>
    </Table.Td>
  );
};

const CategoryCellComponent = (props: Props) => {
  const { name, value, placeholder, categories } = props;
  // null = resting; { open } = editing, where `open` says whether to pop the
  // dropdown immediately (true for a click, false for keyboard focus).
  const [editing, setEditing] = useState<{ open: boolean } | null>(null);

  const displayName = useMemo(() => {
    if (value == null) return "";
    return categories.find((c) => String(c.id) === String(value))?.name ?? "";
  }, [categories, value]);

  if (!editing) {
    return (
      <RestingCategoryCell
        name={name}
        displayName={displayName}
        placeholder={placeholder}
        onActivate={(open) => setEditing({ open })}
      />
    );
  }
  return (
    <CategoryEditor
      {...props}
      autoOpen={editing.open}
      onDone={() => setEditing(null)}
    />
  );
};

// Memoised so typing in a sibling cell doesn't re-render this cell, and so most
// rows keep the cheap resting input.
export const CategoryCell = memo(CategoryCellComponent);
