import { Button, Group } from "@mantine/core";

import { DATE_PRESETS } from "./dateRangePresets";
import type { DatePreset } from "./dateRangePresets";
import { serializeRange } from "./useDateRangeFilter";
import type { RangeValue } from "./useDateRangeFilter";

/** Quick-pick buttons that drive a date range. The button matching the current
 *  value is highlighted; clicking one calls `onChange` with that window. Pair
 *  with {@link useDateRangeFilter} (pass its `value` and `setRange`). */
export const DateRangePresets = ({
  value,
  onChange,
  presets = DATE_PRESETS,
  size = "xs",
}: {
  value: RangeValue;
  onChange: (r: RangeValue) => void;
  presets?: DatePreset[];
  size?: string;
}) => {
  const current = serializeRange(value);
  return (
    <Group gap="xs">
      {presets.map((p) => {
        const active = serializeRange(p.range()) === current;
        return (
          <Button
            key={p.key}
            size={size}
            variant={active ? "filled" : "default"}
            onClick={() => onChange(p.range())}
          >
            {p.label}
          </Button>
        );
      })}
    </Group>
  );
};
