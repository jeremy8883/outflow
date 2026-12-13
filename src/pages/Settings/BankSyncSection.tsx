import {
  Anchor,
  Badge,
  Button,
  Code,
  Divider,
  Group,
  Loader,
  Paper,
  Stack,
  Text,
} from "@mantine/core";
import { useState } from "react";

import {
  useStartSync,
  useSyncLog,
  useSyncRuns,
  useSyncStatus,
  type SyncRunStatus,
} from "../../api/sync";
import { ErrorScreen } from "../../components/ErrorScreen";
import { LoadingScreen } from "../../components/LoadingScreen";
import { Modal } from "../../components/Modal";
import { formatRunTimestamp } from "../../utils/dateTime";

const STATUS_BADGE: Record<SyncRunStatus, { color: string; label: string }> = {
  running: { color: "blue", label: "Running" },
  ok: { color: "green", label: "OK" },
  failed: { color: "red", label: "Failed" },
};

/** Settings section for the bank-sync script: what's configured, a manual
 *  "Run now" trigger, and the recent runs with their logs. The script itself
 *  is supplied via server env vars — the app only runs and reports it. */
export const BankSyncSection = () => {
  const status = useSyncStatus();
  const configured = status.data?.configured ?? false;
  const runs = useSyncRuns(configured);
  const { startSync, isPending: startPending } = useStartSync();

  // The open modal tracks the run's TIMESTAMP, not its filename: the file is
  // renamed (-running → -ok/-failed) when the run finishes, and following the
  // list keeps the log query pointed at the current name across that rename.
  const [openTs, setOpenTs] = useState<string | null>(null);
  const openRun =
    (openTs !== null && runs.data?.find((r) => r.timestamp === openTs)) || null;
  const log = useSyncLog(openRun?.name ?? null, openRun?.status === "running");

  // Read-state guard (CLAUDE.md): isLoadingError (not isError) so a failed
  // *background* refetch keeps the cached panel on screen and toasts.
  if (status.isLoadingError) {
    return (
      <Paper withBorder p="md" radius="md">
        <ErrorScreen
          error={status.error}
          title="Couldn't load the bank-sync status"
          onRetry={() => void status.refetch()}
        />
      </Paper>
    );
  }
  if (status.isPending) {
    return (
      <Paper withBorder p="md" radius="md">
        <LoadingScreen />
      </Paper>
    );
  }

  return (
    <Paper withBorder p="md" radius="md">
      <Stack gap="sm">
        <Group justify="space-between" align="flex-start" wrap="nowrap">
          <div>
            <Text fw={600}>Bank sync</Text>
            <Text size="sm" c="dimmed">
              Outflow can run a script you supply to pull fresh transactions
              from your bank, on a daily schedule or on demand. Each run&rsquo;s
              output is kept below for 14 days.
            </Text>
          </div>
          {configured ? (
            <Badge color="green" variant="light" style={{ flexShrink: 0 }}>
              Configured
            </Badge>
          ) : (
            <Badge color="orange" variant="light" style={{ flexShrink: 0 }}>
              Not set up
            </Badge>
          )}
        </Group>

        {!configured ? (
          <Text size="sm" c="dimmed">
            To set it up, point the <Code>OUTFLOW_SYNC_SCRIPT</Code> environment
            variable at a script on the server (any credentials it needs can be
            passed as further environment variables — the script inherits the
            server&rsquo;s). Optionally set <Code>OUTFLOW_SYNC_SCHEDULE</Code>{" "}
            to a daily run time (24-hour <Code>HH:MM</Code>, server-local) or
            a cron expression (e.g. <Code>30 5 * * 1-5</Code>). Restart the
            server and this section will show the runs.
          </Text>
        ) : (
          <>
            <Text size="sm" c="dimmed">
              Script: <Code>{status.data.script}</Code>
            </Text>
            <Divider />
            <Group justify="space-between" align="center">
              <Group gap="xs" align="center">
                <Text size="sm" c="dimmed">
                  {!status.data.schedule ? (
                    "No schedule — manual runs only"
                  ) : /^\d{2}:\d{2}$/.test(status.data.schedule) ? (
                    `Runs daily at ${status.data.schedule}`
                  ) : (
                    <>
                      Runs on cron schedule <Code>{status.data.schedule}</Code>
                    </>
                  )}
                </Text>
                {status.data.running && (
                  <Badge color="blue" variant="light" size="sm">
                    Running…
                  </Badge>
                )}
              </Group>
              <Button
                size="xs"
                variant="light"
                onClick={() => void startSync()}
                disabled={status.data.running}
                loading={startPending}
              >
                Run now
              </Button>
            </Group>

            <Text fw={600} size="sm">
              Recent runs
            </Text>
            <SyncRunList query={runs} onOpen={setOpenTs} />
          </>
        )}
      </Stack>

      <Modal
        opened={openRun !== null}
        onClose={() => setOpenTs(null)}
        title={
          openRun ? `Sync run — ${formatRunTimestamp(openRun.timestamp)}` : ""
        }
      >
        {openRun && (
          // min-height keeps the modal a usable reading-pane size across all
          // log states (loading, error, short output) instead of collapsing
          // to a few lines — which is all you got on a phone.
          <Stack gap="sm" style={{ minHeight: "45vh" }}>
            <div>
              <Badge
                color={STATUS_BADGE[openRun.status].color}
                variant="light"
                size="sm"
              >
                {STATUS_BADGE[openRun.status].label}
              </Badge>
            </div>
            <SyncLogBody query={log} />
          </Stack>
        )}
      </Modal>
    </Paper>
  );
};

/** Run list, following the read-state rules (never "none" while loading or
 *  errored). Each row opens that run's log. */
const SyncRunList = ({
  query,
  onOpen,
}: {
  query: ReturnType<typeof useSyncRuns>;
  onOpen: (timestamp: string) => void;
}) => {
  if (query.isLoadingError) {
    return (
      <Text size="sm" c="red">
        Couldn&rsquo;t list sync runs.
      </Text>
    );
  }
  if (query.isPending) {
    return (
      <Group gap="xs">
        <Loader size="xs" />
        <Text size="sm" c="dimmed">
          Loading runs…
        </Text>
      </Group>
    );
  }
  if (query.data.length === 0) {
    return (
      <Text size="sm" c="dimmed">
        No sync runs yet.
      </Text>
    );
  }
  return (
    <Stack gap={4}>
      {query.data.map((run) => (
        <Group key={run.name} justify="space-between" wrap="nowrap">
          <Anchor
            component="button"
            type="button"
            size="sm"
            onClick={() => onOpen(run.timestamp)}
          >
            {formatRunTimestamp(run.timestamp)}
          </Anchor>
          <Badge
            color={STATUS_BADGE[run.status].color}
            variant="light"
            size="sm"
          >
            {STATUS_BADGE[run.status].label}
          </Badge>
        </Group>
      ))}
    </Stack>
  );
};

/** The log text inside the modal, with its own read-state guards (a running
 *  run's log refetches on a timer, so cached text stays up while it does). */
const SyncLogBody = ({ query }: { query: ReturnType<typeof useSyncLog> }) => {
  if (query.isLoadingError) {
    return (
      <Text size="sm" c="red">
        Couldn&rsquo;t load the log.
      </Text>
    );
  }
  if (query.isPending) {
    return (
      <Group gap="xs">
        <Loader size="xs" />
        <Text size="sm" c="dimmed">
          Loading log…
        </Text>
      </Group>
    );
  }
  return (
    <Code
      block
      style={{
        whiteSpace: "pre-wrap",
        minHeight: "45vh",
        maxHeight: "60vh",
        overflowY: "auto",
      }}
    >
      {query.data.length > 0 ? query.data : "(no output)"}
    </Code>
  );
};
