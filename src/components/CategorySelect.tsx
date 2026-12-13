import { useMemo, useState } from "react";
import { Combobox, InputBase, useCombobox } from "@mantine/core";

import { useCategories, useCreateCategory } from "../api/categories";
import { useCategoryGroups } from "../api/categoryGroups";
import { showErrorNotification } from "../utils/notifications";
import type { Category } from "../types";

const CREATE_VALUE = "__create__";

type Section = {
  key: string;
  label: string | null;
  items: Category[];
};

type Props = {
  /** Selected category id as a string, or `null`. */
  value: string | null;
  onChange: (value: string | null) => void;
  label?: React.ReactNode;
  placeholder?: string;
  error?: string;
  /** Newly-created categories use this kind (matches the transactions grid). */
  createKind?: string;
};

/** A category picker with inline "+ Create" — the same affordance the
 *  transactions grid offers, packaged as a standalone labelled field. */
export const CategorySelect = ({
  value,
  onChange,
  label,
  placeholder = "Pick a category",
  error,
  createKind = "expense",
}: Props) => {
  // No `= []` defaults: an empty array is indistinguishable from loading/errored,
  // which would render the picker as the misleading "No categories" empty state.
  // Read `.data` only once present; until both resolve the field is gated
  // (disabled + a loading/error placeholder, below) so its dropdown never opens
  // to show a populated-looking empty list. The derivations below guard on the
  // same absence rather than defaulting.
  const categoriesQuery = useCategories();
  const groupsQuery = useCategoryGroups();
  const createCategory = useCreateCategory();
  const categories = categoriesQuery.data;
  const groups = groupsQuery.data;
  const notReady = !categories || !groups;
  const loadError =
    categoriesQuery.isLoadingError || groupsQuery.isLoadingError;

  const combobox = useCombobox({
    onDropdownClose: () => combobox.resetSelectedOption(),
  });

  const selected = useMemo(
    () =>
      value == null || !categories
        ? null
        : categories.find((c) => String(c.id) === String(value)) ?? null,
    [categories, value],
  );

  const [search, setSearch] = useState("");
  const displayValue = combobox.dropdownOpened ? search : selected?.name ?? "";

  const trimmed = search.trim();
  const lower = trimmed.toLowerCase();
  const filtered = useMemo(() => {
    if (!categories) return [];
    const pickable = categories.filter((c) => !c.system);
    return lower
      ? pickable.filter((c) => c.name.toLowerCase().includes(lower))
      : pickable;
  }, [categories, lower]);
  const hasExact = useMemo(
    () => categories?.some((c) => c.name.toLowerCase() === lower) ?? false,
    [categories, lower],
  );
  const canCreate = trimmed.length > 0 && !hasExact;

  const sections = useMemo<Section[]>(() => {
    if (!groups) return [];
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
      if (items?.length) out.push({ key: `g${g.id}`, label: g.name, items });
    }
    const ungrouped = byGroup.get("none");
    if (ungrouped?.length) {
      out.push({
        key: "ungrouped",
        label: out.length > 0 ? "Ungrouped" : null,
        items: ungrouped,
      });
    }
    return out;
  }, [filtered, groups]);

  const handleOptionSubmit = async (val: string) => {
    if (val === CREATE_VALUE) {
      try {
        const created = await createCategory.mutateAsync({
          name: trimmed,
          kind: createKind,
          group_id: null,
        });
        onChange(String(created.id));
      } catch (e) {
        showErrorNotification(String(e), "Couldn't create category");
      }
    } else {
      onChange(val);
    }
    setSearch("");
    combobox.closeDropdown();
  };

  return (
    <Combobox
      store={combobox}
      onOptionSubmit={(val) => void handleOptionSubmit(val)}
    >
      <Combobox.Target>
        <InputBase
          label={label}
          error={error}
          value={displayValue}
          // Disabled until the reads resolve so the dropdown can't open onto an
          // empty option list — the placeholder says why instead of implying
          // there are no categories.
          disabled={notReady}
          placeholder={
            loadError
              ? "Couldn't load categories"
              : notReady
                ? "Loading…"
                : placeholder
          }
          rightSection={<Combobox.Chevron />}
          rightSectionPointerEvents="none"
          onChange={(e) => {
            combobox.openDropdown();
            combobox.updateSelectedOptionIndex();
            setSearch(e.currentTarget.value);
          }}
          onClick={() => combobox.openDropdown()}
          onFocus={() => setSearch("")}
          onBlur={() => {
            combobox.closeDropdown();
            setSearch("");
          }}
        />
      </Combobox.Target>
      <Combobox.Dropdown>
        <Combobox.Options>
          {sections.length === 0 && !canCreate && (
            <Combobox.Empty>No categories</Combobox.Empty>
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
  );
};
