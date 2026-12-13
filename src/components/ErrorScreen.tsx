import { Button, Center, Stack, Text, Title } from "@mantine/core";
import { ExclamationTriangleIcon } from "@heroicons/react/24/outline";

import { formatError } from "../utils/formatError";

type Props = {
  /** The thrown value from a failed query (TanStack's `error`). Shown as detail
   *  text so the user can see *what* went wrong, not just *that* it did. */
  error?: unknown;
  /** Headline. Defaults to a generic reassurance — override for context. */
  title?: string;
  /** Wires the "Try again" button to a query's `refetch`. Omit to hide it. */
  onRetry?: () => void;
};

/** The standard "a read failed" state. Sized to fill at least 300px so it reads
 *  as a real section rather than a stray line of text, and — crucially — it is
 *  shown *instead of* an empty/"none found" message when a query errors, so the
 *  app never claims there's no data when it simply couldn't load it. */
export const ErrorScreen = ({
  error,
  title = "Something went wrong",
  onRetry,
}: Props) => {
  const detail = formatError(error);
  return (
    <Center mih={300} p="md">
      <Stack align="center" gap="sm" maw={480}>
        <ExclamationTriangleIcon
          style={{ width: 40, height: 40 }}
          color="var(--mantine-color-orange-6)"
        />
        <Title order={4} ta="center">
          {title}
        </Title>
        {detail && (
          <Text c="dimmed" ta="center" size="sm">
            {detail}
          </Text>
        )}
        {onRetry && (
          <Button variant="default" onClick={onRetry}>
            Try again
          </Button>
        )}
      </Stack>
    </Center>
  );
};
