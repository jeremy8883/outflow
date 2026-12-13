import { notifications } from "@mantine/notifications";

/** `id` collapses repeats: showing again with the same id replaces the existing
 *  toast instead of stacking a duplicate. Used for background-refetch failures,
 *  where the blanket cache-invalidate can fail several queries of the same kind
 *  at once (see main.tsx). */
export const showErrorNotification = (
  message: string,
  title?: string,
  id?: string,
) => {
  notifications.show({ id, color: "red", title, message });
};

export const showSuccessNotification = (message: string, title?: string) => {
  notifications.show({ color: "green", title, message });
};
