import { Group, Stack, Switch } from "@mantine/core";

import { useAccounts } from "../../api/accounts";
import { useCategoryGroups } from "../../api/categoryGroups";
import { DateRangePresets } from "../../containers/filters/DateRangePresets";
import { FilterPresetButton } from "../../containers/filters/FilterPresetButton";
import { FilterSection } from "../../containers/filters/FilterSection";
import { thisYearRange } from "../../containers/filters/dateRangePresets";
import { useDateRangeFilter } from "../../containers/filters/useDateRangeFilter";
import { useMultiDropdownFilter } from "../../containers/filters/useMultiDropdownFilter";
import { isInvestmentKind } from "../../utils/accounts";
import { useSearchParamString, useSetSearchParam } from "../../utils/routing";
import {
  ACCOUNT_KEY,
  CASHFLOW_KEY,
  GROUPS_KEY,
  RANGE_KEY,
  type ReportView,
} from "./reportFilters";

/** The reports filter bar: account picker, category-group picker, date-range
 *  presets + custom picker, and a reset. Every control is route-derived (see
 *  {@link useReportFilter}), so
 *  there's nothing to lift — the page reads the same query params independently.
 *  The category and cash-flow controls are spending concepts, so they render
 *  only in the cash-flow view; net worth keeps just accounts + date range. */
export const ReportsFilters = ({ view }: { view: ReportView }) => {
  // No `= []` default: an empty array is indistinguishable from loading/errored,
  // which would render the account picker as "you have no accounts". Read `.data`
  // only once present; until then the control is disabled with an explanatory
  // placeholder — the date/cash-flow controls keep working.
  const accountsQuery = useAccounts();
  // Investment accounts (INVESTMENT_KINDS) aren't selectable in the cash-flow
  // view: the backend excludes them from every spending report (they live in
  // the sidebar's Investments section instead), so offering one would only ever
  // produce an empty report. Net worth is exactly where they belong, so that
  // view keeps them. (An investment id left in the URL after switching back is
  // harmless — the backend still excludes it.)
  const accountItems = accountsQuery.data
    ? accountsQuery.data
        .filter((a) => view === "net-worth" || !isInvestmentKind(a.kind))
        .map((a) => ({
          value: String(a.id),
          label: a.name,
        }))
    : [];

  const [, accountNode] = useMultiDropdownFilter({
    label: "Accounts",
    qsKey: ACCOUNT_KEY,
    items: accountItems,
    placeholder: accountsQuery.isLoadingError
      ? "Couldn't load accounts"
      : !accountsQuery.data
        ? "Loading…"
        : "All accounts",
    disabled: !accountsQuery.data,
  });

  // Same unresolved-query treatment as the account picker above.
  const groupsQuery = useCategoryGroups();
  const groupItems = groupsQuery.data
    ? groupsQuery.data.map((g) => ({
        value: String(g.id),
        label: g.name,
      }))
    : [];

  const [, groupsNode] = useMultiDropdownFilter({
    label: "Categories",
    qsKey: GROUPS_KEY,
    items: groupItems,
    placeholder: groupsQuery.isLoadingError
      ? "Couldn't load categories"
      : !groupsQuery.data
        ? "Loading…"
        : "All categories",
    disabled: !groupsQuery.data,
  });

  const [range, rangeNode, setRange] = useDateRangeFilter({
    label: "Date range",
    qsKey: RANGE_KEY,
    defaultValue: thisYearRange(),
  });

  const cashFlow = useSearchParamString(CASHFLOW_KEY) === "1";
  const setParam = useSetSearchParam();

  return (
    <FilterSection>
      <Stack gap="sm" w="100%">
        <DateRangePresets value={range} onChange={setRange} />
        <Group gap="md" align="flex-end">
          {accountNode}
          {view === "cash-flow" && groupsNode}
          {rangeNode}
          {view === "cash-flow" && (
            <Switch
              label="Cash flow"
              description="Count loan payments as spending; hide loan accounts"
              checked={cashFlow}
              onChange={(e) =>
                setParam(CASHFLOW_KEY, e.currentTarget.checked ? "1" : null)
              }
            />
          )}
          <FilterPresetButton
            label="Reset"
            allFilterKeys={[ACCOUNT_KEY, GROUPS_KEY, RANGE_KEY, CASHFLOW_KEY]}
            isResetButton
          />
        </Group>
      </Stack>
    </FilterSection>
  );
};
