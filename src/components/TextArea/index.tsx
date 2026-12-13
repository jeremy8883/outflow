import type { TextareaProps } from '@mantine/core'
import { Textarea as TextAreaRaw } from '@mantine/core'

import type { ForwardedRef } from 'react'
import { forwardRef } from 'react'

type Props = TextareaProps & {}

/**
 * So far, this wrapper does nothing, but it will soon be used in the same way as TextInput.
 */
export const TextArea = forwardRef(
  ({ ...rest }: Props, ref: ForwardedRef<HTMLTextAreaElement>) => {
    return <TextAreaRaw ref={ref} {...rest} />
  },
)
