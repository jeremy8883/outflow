import { useIsFetching } from "@tanstack/react-query";

import styles from "./GlobalFetchingBar.module.css";

/** Renders the top-of-viewport indeterminate bar while any query is fetching.
 *  Mounted once at the app root. Because every mutation invalidates the cache
 *  (so the screen keeps showing cached data while everything refetches), this is
 *  the app-wide "working in the background" signal — distinct from a cold load,
 *  which a page renders as a full <LoadingScreen>. */
export const GlobalFetchingBar = () => {
  const fetching = useIsFetching();
  if (fetching === 0) return null;
  return (
    <div
      className={styles.bar}
      role="progressbar"
      aria-label="Loading"
      aria-busy="true"
    />
  );
};
