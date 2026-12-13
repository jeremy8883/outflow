import {
  Tooltip,
  Select as RawSelect,
  type SelectProps as RawSelectProps,
} from '@mantine/core'
import { forwardRef } from 'react'
import type { ForwardedRef } from 'react'

export type Props = RawSelectProps & {
  // Helpful if you have a disabled field, so you can provide more context as to why it's disabled
  tooltip?: string | null
}

// Select component docs:
//   https://mantine.dev/core/select/
export const Select = forwardRef(
  ({ tooltip, ...rest }: Props, ref: ForwardedRef<HTMLInputElement>) => {
    if (tooltip) {
      return (
        <Tooltip label={tooltip}>
          <RawSelect ref={ref} {...rest} />
        </Tooltip>
      )
    }
    return <RawSelect ref={ref} {...rest} />
  },
)
