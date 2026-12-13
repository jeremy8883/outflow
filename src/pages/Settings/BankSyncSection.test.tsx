import { MantineProvider } from "@mantine/core";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { invoke } from "../../api/bridge";
import type { SyncRun, SyncStatus } from "../../api/sync";
import { BankSyncSection } from "./BankSyncSection";

vi.mock("../../api/bridge", async (orig) => ({
  ...(await orig()),
  invoke: vi.fn(),
}));

const invokeMock = vi.mocked(invoke);

const CONFIGURED: SyncStatus = {
  configured: true,
  script: "/config/bank-sync/sync.sh",
  schedule: "05:30",
  running: false,
};

const RUNS: SyncRun[] = [
  {
    name: "sync-20260719-093015-ok.log",
    timestamp: "20260719-093015",
    status: "ok",
  },
  {
    name: "sync-20260718-053000-failed.log",
    timestamp: "20260718-053000",
    status: "failed",
  },
];

const mockApi = (status: SyncStatus, runs: SyncRun[] = RUNS, log = "") => {
  invokeMock.mockImplementation((command) => {
    switch (command) {
      case "sync_status":
        return Promise.resolve(status);
      case "list_sync_runs":
        return Promise.resolve(runs);
      case "get_sync_log":
        return Promise.resolve(log);
      default:
        return Promise.reject(new Error(`unexpected command ${command}`));
    }
  });
};

const renderSection = () => {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  const wrapper = ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={client}>
      <MantineProvider>{children}</MantineProvider>
    </QueryClientProvider>
  );
  return render(<BankSyncSection />, { wrapper });
};

beforeEach(() => {
  invokeMock.mockReset();
});

describe("BankSyncSection", () => {
  it("explains the env-var setup when unconfigured, without naming the host platform", async () => {
    mockApi({ configured: false, script: null, schedule: null, running: false });
    const { container, findByText } = renderSection();
    await findByText("Not set up");
    const text = container.textContent ?? "";
    expect(text).toContain("OUTFLOW_SYNC_SCRIPT");
    expect(text).toContain("OUTFLOW_SYNC_SCHEDULE");
    // The setup copy is deliberately platform-neutral.
    expect(text).not.toContain("Home Assistant");
    // The runs query stays off while unconfigured.
    expect(invokeMock).not.toHaveBeenCalledWith("list_sync_runs", undefined);
  });

  it("lists runs newest first with formatted timestamps and status badges", async () => {
    mockApi(CONFIGURED);
    const { findByText, getByText } = renderSection();
    await findByText("19 Jul 2026, 9:30 AM");
    expect(getByText("18 Jul 2026, 5:30 AM")).toBeTruthy();
    expect(getByText("OK")).toBeTruthy();
    expect(getByText("Failed")).toBeTruthy();
    expect(getByText("Runs daily at 05:30")).toBeTruthy();
    const runNow = getByText("Run now").closest("button");
    expect(runNow?.disabled).toBe(false);
  });

  it("shows a cron schedule verbatim", async () => {
    mockApi({ ...CONFIGURED, schedule: "30 5 * * 1-5" }, []);
    const { findByText, getByText } = renderSection();
    await findByText("30 5 * * 1-5");
    expect(getByText(/Runs on cron schedule/)).toBeTruthy();
  });

  it("disables Run now while a sync is running", async () => {
    mockApi({ ...CONFIGURED, running: true }, [
      {
        name: "sync-20260719-093015-running.log",
        timestamp: "20260719-093015",
        status: "running",
      },
    ]);
    const { findByText, getByText } = renderSection();
    await findByText("Running…");
    const runNow = getByText("Run now").closest("button");
    expect(runNow?.disabled).toBe(true);
  });

  it("opens a run's log in a modal", async () => {
    mockApi(CONFIGURED, RUNS, "line one\nsync: finished ok in 3s");
    const { findByText } = renderSection();
    const row = await findByText("19 Jul 2026, 9:30 AM");
    fireEvent.click(row);
    await waitFor(() =>
      expect(invokeMock).toHaveBeenCalledWith("get_sync_log", {
        name: "sync-20260719-093015-ok.log",
      }),
    );
    await findByText(/sync: finished ok in 3s/);
  });
});
