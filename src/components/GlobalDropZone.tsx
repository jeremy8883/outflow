import { Stack, Text } from "@mantine/core";
import { useEffect, useState } from "react";

import { useImport } from "./importContext";
import classes from "./GlobalDropZone.module.css";

/**
 * The single, app-wide file drop target. It only registers itself and renders
 * the overlay: the ImportProvider's window listeners read the dropped files and
 * open the import modal, which maps each file to an account by filename (files
 * it can't guess fall back to the `?account=` being viewed).
 */
export const GlobalDropZone = () => {
  const { registerDropZone, hoveredZone, dragging } = useImport();
  const [el, setEl] = useState<HTMLDivElement | null>(null);

  useEffect(() => {
    if (!el) return;
    return registerDropZone(el);
  }, [el, registerDropZone]);

  const active = hoveredZone === el;
  const className =
    classes.overlay +
    (dragging ? ` ${classes.visible}` : "") +
    (active ? ` ${classes.active}` : "");

  return (
    <div ref={setEl} className={className} aria-hidden={!dragging}>
      <Stack gap={2} className={classes.label}>
        <Text fw={600}>Drop bank exports to import</Text>
        <Text size="sm" c="dimmed">
          CSV or QIF — each file is matched to an account
        </Text>
      </Stack>
    </div>
  );
};
