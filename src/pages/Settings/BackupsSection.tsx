import {
  Anchor,
  Badge,
  Button,
  Code,
  Collapse,
  Divider,
  FileButton,
  Group,
  List,
  Loader,
  Modal,
  Paper,
  PasswordInput,
  Stack,
  Text,
  TextInput,
} from "@mantine/core";
import { useDisclosure } from "@mantine/hooks";
import { useState } from "react";

import {
  useBackupStatus,
  useDropboxBackupNow,
  useDropboxBackups,
  useRestoreDropboxBackup,
  useRestoreFromUpload,
} from "../../api/backup";
import {
  useClearDropbox,
  useSecretsStatus,
  useSetDropbox,
} from "../../api/secrets";
import { ErrorScreen } from "../../components/ErrorScreen";
import { LoadingScreen } from "../../components/LoadingScreen";
import { formatInstant } from "../../utils/dateTime";
import {
  showErrorNotification,
  showSuccessNotification,
} from "../../utils/notifications";

/** A pending restore the user must confirm (destructive). */
type PendingRestore = { label: string; run: () => Promise<void> };

const fileToBase64 = (file: File): Promise<string> =>
  new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const result = reader.result as string;
      const comma = result.indexOf(",");
      resolve(comma >= 0 ? result.slice(comma + 1) : result);
    };
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(file);
  });

export const BackupsSection = () => {
  const secrets = useSecretsStatus();
  const status = useBackupStatus();
  const setDropbox = useSetDropbox();
  const clearDropbox = useClearDropbox();
  const backupNow = useDropboxBackupNow();
  const dropboxBackups = useDropboxBackups();
  const restoreDropbox = useRestoreDropboxBackup();
  const restoreUpload = useRestoreFromUpload();

  const [appKey, setAppKey] = useState("");
  const [appSecret, setAppSecret] = useState("");
  const [refreshToken, setRefreshToken] = useState("");
  const [pending, setPending] = useState<PendingRestore | null>(null);

  const configured = secrets.data?.dropbox_configured ?? false;

  const saveDropbox = async () => {
    if (!appKey.trim() || !appSecret.trim() || !refreshToken.trim()) {
      showErrorNotification(
        "App key, app secret and refresh token are all required.",
        "Dropbox",
      );
      return;
    }
    try {
      await setDropbox.mutateAsync({
        appKey: appKey.trim(),
        appSecret: appSecret.trim(),
        refreshToken: refreshToken.trim(),
        // Folder isn't exposed in the UI — the backend defaults to
        // /outflow-backups inside the app's sandbox. (Overridable via the
        // add-on's dropbox_folder option for multi-instance setups.)
        folder: null,
      });
      setAppKey("");
      setAppSecret("");
      setRefreshToken("");
      showSuccessNotification("Dropbox backups configured", "Backups");
    } catch (e) {
      showErrorNotification(String(e), "Couldn't save Dropbox credentials");
    }
  };

  const removeDropbox = async () => {
    try {
      await clearDropbox.mutateAsync();
      showSuccessNotification("Dropbox backups turned off", "Backups");
    } catch (e) {
      showErrorNotification(String(e), "Couldn't clear Dropbox credentials");
    }
  };

  const runBackupNow = async () => {
    try {
      const name = await backupNow.mutateAsync();
      showSuccessNotification(
        name ? `Backed up: ${name}` : "Already up to date — nothing to back up",
        "Backups",
      );
    } catch (e) {
      showErrorNotification(String(e), "Backup failed");
    }
  };

  const pickUpload = async (file: File | null) => {
    if (!file) return;
    try {
      const dataB64 = await fileToBase64(file);
      setPending({
        label: `the uploaded file “${file.name}”`,
        run: async () => {
          await restoreUpload.mutateAsync(dataB64);
        },
      });
    } catch (e) {
      showErrorNotification(String(e), "Couldn't read the file");
    }
  };

  const confirmRestore = async () => {
    if (!pending) return;
    const target = pending;
    setPending(null);
    try {
      await target.run();
      showSuccessNotification("Data restored from backup", "Backups");
    } catch (e) {
      showErrorNotification(String(e), "Restore failed");
    }
  };

  // Read-state guard (CLAUDE.md): don't render off an errored/loading status.
  // isLoadingError (not isError) so a failed *background* refetch keeps the
  // cached panel on screen and toasts instead of replacing it wholesale.
  if (secrets.isLoadingError || status.isLoadingError) {
    return (
      <Paper withBorder p="md" radius="md">
        <ErrorScreen
          error={secrets.error ?? status.error}
          title="Couldn't load backup settings"
          onRetry={() => {
            void secrets.refetch();
            void status.refetch();
          }}
        />
      </Paper>
    );
  }
  if (secrets.isPending || status.isPending) {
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
            <Text fw={600}>Backups (Dropbox)</Text>
            <Text size="sm" c="dimmed">
              Outflow uploads a snapshot to Dropbox automatically — every 5
              minutes when something changes, and on shutdown. Use an{" "}
              <b>App folder</b> app for least-privilege access — Outflow is then
              sandboxed to its own <Code>/Apps</Code> folder.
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

        <DropboxSetupGuide />

        <TextInput
          label="Dropbox app key"
          placeholder={configured ? "•••••• (set) — type to replace" : ""}
          value={appKey}
          onChange={(e) => setAppKey(e.currentTarget.value)}
        />
        <PasswordInput
          label="Dropbox app secret"
          placeholder={configured ? "•••••• (set) — type to replace" : ""}
          value={appSecret}
          onChange={(e) => setAppSecret(e.currentTarget.value)}
        />
        <PasswordInput
          label="Dropbox refresh token"
          placeholder={configured ? "•••••• (set) — type to replace" : ""}
          value={refreshToken}
          onChange={(e) => setRefreshToken(e.currentTarget.value)}
        />
        <Group justify="flex-end">
          {configured && (
            <Button
              variant="subtle"
              color="red"
              onClick={() => void removeDropbox()}
              loading={clearDropbox.isPending}
            >
              Turn off
            </Button>
          )}
          <Button onClick={() => void saveDropbox()} loading={setDropbox.isPending}>
            Save credentials
          </Button>
        </Group>

        {configured && (
          <>
            <Divider />
            <Group justify="space-between" align="center">
              <Group gap="xs" align="center">
                <Text size="sm" c="dimmed">
                  {status.data?.last_at
                    ? `Last backup: ${formatInstant(status.data.last_at, "D MMM YYYY, h:mm A")}`
                    : "No backups yet"}
                </Text>
                {status.data?.changed ? (
                  <Badge color="orange" variant="light" size="sm">
                    Changes since last backup
                  </Badge>
                ) : (
                  <Badge color="green" variant="light" size="sm">
                    Up to date
                  </Badge>
                )}
              </Group>
              <Button
                size="xs"
                variant="light"
                onClick={() => void runBackupNow()}
                loading={backupNow.isPending}
              >
                Back up now
              </Button>
            </Group>

            <div>
              <Text fw={600} size="sm">
                Restore
              </Text>
              <Text size="xs" c="dimmed">
                Restoring replaces all current data with the snapshot. Settings
                are kept; anything since that snapshot is lost.
              </Text>
            </div>
            <DropboxBackupList
              query={dropboxBackups}
              onRestore={(name) =>
                setPending({
                  label: `the Dropbox backup “${name}”`,
                  run: async () => {
                    await restoreDropbox.mutateAsync(name);
                  },
                })
              }
            />
          </>
        )}

        <Divider />
        <Group justify="space-between" align="center">
          <Text size="sm" c="dimmed">
            Or restore a backup file from your device.
          </Text>
          <FileButton onChange={(f) => void pickUpload(f)} accept=".db">
            {(props) => (
              <Button {...props} size="xs" variant="default">
                Restore from file…
              </Button>
            )}
          </FileButton>
        </Group>
      </Stack>

      <Modal
        opened={pending !== null}
        onClose={() => setPending(null)}
        title="Restore from backup?"
        centered
      >
        <Stack>
          <Text size="sm">
            This replaces <b>all current data</b> with {pending?.label}. Your
            current data is not backed up first, so anything since that snapshot
            will be lost. Your settings are kept.
          </Text>
          <Group justify="flex-end">
            <Button variant="default" onClick={() => setPending(null)}>
              Cancel
            </Button>
            <Button
              color="red"
              onClick={() => void confirmRestore()}
              loading={restoreDropbox.isPending || restoreUpload.isPending}
            >
              Restore
            </Button>
          </Group>
        </Stack>
      </Modal>
    </Paper>
  );
};

/** One-time Dropbox app setup: the App-folder least-privilege path, the three
 *  scopes we actually use, and the curl dance to mint a refresh token. Collapsed
 *  by default so it doesn't crowd the form once you're configured. */
const DropboxSetupGuide = () => {
  const [open, { toggle }] = useDisclosure(false);
  return (
    <div>
      <Anchor component="button" type="button" size="sm" onClick={toggle}>
        {open ? "Hide setup instructions" : "How do I get these? (setup guide)"}
      </Anchor>
      <Collapse expanded={open}>
        <Stack gap="xs" mt="xs">
          <List size="sm" spacing="xs" type="ordered">
            <List.Item>
              Create an app in the{" "}
              <Anchor
                href="https://www.dropbox.com/developers/apps"
                target="_blank"
                rel="noreferrer"
              >
                Dropbox App Console
              </Anchor>
              : choose <b>Scoped access</b>, then <b>App folder</b> access.
              App-folder access sandboxes Outflow to a single{" "}
              <Code>/Apps/&lt;YourApp&gt;/</Code> folder — it can never see the
              rest of your Dropbox. Backups land there automatically; there’s
              nothing else to configure.
            </List.Item>
            <List.Item>
              On the app’s <b>Permissions</b> tab, enable exactly these three
              scopes and nothing else, then click <b>Submit</b>:{" "}
              <Code>files.content.write</Code>, <Code>files.content.read</Code>,{" "}
              <Code>files.metadata.read</Code>.
            </List.Item>
            <List.Item>
              On the <b>Settings</b> tab, copy the <b>App key</b> and{" "}
              <b>App secret</b> into the fields below.
            </List.Item>
            <List.Item>
              Get a long-lived <b>refresh token</b> (once, from any terminal).
              First open this URL, authorize, and copy the code it shows —
              replace <Code>APP_KEY</Code>:
              <Code block mt={4}>
                {"https://www.dropbox.com/oauth2/authorize?client_id=APP_KEY" +
                  "&token_access_type=offline&response_type=code"}
              </Code>
              Then exchange that code for the refresh token — replace{" "}
              <Code>PASTE_CODE</Code> and <Code>APP_KEY:APP_SECRET</Code>:
              <Code block mt={4}>
                {"curl https://api.dropbox.com/oauth2/token \\\n" +
                  "  -d code=PASTE_CODE -d grant_type=authorization_code \\\n" +
                  "  -u APP_KEY:APP_SECRET"}
              </Code>
              Copy <Code>refresh_token</Code> from the JSON into the field below.
            </List.Item>
          </List>
        </Stack>
      </Collapse>
    </div>
  );
};

/** Dropbox snapshot list, following the read-state rules (never "none" while
 *  loading or errored). */
const DropboxBackupList = ({
  query,
  onRestore,
}: {
  query: ReturnType<typeof useDropboxBackups>;
  onRestore: (name: string) => void;
}) => {
  // isLoadingError (not isError): a failed *background* refetch keeps the last
  // list on screen (+ a toast) rather than swapping it for this error line.
  if (query.isLoadingError) {
    return (
      <Text size="sm" c="red">
        Couldn't list Dropbox backups.
      </Text>
    );
  }
  if (query.isPending) {
    return (
      <Group gap="xs">
        <Loader size="xs" />
        <Text size="sm" c="dimmed">
          Loading backups…
        </Text>
      </Group>
    );
  }
  if (query.data.length === 0) {
    return (
      <Text size="sm" c="dimmed">
        No backups in Dropbox yet.
      </Text>
    );
  }
  return (
    <Stack gap={4}>
      {query.data.map((name) => (
        <Group key={name} justify="space-between" wrap="nowrap">
          <Code>{name}</Code>
          <Button size="xs" variant="default" onClick={() => onRestore(name)}>
            Restore
          </Button>
        </Group>
      ))}
    </Stack>
  );
};
