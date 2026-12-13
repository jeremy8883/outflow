import { ActionIcon, AppShell, Button, Group, Menu, Title } from "@mantine/core";
import { useMediaQuery } from "@mantine/hooks";
import {
  ArrowPathIcon,
  ArrowRightStartOnRectangleIcon,
  ArrowUturnLeftIcon,
  ArrowUturnRightIcon,
  Cog6ToothIcon,
  DevicePhoneMobileIcon,
  EllipsisVerticalIcon,
} from "@heroicons/react/24/outline";
import { useEffect } from "react";
import { NavLink, Outlet, useLocation } from "react-router";

import logo from "../assets/logo.png";
import { GlobalDropZone } from "../components/GlobalDropZone";
import { ImportProvider } from "../components/ImportProvider";
import { signOutAndReload } from "../api/users";
import { useStartSync, useSyncStatus } from "../api/sync";
import {
  hasNativeAppSettings,
  openNativeAppSettings,
} from "../utils/native";
import { showErrorNotification } from "../utils/notifications";
import {
  useRedo,
  useUndo,
  useUndoRedoKeyboardShortcuts,
  useUndoStatus,
} from "../api/undoRedo";
import { friendlyCommandLabel } from "../utils/commandLabels";

const NAV_ITEMS = [
  { to: "/transactions", label: "Transactions" },
  { to: "/categories", label: "Categories" },
  { to: "/rules", label: "Rules" },
  { to: "/reports", label: "Reports" },
  { to: "/settings", label: "Settings" },
] as const;

// Per-section query string, remembered across in-app navigation (resets on a
// full reload). Lets the nav return you to a section with the filters you last
// left it on — e.g. Transactions keeps its selected account, Reports its date
// range — instead of dropping every query param. Module-level on purpose: it
// must outlive each page's mount.
const lastSearchBySection: Record<string, string> = {};

const sectionOf = (pathname: string): string => `/${pathname.split("/")[1] ?? ""}`;

export const AppLayout = () => {
  const { data: undoStatus } = useUndoStatus();
  const undo = useUndo();
  const redo = useRedo();
  useUndoRedoKeyboardShortcuts();

  // Overflow-menu shortcut for the manual bank sync — the full history/log UI
  // stays in Settings, this just saves the trip there for the frequent case.
  // Hidden entirely when no sync script is configured on the server.
  const { data: syncStatus } = useSyncStatus();
  const { startSync } = useStartSync();

  const { pathname, search } = useLocation();

  // Below 768px the "Outflow" wordmark is dropped and spacing tightens so the
  // tabs fit. `getInitialValueInEffect: false` reads the match on first paint
  // (client-only SPA) to avoid a flash.
  const isMobile = useMediaQuery("(max-width: 767px)", false, {
    getInitialValueInEffect: false,
  });
  // Below 480px paddings and gaps compress further — four tabs plus the
  // overflow menu must fit a narrow phone (~360px viewport). Button height is
  // kept (touch target); only horizontal space shrinks.
  const isNarrow = useMediaQuery("(max-width: 479px)", false, {
    getInitialValueInEffect: false,
  });
  // Settings always lives in the overflow menu (it's the least-used), never in
  // the top bar.
  const barItems = NAV_ITEMS.filter((item) => item.to !== "/settings");
  // Reattach a section's remembered query so its filters survive a round-trip
  // through other nav items.
  const withRememberedSearch = (to: string) =>
    to + (lastSearchBySection[to] ?? "");

  // Record where we are so navigating back here later restores the query.
  useEffect(() => {
    lastSearchBySection[sectionOf(pathname)] = search;
  }, [pathname, search]);

  return (
    <ImportProvider>
      <AppShell header={{ height: 56 }} padding={isMobile ? "xs" : "md"}>
        <AppShell.Header>
          <Group
            h="100%"
            px={isNarrow ? 6 : isMobile ? "xs" : "md"}
            justify="space-between"
            wrap="nowrap"
          >
            {/* minWidth 0 lets this side yield to the pinned menu icon;
                anything that still doesn't fit scrolls horizontally instead
                of crushing its siblings. */}
            <Group
              gap={isMobile ? "xs" : "lg"}
              wrap="nowrap"
              style={{ minWidth: 0, overflowX: "auto", scrollbarWidth: "none" }}
            >
              {!isMobile && (
                <Group gap="xs" wrap="nowrap">
                  <img
                    src={logo}
                    alt=""
                    width={28}
                    height={28}
                    style={{ borderRadius: 6, display: "block" }}
                  />
                  <Title order={4}>Outflow</Title>
                </Group>
              )}
              <Group gap={isNarrow ? 2 : "xs"} wrap="nowrap">
                {barItems.map((item) => (
                  <Button
                    key={item.to}
                    component={NavLink}
                    to={withRememberedSearch(item.to)}
                    size="xs"
                    px={isNarrow ? 7 : undefined}
                    variant={pathname.startsWith(item.to) ? "light" : "subtle"}
                  >
                    {item.label}
                  </Button>
                ))}
              </Group>
            </Group>
            <Menu position="bottom-end" withinPortal>
              <Menu.Target>
                {/* flexShrink 0: the menu must never be the thing that gives
                    way when the tab row runs out of room. */}
                <ActionIcon
                  variant="default"
                  size="lg"
                  aria-label="Menu"
                  style={{ flexShrink: 0 }}
                >
                  <EllipsisVerticalIcon style={{ width: 18, height: 18 }} />
                </ActionIcon>
              </Menu.Target>
              <Menu.Dropdown>
                <Menu.Label>Edit history</Menu.Label>
                <Menu.Item
                  leftSection={
                    <ArrowUturnLeftIcon style={{ width: 16, height: 16 }} />
                  }
                  disabled={!undoStatus?.can_undo}
                  onClick={() => undo.mutate()}
                >
                  {undoStatus?.undo_label
                    ? `Undo: ${friendlyCommandLabel(undoStatus.undo_label)}`
                    : "Nothing to undo"}
                </Menu.Item>
                <Menu.Item
                  leftSection={
                    <ArrowUturnRightIcon style={{ width: 16, height: 16 }} />
                  }
                  disabled={!undoStatus?.can_redo}
                  onClick={() => redo.mutate()}
                >
                  {undoStatus?.redo_label
                    ? `Redo: ${friendlyCommandLabel(undoStatus.redo_label)}`
                    : "Nothing to redo"}
                </Menu.Item>
                {/* Settings lives here rather than in the top bar. */}
                <Menu.Divider />
                {syncStatus?.configured && (
                  <Menu.Item
                    leftSection={
                      <ArrowPathIcon style={{ width: 16, height: 16 }} />
                    }
                    disabled={syncStatus.running}
                    onClick={() => void startSync()}
                  >
                    {syncStatus.running ? "Bank sync running…" : "Run bank sync"}
                  </Menu.Item>
                )}
                <Menu.Item
                  component={NavLink}
                  to={withRememberedSearch("/settings")}
                  leftSection={
                    <Cog6ToothIcon style={{ width: 16, height: 16 }} />
                  }
                >
                  Settings
                </Menu.Item>
                {/* Only inside the Android shell: opens the NATIVE settings
                    screen (server URL, Google Wallet capture opt-in). */}
                {hasNativeAppSettings() && (
                  <Menu.Item
                    leftSection={
                      <DevicePhoneMobileIcon style={{ width: 16, height: 16 }} />
                    }
                    onClick={openNativeAppSettings}
                  >
                    App settings
                  </Menu.Item>
                )}
                <Menu.Item
                  leftSection={
                    <ArrowRightStartOnRectangleIcon
                      style={{ width: 16, height: 16 }}
                    />
                  }
                  onClick={() =>
                    void signOutAndReload().catch((e) =>
                      showErrorNotification(String(e), "Couldn't log out"),
                    )
                  }
                >
                  Log out
                </Menu.Item>
              </Menu.Dropdown>
            </Menu>
          </Group>
        </AppShell.Header>

        <AppShell.Main>
          <Outlet />
        </AppShell.Main>
      </AppShell>
      <GlobalDropZone />
    </ImportProvider>
  );
};
