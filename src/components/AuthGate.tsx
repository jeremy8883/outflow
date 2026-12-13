// Gates the browser app behind the server's user-account login. It runs
// *before* SettingsProvider / the app so no API call fires until we're past
// the gate. Three states, driven by /api/auth/status:
//
//   setup_required → first-run setup (create the owner account; the endpoint
//                    self-locks once any user exists)
//   !authed        → username/password login
//   authed         → straight through
//
// Auth is always on (dev included) — a fresh DB greets you with setup.

import { useState } from "react";
import {
  Alert,
  Button,
  Center,
  Checkbox,
  Group,
  Paper,
  PasswordInput,
  Stack,
  Text,
  TextInput,
  Title,
} from "@mantine/core";
import { useQueryClient } from "@tanstack/react-query";

import logo from "../assets/logo.png";
import {
  AUTH_STATUS_KEY,
  login,
  saveNativeToken,
  setupFirstUser,
  useAuthStatus,
  type SessionResponse,
} from "../api/users";
import { LoadingScreen } from "./LoadingScreen";

export const AuthGate = ({ children }: { children: React.ReactNode }) => {
  const [loggedIn, setLoggedIn] = useState(false);
  const queryClient = useQueryClient();
  const status = useAuthStatus();

  const onSession = (session: SessionResponse) => {
    // In the Android WebView, hand the session token to native so the
    // home-screen widget (which makes its own HTTP calls and can't read our
    // HttpOnly cookie) can authenticate. A no-op in a plain browser.
    if (session.token) saveNativeToken(session.token);
    // Settings' Users section reads the same query for the "you" marker.
    queryClient.setQueryData(AUTH_STATUS_KEY, {
      setup_required: false,
      authed: true,
      user: session.user,
    });
    setLoggedIn(true);
  };

  // Already signed in this session → straight through.
  if (loggedIn) return <>{children}</>;
  if (status.isPending) return <LoadingScreen />;
  // Probe errored (server unreachable) → render the app and let the page's own
  // ErrorScreen handling report the real failure, rather than masking it behind
  // a login form.
  if (status.isError) return <>{children}</>;
  if (status.data.setup_required) return <SetupScreen onSession={onSession} />;
  if (!status.data.authed) return <LoginScreen onSession={onSession} />;
  return <>{children}</>;
};

/** Shared card chrome for the two gate screens. */
const GateCard = ({
  subtitle,
  error,
  onSubmit,
  children,
}: {
  subtitle: string;
  error: string | null;
  onSubmit: () => void;
  children: React.ReactNode;
}) => (
  <Center mih="100vh" p="md">
    <Paper withBorder shadow="md" p="xl" radius="md" w={360} maw="100%">
      <form
        onSubmit={(e) => {
          e.preventDefault();
          onSubmit();
        }}
      >
        <Stack>
          <Group gap="sm" wrap="nowrap">
            <img
              src={logo}
              alt=""
              width={44}
              height={44}
              style={{ borderRadius: 10, display: "block" }}
            />
            <div>
              <Title order={3}>Outflow</Title>
              <Text size="sm" c="dimmed">
                {subtitle}
              </Text>
            </div>
          </Group>
          {error && (
            <Alert color="red" variant="light">
              {error}
            </Alert>
          )}
          {children}
        </Stack>
      </form>
    </Paper>
  </Center>
);

const LoginScreen = ({
  onSession,
}: {
  onSession: (s: SessionResponse) => void;
}) => {
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  // Default on: this is a household app on personal devices, and the Android
  // WebView especially should never silently log out.
  const [remember, setRemember] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [submitting, setSubmitting] = useState(false);

  const submit = async () => {
    setSubmitting(true);
    setError(null);
    try {
      onSession(await login(username, password, remember));
    } catch (e) {
      setError(typeof e === "string" ? e : "Couldn't reach the server");
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <GateCard
      subtitle="Sign in to continue."
      error={error}
      onSubmit={() => void submit()}
    >
      <TextInput
        label="Username"
        value={username}
        onChange={(e) => setUsername(e.currentTarget.value)}
        autoComplete="username"
        autoFocus
        data-autofocus
      />
      <PasswordInput
        label="Password"
        value={password}
        onChange={(e) => setPassword(e.currentTarget.value)}
        autoComplete="current-password"
      />
      {/* Deliberately no "Forgot password" affordance: recovery is the
          household reset in Settings → Users (or the CLI on the host), and the
          login screen shouldn't advertise recovery paths. */}
      <Checkbox
        label="Remember me"
        checked={remember}
        onChange={(e) => setRemember(e.currentTarget.checked)}
      />
      <Button type="submit" loading={submitting} disabled={!username || !password}>
        Sign in
      </Button>
    </GateCard>
  );
};

const SetupScreen = ({
  onSession,
}: {
  onSession: (s: SessionResponse) => void;
}) => {
  const [username, setUsername] = useState("");
  const [displayName, setDisplayName] = useState("");
  const [password, setPassword] = useState("");
  const [confirm, setConfirm] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [submitting, setSubmitting] = useState(false);

  const submit = async () => {
    if (password !== confirm) {
      setError("Passwords don't match");
      return;
    }
    setSubmitting(true);
    setError(null);
    try {
      onSession(
        await setupFirstUser({
          username,
          displayName: displayName.trim() || undefined,
          password,
        }),
      );
    } catch (e) {
      setError(typeof e === "string" ? e : "Couldn't reach the server");
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <GateCard
      subtitle="Welcome! Create the first user account to get started."
      error={error}
      onSubmit={() => void submit()}
    >
      <TextInput
        label="Username"
        value={username}
        onChange={(e) => setUsername(e.currentTarget.value)}
        autoComplete="username"
        autoFocus
        data-autofocus
      />
      <TextInput
        label="Display name"
        description="Shown on transactions you make — defaults to the username."
        value={displayName}
        onChange={(e) => setDisplayName(e.currentTarget.value)}
      />
      <PasswordInput
        label="Password"
        description="At least 8 characters."
        value={password}
        onChange={(e) => setPassword(e.currentTarget.value)}
        autoComplete="new-password"
      />
      <PasswordInput
        label="Confirm password"
        value={confirm}
        onChange={(e) => setConfirm(e.currentTarget.value)}
        autoComplete="new-password"
      />
      <Button
        type="submit"
        loading={submitting}
        disabled={!username || password.length < 8 || !confirm}
      >
        Create account
      </Button>
    </GateCard>
  );
};
