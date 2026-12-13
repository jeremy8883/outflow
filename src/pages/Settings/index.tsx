import {
  Anchor,
  Badge,
  Button,
  Group,
  Paper,
  PasswordInput,
  Select,
  Stack,
  Text,
  Title,
} from "@mantine/core";
import dayjs from "dayjs";
import { useState } from "react";

import {
  useDateFormat,
  useDefaultCurrency,
  useSetDateFormat,
  useSetDefaultCurrency,
} from "../../api/settings";
import {
  useClearAnthropicKey,
  useClearCoingeckoKey,
  useSecretsStatus,
  useSetAnthropicKey,
  useSetCoingeckoKey,
} from "../../api/secrets";
import { ErrorScreen } from "../../components/ErrorScreen";
import { LoadingScreen } from "../../components/LoadingScreen";
import { DATE_DISPLAY_FORMATS, formatDate } from "../../utils/dateTime";
import { FIAT_CURRENCIES } from "../../utils/money";
import {
  showErrorNotification,
  showSuccessNotification,
} from "../../utils/notifications";
import { BackupsSection } from "./BackupsSection";
import { BankSyncSection } from "./BankSyncSection";
import { UsersSection } from "./UsersSection";

export const SettingsPage = () => {
  const secrets = useSecretsStatus();
  const setKey = useSetAnthropicKey();
  const clearKey = useClearAnthropicKey();
  const dateFormat = useDateFormat();
  const setDateFormat = useSetDateFormat();
  const defaultCurrency = useDefaultCurrency();
  const setDefaultCurrency = useSetDefaultCurrency();
  const setGeckoKey = useSetCoingeckoKey();
  const clearGeckoKey = useClearCoingeckoKey();

  // Show each option alongside today's date rendered in it, so the difference
  // between day-first / month-first / ISO is obvious at a glance.
  const todayIso = dayjs().format("YYYY-MM-DD");
  const dateFormatOptions = DATE_DISPLAY_FORMATS.map((fmt) => ({
    value: fmt,
    label: `${fmt}  —  ${formatDate(todayIso, fmt)}`,
  }));

  const saveDateFormat = async (value: string | null) => {
    if (!value) return;
    try {
      await setDateFormat.mutateAsync(value);
      showSuccessNotification("Date format updated", "Settings");
    } catch (e) {
      showErrorNotification(String(e), "Couldn't save");
    }
  };

  const saveDefaultCurrency = async (value: string | null) => {
    if (!value) return;
    try {
      await setDefaultCurrency.mutateAsync(value);
      showSuccessNotification("Default currency updated", "Settings");
    } catch (e) {
      showErrorNotification(String(e), "Couldn't save");
    }
  };

  // The keys are write-only from the UI — we never read the values back (they
  // live in the secrets file, not the DB), so the inputs start blank.
  const [key, setKeyInput] = useState("");
  const [geckoKey, setGeckoKeyInput] = useState("");

  const saveKey = async () => {
    if (!key.trim()) {
      showErrorNotification("Enter an API key first.", "AI features");
      return;
    }
    try {
      await setKey.mutateAsync(key.trim());
      setKeyInput("");
      showSuccessNotification("Anthropic API key saved", "Settings");
    } catch (e) {
      showErrorNotification(String(e), "Couldn't save");
    }
  };

  const removeKey = async () => {
    try {
      await clearKey.mutateAsync();
      showSuccessNotification("Anthropic API key removed", "Settings");
    } catch (e) {
      showErrorNotification(String(e), "Couldn't remove key");
    }
  };

  const saveGeckoKey = async () => {
    if (!geckoKey.trim()) {
      showErrorNotification("Enter an API key first.", "Crypto exchange rates");
      return;
    }
    try {
      await setGeckoKey.mutateAsync(geckoKey.trim());
      setGeckoKeyInput("");
      showSuccessNotification("CoinGecko API key saved", "Settings");
    } catch (e) {
      showErrorNotification(String(e), "Couldn't save");
    }
  };

  const removeGeckoKey = async () => {
    try {
      await clearGeckoKey.mutateAsync();
      showSuccessNotification("CoinGecko API key removed", "Settings");
    } catch (e) {
      showErrorNotification(String(e), "Couldn't remove key");
    }
  };

  // Read-state guard (CLAUDE.md): never seed the inputs from a query that errored
  // or is still loading. isLoadingError (not isError) so a failed *background*
  // refetch keeps the cached form on screen and toasts instead of blowing the
  // whole page away (see main.tsx's QueryCache.onError).
  if (
    secrets.isLoadingError ||
    dateFormat.isLoadingError ||
    defaultCurrency.isLoadingError
  ) {
    return (
      <ErrorScreen
        error={secrets.error ?? dateFormat.error ?? defaultCurrency.error}
        title="Couldn't load settings"
        onRetry={() => {
          void secrets.refetch();
          void dateFormat.refetch();
          void defaultCurrency.refetch();
        }}
      />
    );
  }
  if (secrets.isPending || dateFormat.isPending || defaultCurrency.isPending) {
    return <LoadingScreen />;
  }

  const keySet = secrets.data.anthropic_set;
  const geckoKeySet = secrets.data.coingecko_set;

  return (
    <Stack maw={680}>
      <div>
        <Title order={3}>Settings</Title>
        <Text size="sm" c="dimmed">
          Configure optional integrations.
        </Text>
      </div>

      <Paper withBorder p="md" radius="md">
        <Stack gap="sm">
          <div>
            <Text fw={600}>Date display</Text>
            <Text size="sm" c="dimmed">
              How dates are shown throughout the app. Stored dates are unaffected
              — you can always type a date with either &ldquo;/&rdquo; or
              &ldquo;-&rdquo;.
            </Text>
          </div>
          <Select
            label="Date format"
            data={dateFormatOptions}
            value={dateFormat.data ?? null}
            onChange={(v) => void saveDateFormat(v)}
            allowDeselect={false}
            disabled={dateFormat.isPending || setDateFormat.isPending}
            w={280}
          />
        </Stack>
      </Paper>

      <Paper withBorder p="md" radius="md">
        <Stack gap="sm">
          <div>
            <Text fw={600}>Default currency</Text>
            <Text size="sm" c="dimmed">
              Pre-selected when creating an account, and the currency crypto
              holdings are valued in (the sidebar&rsquo;s Investments total).
            </Text>
          </div>
          <Select
            label="Currency"
            data={FIAT_CURRENCIES}
            value={defaultCurrency.data}
            onChange={(v) => void saveDefaultCurrency(v)}
            allowDeselect={false}
            searchable
            disabled={setDefaultCurrency.isPending}
            w={280}
          />
        </Stack>
      </Paper>

      <UsersSection />

      <BackupsSection />

      <BankSyncSection />

      <Paper withBorder p="md" radius="md">
        <Stack gap="sm">
          <Group justify="space-between" align="flex-start" wrap="nowrap">
            <div>
              <Text fw={600}>AI categorisation &amp; rules</Text>
              <Text size="sm" c="dimmed">
                Outflow uses the Anthropic API to suggest categories and
                categorisation rules. Create a key at{" "}
                <Anchor
                  href="https://console.anthropic.com/settings/keys"
                  target="_blank"
                  rel="noreferrer"
                >
                  console.anthropic.com
                </Anchor>
                . It's stored in a file beside the database, never in the DB — so
                it's never in a backup.
              </Text>
            </div>
            {keySet ? (
              <Badge color="green" variant="light" style={{ flexShrink: 0 }}>
                Configured
              </Badge>
            ) : (
              <Badge color="orange" variant="light" style={{ flexShrink: 0 }}>
                No key
              </Badge>
            )}
          </Group>

          <PasswordInput
            label="Anthropic API key"
            placeholder={keySet ? "•••••• (set) — type to replace" : "sk-ant-…"}
            value={key}
            onChange={(e) => setKeyInput(e.currentTarget.value)}
          />
          <Group justify="flex-end">
            {keySet && (
              <Button
                variant="subtle"
                color="red"
                onClick={() => void removeKey()}
                loading={clearKey.isPending}
              >
                Remove key
              </Button>
            )}
            <Button onClick={() => void saveKey()} loading={setKey.isPending}>
              Save
            </Button>
          </Group>
        </Stack>
      </Paper>

      <Paper withBorder p="md" radius="md">
        <Stack gap="sm">
          <Group justify="space-between" align="flex-start" wrap="nowrap">
            <div>
              <Text fw={600}>Crypto exchange rates</Text>
              <Text size="sm" c="dimmed">
                Crypto accounts are valued via CoinGecko. A key is optional —
                without one the free public limits apply, which is usually
                plenty. A free demo key from{" "}
                <Anchor
                  href="https://www.coingecko.com/en/api/pricing"
                  target="_blank"
                  rel="noreferrer"
                >
                  coingecko.com
                </Anchor>{" "}
                raises them. Stored in the same file as the Anthropic key,
                never in the DB.
              </Text>
            </div>
            {geckoKeySet ? (
              <Badge color="green" variant="light" style={{ flexShrink: 0 }}>
                Configured
              </Badge>
            ) : (
              <Badge color="gray" variant="light" style={{ flexShrink: 0 }}>
                No key (optional)
              </Badge>
            )}
          </Group>

          <PasswordInput
            label="CoinGecko API key"
            placeholder={
              geckoKeySet ? "•••••• (set) — type to replace" : "CG-…"
            }
            value={geckoKey}
            onChange={(e) => setGeckoKeyInput(e.currentTarget.value)}
          />
          <Group justify="flex-end">
            {geckoKeySet && (
              <Button
                variant="subtle"
                color="red"
                onClick={() => void removeGeckoKey()}
                loading={clearGeckoKey.isPending}
              >
                Remove key
              </Button>
            )}
            <Button
              onClick={() => void saveGeckoKey()}
              loading={setGeckoKey.isPending}
            >
              Save
            </Button>
          </Group>
        </Stack>
      </Paper>
    </Stack>
  );
};
