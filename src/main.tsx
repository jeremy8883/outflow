import React from "react";
import ReactDOM from "react-dom/client";
import { MantineProvider } from "@mantine/core";
import { Notifications } from "@mantine/notifications";
import {
  QueryCache,
  QueryClient,
  QueryClientProvider,
} from "@tanstack/react-query";

import App from "./App";
import { AuthGate } from "./components/AuthGate";
import { GlobalFetchingBar } from "./components/GlobalFetchingBar";
import { SettingsProvider } from "./contexts/SettingsProvider";
import { formatError } from "./utils/formatError";
import { showErrorNotification } from "./utils/notifications";

import "@mantine/core/styles.css";
import "@mantine/dates/styles.css";
import "@mantine/notifications/styles.css";
// Last so it can reference Mantine's --mantine-color-body custom property.
import "./index.css";

const queryClient = new QueryClient({
  // A query erroring while it *already has cached data* means a background
  // refetch failed — the stale data is still on screen, so we keep it and just
  // toast. A cold-load failure (no cached data) is left for the page to render
  // as a full <ErrorScreen>, so it's deliberately skipped here to avoid a
  // duplicate toast. Per-query wording comes from `meta.errorMessage`.
  queryCache: new QueryCache({
    onError: (error, query) => {
      if (query.state.data === undefined) return;
      const title =
        (query.meta?.errorMessage as string | undefined) ??
        "Couldn't refresh — showing the last loaded data";
      // Dedupe by title: a single outage invalidates everything, so several
      // queries of the same kind can fail at once — collapse them into one toast.
      showErrorNotification(formatError(error), title, `refetch:${title}`);
    },
  }),
  defaultOptions: {
    queries: {
      // Desktop app, single user, sqlite reads are cheap — but every mutation
      // routes through apply_in_tx and invalidates everything, so background
      // refetches buy us nothing.
      refetchOnWindowFocus: false,
      staleTime: Infinity,
      retry: false,
    },
    mutations: { retry: false },
  },
});

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <QueryClientProvider client={queryClient}>
      <MantineProvider defaultColorScheme="auto">
        <Notifications position="bottom-right" />
        <GlobalFetchingBar />
        <AuthGate>
          <SettingsProvider>
            <App />
          </SettingsProvider>
        </AuthGate>
      </MantineProvider>
    </QueryClientProvider>
  </React.StrictMode>,
);
