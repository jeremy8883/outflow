import { MagnifyingGlassIcon } from "@heroicons/react/24/outline";

import { FilterPresetButton } from "../../containers/filters/FilterPresetButton";
import { FilterSection } from "../../containers/filters/FilterSection";
import { useDropdownFilter } from "../../containers/filters/useDropdownFilter";
import { useTextFilter } from "../../containers/filters/useTextFilter";
import type { CategoryGroup } from "../../types";
import {
  CATEGORY_FILTER_KEYS,
  GROUP_KEY,
  KIND_KEY,
  SEARCH_KEY,
  UNGROUPED,
} from "./categoriesFilters";

const KIND_ITEMS = [
  { value: "income", label: "Income" },
  { value: "expense", label: "Expense" },
];

/** The categories filter bar: name search, group picker, and kind. Every control
 *  is route-derived (see {@link useCategoriesFilter}), so the page reads the same
 *  query params independently. */
export const CategoriesFilters = ({ groups }: { groups: CategoryGroup[] }) => {
  const groupItems = [
    ...groups.map((g) => ({ value: String(g.id), label: g.name })),
    { value: UNGROUPED, label: "Ungrouped" },
  ];

  const [, searchNode] = useTextFilter({
    label: "Search",
    qsKey: SEARCH_KEY,
    placeholder: "Name…",
    leftSection: <MagnifyingGlassIcon style={{ width: 16, height: 16 }} />,
  });

  const [, groupNode] = useDropdownFilter({
    label: "Group",
    qsKey: GROUP_KEY,
    items: groupItems,
    placeholder: "All groups",
  });

  const [, kindNode] = useDropdownFilter({
    label: "Kind",
    qsKey: KIND_KEY,
    items: KIND_ITEMS,
    placeholder: "All kinds",
    searchable: false,
    w: 160,
  });

  return (
    <FilterSection>
      {searchNode}
      {groupNode}
      {kindNode}
      <FilterPresetButton
        label="Reset"
        allFilterKeys={CATEGORY_FILTER_KEYS}
        isResetButton
      />
    </FilterSection>
  );
};
