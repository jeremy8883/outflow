import { ActionIcon, Group, Text } from "@mantine/core";
import { ChevronLeftIcon, ChevronRightIcon } from "@heroicons/react/24/outline";

type Props = {
  /** Zero-based current page. */
  page: number;
  pageSize: number;
  /** Total rows across all pages. */
  total: number;
  onPrev: () => void;
  onNext: () => void;
};

/** A compact "1–10 of 47" range label plus prev/next buttons. Presentation
 *  only — the parent owns the page state and decides whether paging is client-
 *  or server-side. */
export const Pager = ({ page, pageSize, total, onPrev, onNext }: Props) => {
  const start = page * pageSize;
  const end = Math.min(start + pageSize, total);
  return (
    <Group justify="space-between">
      <Text size="xs" c="dimmed">
        {start + 1}–{end} of {total}
      </Text>
      <Group gap={4} wrap="nowrap">
        <ActionIcon
          variant="default"
          size="sm"
          disabled={page === 0}
          onClick={onPrev}
          aria-label="Previous page"
        >
          <ChevronLeftIcon style={{ width: 14, height: 14 }} />
        </ActionIcon>
        <ActionIcon
          variant="default"
          size="sm"
          disabled={end >= total}
          onClick={onNext}
          aria-label="Next page"
        >
          <ChevronRightIcon style={{ width: 14, height: 14 }} />
        </ActionIcon>
      </Group>
    </Group>
  );
};
