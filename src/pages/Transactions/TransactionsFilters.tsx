import { MagnifyingGlassIcon } from "@heroicons/react/24/outline";
import { Group, Stack } from "@mantine/core";

import { useCategories } from "../../api/categories";
import { DateRangePresets } from "../../containers/filters/DateRangePresets";
import {
  DATE_PRESETS,
  DAY_PRESETS,
  last12mRange,
} from "../../containers/filters/dateRangePresets";
import { FilterPresetButton } from "../../containers/filters/FilterPresetButton";
import { FilterSection } from "../../containers/filters/FilterSection";
import { useDateRangeFilter } from "../../containers/filters/useDateRangeFilter";
import { useDropdownFilter } from "../../containers/filters/useDropdownFilter";
import { useNumberRangeFilter } from "../../containers/filters/useNumberRangeFilter";
import { useTextFilter } from "../../containers/filters/useTextFilter";
import {
  AMOUNT_KEY,
  CATEGORY_KEY,
  RANGE_KEY,
  SEARCH_KEY,
  TRANSACTION_FILTER_KEYS,
  UNCATEGORIZED_VALUE,
} from "./transactionsFilters";

/** The transactions filter bar: description search, category picker, and a
 *  date-range (presets + custom). Account isn't here — it's chosen in the
 *  sidebar. Every control is route-derived (see {@link useTransactionFilter}),
 *  so there's nothing to lift; the page reads the same query params. */
const TRANSACTION_PRESETS = [...DAY_PRESETS, ...DATE_PRESETS];

export const TransactionsFilters = () => {
  // No `= []` default: an empty array is indistinguishable from loading/errored,
  // which would render the category picker as "you have no categories". Read
  // `.data` only once present; while it loads (or if it fails) we disable just
  // this one control with an explanatory placeholder — the rest of the filter
  // bar keeps working.
  const categoriesQuery = useCategories();
  // "Uncategorized" is pinned to the top — it's the most-used filter when
  // triaging freshly imported rows that still need a category.
  const categoryItems = categoriesQuery.data
    ? [
        { value: UNCATEGORIZED_VALUE, label: "Uncategorized" },
        ...categoriesQuery.data
          .filter((c) => !c.system)
          .map((c) => ({ value: String(c.id), label: c.name })),
      ]
    : [];

  const [, searchNode] = useTextFilter({
    label: "Search",
    qsKey: SEARCH_KEY,
    placeholder: "Description…",
    leftSection: <MagnifyingGlassIcon style={{ width: 16, height: 16 }} />,
    w: 240,
  });

  const [, categoryNode] = useDropdownFilter({
    label: "Category",
    qsKey: CATEGORY_KEY,
    items: categoryItems,
    placeholder: categoriesQuery.isLoadingError
      ? "Couldn't load categories"
      : !categoriesQuery.data
        ? "Loading…"
        : "All categories",
    disabled: !categoriesQuery.data,
  });

  const [range, rangeNode, setRange] = useDateRangeFilter({
    label: "Date range",
    qsKey: RANGE_KEY,
    // Defaults to the last 12 months (matches useTransactionFilter), so the
    // window is elided from the URL until the user changes it.
    defaultValue: last12mRange(),
  });

  // Matches on the amount magnitude, so one window catches inflow and outflow.
  const [, amountNode] = useNumberRangeFilter({
    label: "Amount",
    qsKey: AMOUNT_KEY,
  });

  return (
    <FilterSection>
      <Stack gap="sm" w="100%">
        <DateRangePresets
          value={range}
          onChange={setRange}
          presets={TRANSACTION_PRESETS}
        />
        <Group gap="md" align="flex-end">
          {searchNode}
          {categoryNode}
          {rangeNode}
          {amountNode}
          <FilterPresetButton
            label="Reset"
            allFilterKeys={TRANSACTION_FILTER_KEYS}
            isResetButton
          />
        </Group>
      </Stack>
    </FilterSection>
  );
};
