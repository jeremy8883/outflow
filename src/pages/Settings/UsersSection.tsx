import {
  Badge,
  Button,
  Collapse,
  Divider,
  Group,
  Loader,
  Paper,
  PasswordInput,
  Stack,
  Text,
  TextInput,
} from "@mantine/core";
import { useDisclosure } from "@mantine/hooks";
import { useState } from "react";

import {
  signOutAndReload,
  useAuthStatus,
  useChangePassword,
  useCreateUser,
  useDeleteUser,
  useResetPassword,
  useUsers,
  type User,
} from "../../api/users";
import { ConfirmDeleteModal } from "../../components/ConfirmDeleteModal";
import { Modal } from "../../components/Modal";
import {
  showErrorNotification,
  showSuccessNotification,
} from "../../utils/notifications";

/** User accounts: everyone shares the one household ledger; accounts exist so
 *  logins are individual and transactions can be attributed to a person. */
export const UsersSection = () => {
  const users = useUsers();
  const auth = useAuthStatus();
  const createUser = useCreateUser();
  const deleteUser = useDeleteUser();
  const changePassword = useChangePassword();
  const resetPassword = useResetPassword();

  const [addOpen, addHandlers] = useDisclosure(false);
  const [pwOpen, pwHandlers] = useDisclosure(false);
  const [username, setUsername] = useState("");
  const [displayName, setDisplayName] = useState("");
  const [password, setPassword] = useState("");
  const [currentPw, setCurrentPw] = useState("");
  const [newPw, setNewPw] = useState("");
  const [toDelete, setToDelete] = useState<User | null>(null);
  // Target of the household "Reset password" flow (other members only —
  // your own goes through "Change my password", which asks for the current).
  const [toReset, setToReset] = useState<User | null>(null);
  const [resetPw, setResetPw] = useState("");
  const [signingOut, setSigningOut] = useState(false);

  const me = auth.data?.user ?? null;

  const submitCreate = async () => {
    try {
      const created = await createUser.mutateAsync({
        username: username.trim(),
        displayName: displayName.trim() || undefined,
        password,
      });
      setUsername("");
      setDisplayName("");
      setPassword("");
      addHandlers.close();
      showSuccessNotification(`User "${created.username}" added`, "Users");
    } catch (e) {
      showErrorNotification(String(e), "Couldn't add user");
    }
  };

  const submitChangePassword = async () => {
    try {
      await changePassword.mutateAsync({
        currentPassword: currentPw,
        newPassword: newPw,
      });
      setCurrentPw("");
      setNewPw("");
      pwHandlers.close();
      showSuccessNotification("Password changed", "Users");
    } catch (e) {
      showErrorNotification(String(e), "Couldn't change password");
    }
  };

  const submitReset = async () => {
    if (!toReset) return;
    try {
      await resetPassword.mutateAsync({
        userId: toReset.id,
        newPassword: resetPw,
      });
      showSuccessNotification(
        `Password reset for "${toReset.display_name}" — their devices were signed out.`,
        "Users",
      );
      setToReset(null);
      setResetPw("");
    } catch (e) {
      showErrorNotification(String(e), "Couldn't reset password");
    }
  };

  const signOut = async () => {
    setSigningOut(true);
    try {
      // Revokes the session, clears the widget's token copy (Android), and
      // reloads onto the login gate.
      await signOutAndReload();
    } catch (e) {
      setSigningOut(false);
      showErrorNotification(String(e), "Couldn't sign out");
    }
  };

  return (
    <Paper withBorder p="md" radius="md">
      <Stack gap="sm">
        <Group justify="space-between" align="flex-start" wrap="nowrap">
          <div>
            <Text fw={600}>Users</Text>
            <Text size="sm" c="dimmed">
              Everyone shares this ledger; separate logins let transactions be
              attributed to who made them.
            </Text>
          </div>
          <Button
            variant="default"
            size="xs"
            onClick={() => void signOut()}
            loading={signingOut}
          >
            Sign out
          </Button>
        </Group>

        {users.isLoadingError ? (
          <Group gap="xs">
            <Text size="sm" c="red">
              Couldn&rsquo;t load users: {String(users.error)}
            </Text>
            <Button size="compact-xs" variant="light" onClick={() => void users.refetch()}>
              Try again
            </Button>
          </Group>
        ) : users.isPending ? (
          <Loader size="sm" />
        ) : (
          <Stack gap={4}>
            {users.data.map((u) => (
              <Group key={u.id} justify="space-between" wrap="nowrap">
                <Group gap="xs" wrap="nowrap">
                  <Text size="sm" fw={500}>
                    {u.display_name}
                  </Text>
                  <Text size="sm" c="dimmed">
                    @{u.username}
                  </Text>
                  {me?.id === u.id && (
                    <Badge size="xs" variant="light">
                      you
                    </Badge>
                  )}
                </Group>
                <Group gap={4} wrap="nowrap">
                  {me?.id !== u.id && (
                    <Button
                      size="compact-xs"
                      variant="subtle"
                      onClick={() => {
                        setResetPw("");
                        setToReset(u);
                      }}
                    >
                      Reset password
                    </Button>
                  )}
                  <Button
                    size="compact-xs"
                    variant="subtle"
                    color="red"
                    // The backend refuses to delete the last user; hide the
                    // trivially-wrong self-serve footgun here too.
                    disabled={users.data.length <= 1}
                    onClick={() => setToDelete(u)}
                  >
                    Delete
                  </Button>
                </Group>
              </Group>
            ))}
          </Stack>
        )}

        <Group gap="xs">
          <Button variant="light" size="xs" onClick={addHandlers.toggle}>
            Add user
          </Button>
          <Button variant="subtle" size="xs" onClick={pwHandlers.toggle}>
            Change my password
          </Button>
        </Group>

        <Collapse expanded={addOpen}>
          <form
            onSubmit={(e) => {
              e.preventDefault();
              void submitCreate();
            }}
          >
            <Stack gap="xs">
              <Divider />
              <TextInput
                label="Username"
                value={username}
                onChange={(e) => setUsername(e.currentTarget.value)}
                w={280}
              />
              <TextInput
                label="Display name"
                description="Shown on transactions — defaults to the username."
                value={displayName}
                onChange={(e) => setDisplayName(e.currentTarget.value)}
                w={280}
              />
              <PasswordInput
                label="Password"
                description="At least 8 characters. They can change it after signing in."
                value={password}
                onChange={(e) => setPassword(e.currentTarget.value)}
                autoComplete="new-password"
                w={280}
              />
              <Group>
                <Button
                  type="submit"
                  size="xs"
                  loading={createUser.isPending}
                  disabled={!username.trim() || password.length < 8}
                >
                  Create user
                </Button>
              </Group>
            </Stack>
          </form>
        </Collapse>

        <Collapse expanded={pwOpen}>
          <form
            onSubmit={(e) => {
              e.preventDefault();
              void submitChangePassword();
            }}
          >
            <Stack gap="xs">
              <Divider />
              <PasswordInput
                label="Current password"
                value={currentPw}
                onChange={(e) => setCurrentPw(e.currentTarget.value)}
                autoComplete="current-password"
                w={280}
              />
              <PasswordInput
                label="New password"
                description="At least 8 characters."
                value={newPw}
                onChange={(e) => setNewPw(e.currentTarget.value)}
                autoComplete="new-password"
                w={280}
              />
              <Group>
                <Button
                  type="submit"
                  size="xs"
                  loading={changePassword.isPending}
                  disabled={!currentPw || newPw.length < 8}
                >
                  Change password
                </Button>
              </Group>
            </Stack>
          </form>
        </Collapse>

        <Modal
          opened={toReset !== null}
          onClose={() => setToReset(null)}
          title={
            toReset
              ? `Reset password for @${toReset.username}`
              : "Reset password"
          }
          size="md"
        >
          <form
            onSubmit={(e) => {
              e.preventDefault();
              void submitReset();
            }}
          >
            <Stack>
              <Text size="sm" c="dimmed">
                No current password needed — this is the household recovery
                path for a forgotten password. Their signed-in devices are
                signed out.
              </Text>
              <PasswordInput
                label="New password"
                description="At least 8 characters. They can change it after signing in."
                value={resetPw}
                onChange={(e) => setResetPw(e.currentTarget.value)}
                autoComplete="new-password"
              />
              <Group justify="flex-end">
                <Button variant="default" onClick={() => setToReset(null)}>
                  Cancel
                </Button>
                <Button
                  type="submit"
                  loading={resetPassword.isPending}
                  disabled={resetPw.length < 8}
                >
                  Reset password
                </Button>
              </Group>
            </Stack>
          </form>
        </Modal>

        <ConfirmDeleteModal
          opened={toDelete !== null}
          onClose={() => setToDelete(null)}
          title="Delete user"
          message={
            toDelete
              ? `Delete "${toDelete.display_name}" (@${toDelete.username})? Their logins stop working immediately.`
              : ""
          }
          detail={
            me && toDelete && me.id === toDelete.id
              ? "This is YOUR account — you'll be signed out and locked out unless you have another login."
              : undefined
          }
          onConfirm={async () => {
            if (!toDelete) return;
            await deleteUser.mutateAsync(toDelete.id);
            showSuccessNotification(
              `User "${toDelete.username}" deleted`,
              "Users",
            );
          }}
        />
      </Stack>
    </Paper>
  );
};
