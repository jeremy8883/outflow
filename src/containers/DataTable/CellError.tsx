import { Tooltip } from "@mantine/core";
import { ExclamationCircleIcon } from "@heroicons/react/24/solid";

import styles from "./DataTable.module.css";

/** The error marker for a grid cell: a red exclamation icon that reveals the
 *  validation message on hover. Meant to live in an input's right section. The
 *  red cell outline (styles.cellTdInvalid) is applied separately on the <td>. */
export const CellError = ({ message }: { message: string }) => (
  <Tooltip
    label={message}
    withArrow
    position="top"
    events={{ hover: true, focus: true, touch: true }}
  >
    <ExclamationCircleIcon
      role="img"
      aria-label={message}
      tabIndex={0}
      className={styles.cellErrorIcon}
    />
  </Tooltip>
);
