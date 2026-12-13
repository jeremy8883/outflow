import type { TextInputProps } from '@mantine/core'
import {
  TextInput as TextInputRaw,
  Loader,
  Tooltip,
  Text,
} from '@mantine/core'

import type { ForwardedRef } from 'react'
import { forwardRef } from 'react'

type Props = TextInputProps & {
  isLoading?: boolean
  // Helpful if you have a disabled field, so you can provide more context as to why it's disabled
  tooltip?: string | null
  optional?: boolean
}

export const TextInput = forwardRef(
  (
    { rightSection, isLoading, tooltip, label, optional, ...rest }: Props,
    ref: ForwardedRef<HTMLInputElement>,
  ) => {
    const processedLabel =
      label && optional ? (
        <div
          style={{ display: 'inline-flex', alignItems: 'center', gap: '4px' }}
        >
          {label}
          <Text size="xs" fs="italic" c="dimmed">
            (optional)
          </Text>
        </div>
      ) : (
        label
      )

    if (tooltip) {
      return (
        <Tooltip label={tooltip}>
          <TextInputRaw
            ref={ref}
            label={processedLabel}
            rightSection={isLoading ? <Loader size="sm" /> : rightSection}
            {...rest}
          />
        </Tooltip>
      )
    }

    return (
      <TextInputRaw
        ref={ref}
        label={processedLabel}
        rightSection={isLoading ? <Loader size="sm" /> : rightSection}
        {...rest}
      />
    )
  },
)
