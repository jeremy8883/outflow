// Helpers for the Android WebView's JS → native bridge (`window.OutflowNative`,
// see WebAppBridge.kt). Everything here is a no-op in a plain browser — feature
// presence is how the web app detects it's running inside the shell.
// (The auth-coupled `saveNativeToken` lives in src/api/users.ts.)

type OutflowNative = {
  saveToken?: (t: string | null) => void;
  openAppSettings?: () => void;
};

const native = (): OutflowNative | undefined =>
  (window as unknown as { OutflowNative?: OutflowNative }).OutflowNative;

/** True inside the Android shell when the native app-settings screen exists —
 *  gates the "App settings" item in the overflow menu. */
export const hasNativeAppSettings = (): boolean =>
  typeof native()?.openAppSettings === "function";

/** Open the native app-settings screen (server URL, Google Wallet capture
 *  opt-in, notification access). */
export const openNativeAppSettings = (): void => {
  native()?.openAppSettings?.();
};
