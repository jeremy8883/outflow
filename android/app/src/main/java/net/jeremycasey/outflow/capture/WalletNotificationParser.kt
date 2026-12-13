package net.jeremycasey.outflow.capture

/**
 * Defensive parser for Google Wallet tap-to-pay notifications.
 *
 * The notification text is NOT a contract — Wallet has shipped shapes like:
 *   title: "$4.50 with Visa ••1234"      text: "Coles"
 *   title: "Coles"                        text: "$4.50 with Visa ••1234"
 *   title: "$4.50"                        text: "at Coles Local"
 * so this scans both fields for a money amount and treats the *other* field
 * (or an "at …" clause) as the merchant. Anything that doesn't parse is
 * skipped rather than guessed at — a missed capture just means the row shows
 * up with the bank import as usual.
 *
 * Pure Kotlin (no Android imports) so it unit-tests on the JVM.
 */
object WalletNotificationParser {
    data class ParsedPayment(
        /** Signed minor units: payments negative, refunds positive. */
        val amountMinor: Long,
        val merchant: String?,
    )

    // "$4.50", "A$1,234.56", "€12,34" — an optional currency prefix, then a
    // number with exactly two decimals. Group 1 = whole part, group 2 = cents.
    private val AMOUNT = Regex("""(?:[A-Z]{1,3}\s?\$|[$€£])\s?([0-9][0-9,.\s]*?)[.,]([0-9]{2})(?![0-9])""")

    // "at Coles Local", "at 7-Eleven." — the merchant clause some shapes embed
    // in the same field as the amount.
    private val AT_MERCHANT = Regex("""\bat\s+(.{2,60}?)[.\s]*$""")

    fun parse(title: String?, text: String?): ParsedPayment? {
        val fields = listOfNotNull(
            title?.takeIf { it.isNotBlank() },
            text?.takeIf { it.isNotBlank() },
        )
        for ((i, field) in fields.withIndex()) {
            val m = AMOUNT.find(field) ?: continue
            val whole = m.groupValues[1].replace(Regex("[,.\\s]"), "")
            val cents = m.groupValues[2]
            val minor = (whole + cents).toLongOrNull() ?: continue
            if (minor == 0L) continue

            val refund = fields.any { it.contains("refund", ignoreCase = true) }
            val merchant = merchantFrom(amountField = field, otherField = fields.getOrNull(1 - i))
            return ParsedPayment(if (refund) minor else -minor, merchant)
        }
        return null
    }

    private fun merchantFrom(amountField: String, otherField: String?): String? {
        // Prefer the field without the amount — Wallet puts the merchant there
        // in its common shapes — unless it's just boilerplate.
        val other = otherField?.trim()?.removePrefix("at ")?.trim()
        if (!other.isNullOrBlank() && AMOUNT.find(other) == null && !isBoilerplate(other)) {
            return other
        }
        // Otherwise look for an "at …" clause next to the amount.
        val at = AT_MERCHANT.find(amountField)?.groupValues?.get(1)?.trim()
        return at?.takeIf { it.isNotBlank() && !isBoilerplate(it) }
    }

    /** Strings that are clearly UI chrome, not a merchant. */
    private fun isBoilerplate(s: String): Boolean {
        val lower = s.lowercase()
        return lower.startsWith("google wallet") ||
            lower.startsWith("tap to ") ||
            lower.contains("••") ||
            lower.contains("with visa") ||
            lower.contains("with mastercard")
    }
}
