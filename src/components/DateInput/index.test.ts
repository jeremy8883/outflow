import { describe, expect, it } from 'vitest'
import { renderHook } from '@testing-library/react'
import { useParseDate } from './index'

describe('@mantine/dates/date-string-parser', () => {
  const now = new Date('2025-03-15T10:00:00Z')

  it.each([
    ['25/01/2023', '2023-01-25'],
    ['05.01.2020', '2020-01-05'],
    ['05-01-2020', '2020-01-05'],
    ['3/01/2023', '2023-01-03'],
    ['03/1/2023', '2023-01-03'],
    ['3/1/2023', '2023-01-03'],
    ['3/1/23', '2023-01-03'],
  ])('detects valid date: %s', (input, expected) => {
    const { result } = renderHook(() => useParseDate(now, null, null))
    const parseDate = result.current

    expect(parseDate(input)).toBe(expected)
  })

  it.each([
    null,
    '',
    'invalid-date',
    '32/01/2023',
    '13/13/2023',
    '2023-02-30',
    '01/25/2023', // american format not supported
    '01.25.2023', // american format not supported
  ])('detects invalid date: %s', (input: string | null) => {
    const { result } = renderHook(() => useParseDate(now, null, null))
    const parseDate = result.current

    expect(parseDate(input)).toBe(null)
  })

  it.each([
    ['3/1', null, null, '2025-01-03'], // Auto insert year, no restrictions
    ['3/1', '2025-01-04', null, '2026-01-03'], // Use next year due to being before minDate
    ['3/1', '2025-01-03', null, '2025-01-03'], // Use current year since equal to minDate
    ['3/1', null, '2025-01-02', '2024-01-03'], // Use previous year, due to being after maxDate
    ['3/1', null, '2025-01-03', '2025-01-03'], // Use current year since equal to maxDate
  ])(
    'automatically inserts the year if omitted: %s',
    (input, minDate, maxDate, expected) => {
      const { result } = renderHook(() => useParseDate(now, minDate, maxDate))
      const parseDate = result.current

      expect(parseDate(input)).toBe(expected)
    },
  )

  it.each([
    // Separator-agnostic: "/", "-" and "." all parse the same under any format.
    ['14-06-2026', 'DD-MM-YYYY', '2026-06-14'],
    ['14/06/2026', 'DD-MM-YYYY', '2026-06-14'],
    ['14.06.2026', 'DD-MM-YYYY', '2026-06-14'],
    // Month-first format reads the same digits the other way around.
    ['06-14-2026', 'MM-DD-YYYY', '2026-06-14'],
    ['06/14/2026', 'MM-DD-YYYY', '2026-06-14'],
    // ISO / year-first.
    ['2026-06-14', 'YYYY-MM-DD', '2026-06-14'],
    ['2026/06/14', 'YYYY-MM-DD', '2026-06-14'],
  ])('parses %s under format %s', (input, format, expected) => {
    const { result } = renderHook(() => useParseDate(now, null, null, format))
    expect(result.current(input)).toBe(expected)
  })
})
