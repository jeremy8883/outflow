import {
  ActionIcon,
  type ActionIconProps,
  Tooltip,
  type TooltipProps,
} from "@mantine/core";
import { forwardRef, type ComponentPropsWithoutRef, type ReactNode } from "react";

type Props = ActionIconProps &
  Omit<ComponentPropsWithoutRef<"button">, "color"> & {
    /** Tooltip content. Doubles as the accessible label when it's a string;
     *  pass an explicit `aria-label` when `label` is a node. */
    label: ReactNode;
    /** Extra props for the wrapping Tooltip (e.g. `multiline`, `w`). */
    tooltipProps?: Partial<TooltipProps>;
    children: ReactNode;
  };

/** An icon-only button with its tooltip (and accessible label) baked in — so
 *  every icon action is discoverable without repeating the Tooltip + ActionIcon
 *  pairing at each call site. Defaults to the `subtle` variant. */
export const IconButton = forwardRef<HTMLButtonElement, Props>(
  ({ label, tooltipProps, children, ...props }, ref) => (
    <Tooltip label={label} withArrow {...tooltipProps}>
      <ActionIcon
        ref={ref}
        variant="subtle"
        aria-label={typeof label === "string" ? label : undefined}
        {...props}
      >
        {children}
      </ActionIcon>
    </Tooltip>
  ),
);

IconButton.displayName = "IconButton";
