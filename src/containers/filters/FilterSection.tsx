import type { ReactNode } from "react";
import { Group, Paper } from "@mantine/core";

/** Layout shell for a page's filter controls: a bordered card with its children
 *  laid out in a wrapping, bottom-aligned row. Drop filter hook nodes straight
 *  in. Kept presentational so any page can reuse it. */
export const FilterSection = ({ children }: { children: ReactNode }) => (
  <Paper withBorder p="sm" radius="md">
    <Group gap="md" align="flex-end" wrap="wrap">
      {children}
    </Group>
  </Paper>
);
