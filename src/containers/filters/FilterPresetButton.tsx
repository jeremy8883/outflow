import { Button } from "@mantine/core";
import { useSearchParams } from "react-router";

/** A button that applies a fixed set of filter values (or, as a reset, clears
 *  them). It first removes every key in `allFilterKeys`, then sets the entries
 *  in `filters` — so it owns a group of params wholesale. When not a reset, it
 *  highlights while the current URL already matches its `filters`.
 *
 *  Reset: `<FilterPresetButton label="Reset" allFilterKeys={[...]} isResetButton />`. */
export const FilterPresetButton = ({
  label,
  filters = {},
  allFilterKeys,
  isResetButton = false,
  size = "xs",
}: {
  label: string;
  filters?: Record<string, string>;
  allFilterKeys: Iterable<string>;
  isResetButton?: boolean;
  size?: string;
}) => {
  const [params, setParams] = useSearchParams();
  const keys = [...allFilterKeys];
  const isActive =
    !isResetButton && keys.every((k) => (filters[k] ?? "") === (params.get(k) ?? ""));

  const apply = () =>
    setParams((prev) => {
      const next = new URLSearchParams(prev);
      for (const k of keys) next.delete(k);
      for (const [k, v] of Object.entries(filters)) if (v) next.set(k, v);
      return next;
    });

  return (
    <Button
      size={size}
      variant={isResetButton ? "subtle" : isActive ? "filled" : "default"}
      onClick={apply}
    >
      {label}
    </Button>
  );
};
