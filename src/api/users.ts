// User accounts + auth. Two transports on purpose: user *management* commands
// go through the normal `invoke` bridge (`/api/cmd/*`, session-gated), while
// login/setup/logout/status hit their dedicated open endpoints in the server's
// auth.rs (they mint/revoke the very session `invoke` rides on).

import { useQuery } from "@tanstack/react-query";

import { useApiMutation } from "../hooks/useApiMutation";
import { invoke } from "./bridge";

export type User = {
  id: number;
  username: string;
  display_name: string;
  created_at: string;
};

export type AuthStatus = {
  /** No users exist yet — the app wants the first-run setup screen. */
  setup_required: boolean;
  authed: boolean;
  user: User | null;
};

/** Login/setup response: the raw session token (for the native bridge) + who
 *  you now are. The browser itself authenticates via the HttpOnly cookie. */
export type SessionResponse = {
  ok: boolean;
  /** Present only when the login asked for it (inside a phone shell). */
  token?: string;
  user: User;
};

export const AUTH_STATUS_KEY = ["auth-status"] as const;

export const getAuthStatus = async (): Promise<AuthStatus> => {
  const res = await fetch("/api/auth/status");
  if (!res.ok) throw new Error(`auth status failed: ${res.status}`);
  return (await res.json()) as AuthStatus;
};

/** Shared by the AuthGate and the Settings Users section ("you" marker).
 *  Cached for the whole session; login/setup update it via setQueryData. */
export const useAuthStatus = () =>
  useQuery({
    queryKey: AUTH_STATUS_KEY,
    retry: false,
    staleTime: Infinity,
    queryFn: getAuthStatus,
  });

/** POST to an open auth endpoint, rejecting with the backend's error string —
 *  same contract as `invoke`, so the callers' error handling matches. */
const postAuth = async (url: string, body: unknown): Promise<SessionResponse> => {
  const res = await fetch(url, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });
  if (!res.ok) {
    let message: string;
    try {
      const parsed = (await res.json()) as { error?: string };
      message = parsed?.error ?? res.statusText;
    } catch {
      message = res.statusText;
    }
    throw message;
  }
  return (await res.json()) as SessionResponse;
};

/** `remember` picks the session lifetime: true → 1-year persistent cookie,
 *  false → browser-session cookie backed by a 7-day server session. */
export const login = (username: string, password: string, remember: boolean) =>
  postAuth("/api/login", {
    username,
    password,
    remember,
    wantToken: hasNativeTokenBridge(),
  });

/** First-run only — the server rejects it once any user exists. */
export const setupFirstUser = (args: {
  username: string;
  displayName?: string;
  password: string;
}) => postAuth("/api/setup", { ...args, wantToken: hasNativeTokenBridge() });

export const logout = async (): Promise<void> => {
  await fetch("/api/logout", { method: "POST" });
};

/** Sign this device out: revoke the session, clear the widget's copy of the
 *  token (Android), and reload so the app lands back on the login gate.
 *  Shared by the header's overflow menu and Settings' Users section. */
export const signOutAndReload = async (): Promise<void> => {
  await logout();
  saveNativeToken(null);
  window.location.reload();
};

/** Inside a phone shell (the native bridge exists): only then does the login
 *  ask the server to echo the raw session token — a plain browser never gets
 *  it, so the HttpOnly cookie stays the browser's only copy. */
const hasNativeTokenBridge = (): boolean =>
  typeof (
    window as unknown as { OutflowNative?: { saveToken?: unknown } }
  ).OutflowNative?.saveToken === "function";

/** Hand the session token to the Android WebView shell (no-op in a browser) so
 *  the home-screen widget — which makes its own HTTP calls and can't read the
 *  HttpOnly cookie — can authenticate. `null` clears it (sign-out). */
export const saveNativeToken = (token: string | null) => {
  (
    window as unknown as {
      OutflowNative?: { saveToken?: (t: string | null) => void };
    }
  ).OutflowNative?.saveToken?.(token);
};

// --- user management (session-gated commands) -------------------------------

export const listUsers = () => invoke<User[]>("list_users");

export const useUsers = () =>
  useQuery({
    queryKey: ["users"],
    queryFn: listUsers,
    meta: { errorMessage: "Couldn't get the latest users" },
  });

export const useCreateUser = () =>
  useApiMutation((args: { username: string; displayName?: string; password: string }) =>
    invoke<User>("create_user", args),
  );

export const useDeleteUser = () =>
  useApiMutation((id: number) => invoke<void>("delete_user", { id }));

export const useChangePassword = () =>
  useApiMutation((args: { currentPassword: string; newPassword: string }) =>
    invoke<void>("change_password", args),
  );

/** Household recovery: reset ANOTHER member's password (no current-password
 *  check). The backend rejects targeting yourself — use change_password. Also
 *  revokes the target's sessions. */
export const useResetPassword = () =>
  useApiMutation((args: { userId: number; newPassword: string }) =>
    invoke<void>("reset_password", args),
  );
