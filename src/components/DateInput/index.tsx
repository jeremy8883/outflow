/* eslint-disable react-refresh/only-export-components */
import type { DateInputProps } from '@mantine/dates'
import { DateInput as DateInputRaw } from '@mantine/dates'
import { Loader } from '@mantine/core'

import type { ForwardedRef } from 'react'
import { forwardRef, useCallback, useMemo } from 'react'
import dayjs from 'dayjs'
import {
  DEFAULT_DATE_FORMAT,
  initDayJs,
  orderFromFormat,
} from '../../utils/dateTime.ts'
import { useDateFormatString } from '../../contexts/SettingsProvider'

export type Props = Omit<DateInputProps, 'minDate' | 'maxDate'> & {
  isLoading?: boolean
  minDate?: string | undefined
  maxDate?: string | undefined
}

initDayJs()

// The default date parser has some pretty bad issues:
// - if the format is "DD/MM/YYYY, and you type "1/12/2025", it falls back to "12/01/2025", because the leading zero is missing
// - in fact, any incorrectly typed value will try to fall back to some random value, which is not helpful at all!!!
export const useParseDate = (
  now: Date,
  minDate: string | undefined | null,
  maxDate: string | undefined | null,
  // The active display format — its field order tells us how to read what was
  // typed. Defaults to the app default so existing 3-arg callers (and tests)
  // keep day-first parsing.
  format: string = DEFAULT_DATE_FORMAT,
) => {
  return useCallback(
    (dateString: string | null): string | null => {
      if (dateString == null || dateString.trim() === '') {
        return null
      }

      // Always tolerant of the separator typed: "/", "-" and "." are all
      // accepted regardless of how the date is displayed, then normalised.
      const parts = dateString
        .trim()
        .replace(/[-.]/g, '/')
        .split('/')
        .map(part => part.padStart(2, '0'))

      const order = orderFromFormat(format)
      const currentYear = now.getFullYear()

      let day: string | undefined
      let month: string | undefined
      let year: string | undefined

      if (parts.length === 3) {
        if (order === 'dmy') [day, month, year] = parts
        else if (order === 'mdy') [month, day, year] = parts
        else [year, month, day] = parts
      } else if (parts.length === 2) {
        // Year omitted — the two parts are day & month in the format's order
        // (year-first formats have no sensible 2-part form, so treat them as
        // day/month too). Infer the year, optionally nudged into range.
        if (order === 'mdy') [month, day] = parts
        else [day, month] = parts

        if (!minDate && !maxDate) {
          year = currentYear.toString()
        } else {
          const candidate = dayjs(`${currentYear}-${month}-${day}`)
          if (minDate) {
            year = candidate.isBefore(dayjs(minDate), 'day')
              ? `${currentYear + 1}`
              : currentYear.toString()
          } else {
            year = candidate.isAfter(dayjs(maxDate), 'day')
              ? `${currentYear - 1}`
              : currentYear.toString()
          }
        }
      } else {
        return null
      }

      // Two-digit year → assume the current century.
      if (year.length === 2) {
        year = currentYear.toString().substring(0, 2) + year
      }

      const iso = `${year}-${month}-${day}`
      const parsed = dayjs(iso, 'YYYY-MM-DD', true)
      return parsed.isValid() ? parsed.format('YYYY-MM-DD') : null
    },
    [maxDate, minDate, now, format],
  )
}

export const DateInput = forwardRef(
  (
    {
      rightSection,
      isLoading,
      dateParser,
      valueFormat,
      minDate,
      maxDate,
      ...rest
    }: Props,
    ref: ForwardedRef<HTMLInputElement>,
  ) => {
    const now = useMemo(() => new Date(), [])
    // Default every date display to the user-configured app-wide format; callers
    // can still override per-instance. Entry parsing follows the same format so
    // what's typed matches what's shown.
    const appFormat = useDateFormatString()
    const activeFormat = valueFormat ?? appFormat
    const parseDate = useParseDate(now, minDate, maxDate, activeFormat)
    return (
      <DateInputRaw
        ref={ref}
        rightSection={isLoading ? <Loader size="sm" /> : rightSection}
        dateParser={dateParser || parseDate}
        valueFormat={activeFormat}
        minDate={minDate}
        maxDate={maxDate}
        {...rest}
      />
    )
  },
)
