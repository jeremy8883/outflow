package net.jeremycasey.outflow.capture

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** JVM tests for the Wallet notification parser — the shapes below are the
 *  ones Wallet has been seen to ship, plus the garbage it must reject. */
class WalletNotificationParserTest {
    @Test
    fun amountInTitleMerchantInText() {
        val p = WalletNotificationParser.parse("$4.50 with Visa ••1234", "Coles")
        assertEquals(-450L, p!!.amountMinor)
        assertEquals("Coles", p.merchant)
    }

    @Test
    fun merchantInTitleAmountInText() {
        val p = WalletNotificationParser.parse("Coles", "$12.40 with Mastercard ••9876")
        assertEquals(-1240L, p!!.amountMinor)
        assertEquals("Coles", p.merchant)
    }

    @Test
    fun atClauseWhenOtherFieldIsBoilerplate() {
        val p = WalletNotificationParser.parse("$8.00 at 7-Eleven.", "Google Wallet")
        assertEquals(-800L, p!!.amountMinor)
        assertEquals("7-Eleven", p.merchant)
    }

    @Test
    fun thousandsSeparatorsAndCurrencyPrefixes() {
        assertEquals(-123456L, WalletNotificationParser.parse("A$1,234.56", "Store")!!.amountMinor)
        assertEquals(-1234L, WalletNotificationParser.parse("€12,34", "Store")!!.amountMinor)
    }

    @Test
    fun refundsArePositive() {
        val p = WalletNotificationParser.parse("$5.00 refund", "Coles")
        assertEquals(500L, p!!.amountMinor)
    }

    @Test
    fun missingMerchantIsNullNotGuessed() {
        val p = WalletNotificationParser.parse("$4.50 with Visa ••1234", null)
        assertEquals(-450L, p!!.amountMinor)
        assertNull(p.merchant)
    }

    @Test
    fun noAmountMeansNoCapture() {
        assertNull(WalletNotificationParser.parse("Your card was added", "Google Wallet"))
        assertNull(WalletNotificationParser.parse(null, null))
        assertNull(WalletNotificationParser.parse("", ""))
        // A bare number without a currency marker is not money.
        assertNull(WalletNotificationParser.parse("4.50", "Coles"))
    }

    @Test
    fun zeroAmountIsSkipped() {
        assertNull(WalletNotificationParser.parse("$0.00 with Visa ••1234", "Coles"))
    }
}
