use crate::commands::exchange_rates;
use crate::error::{AppError, AppResult};
use crate::models::{
    AccountFields, CategoryFields, CategoryGroupFields, RuleFields, TransactionFields,
};

pub const ACCOUNT_KINDS: &[&str] = &[
    "checking",
    "savings",
    "credit",
    "loan",
    "cash",
    "other",
    "crypto",
    "super",
    "property",
    "investment",
];

/// The subset of [`ACCOUNT_KINDS`] treated as investments: excluded from
/// cash-flow reports (`reports::push_investment_exclusion` renders this list
/// into its SQL), grouped under the sidebar's Investments section, but still
/// counted in net worth. Mirrored as `ACCOUNT_KIND_META` /
/// `INVESTMENT_KINDS` in `src/utils/accounts.ts` — its tests pin both lists,
/// so keep the two sides in sync.
pub const INVESTMENT_KINDS: &[&str] = &["crypto", "super", "property", "investment"];

/// Renders [`INVESTMENT_KINDS`] as a quoted SQL list (`'crypto', 'super', …`).
/// Safe to inline — the kinds are static consts, not user input.
pub(crate) fn investment_kinds_sql() -> String {
    INVESTMENT_KINDS
        .iter()
        .map(|k| format!("'{k}'"))
        .collect::<Vec<_>>()
        .join(", ")
}

pub const CATEGORY_KINDS: &[&str] = &["expense", "income", "transfer", "loan_payment"];

pub fn account_fields(f: &AccountFields) -> AppResult<()> {
    if f.name.trim().is_empty() {
        return Err(AppError::Invalid("account name cannot be empty".into()));
    }
    if !ACCOUNT_KINDS.contains(&f.kind.as_str()) {
        return Err(AppError::Invalid(format!(
            "invalid account kind: {}",
            f.kind
        )));
    }
    // Crypto accounts must use a curated crypto ticker (import parses their
    // amounts at 8 decimals, rates sync only knows these coins); every other
    // kind must use an ISO code that is NOT a crypto ticker (BTC on a checking
    // account would silently get 2-decimal handling).
    if f.kind == "crypto" {
        if !exchange_rates::is_crypto_currency(&f.currency) {
            return Err(AppError::Invalid(format!(
                "invalid crypto currency: {}",
                f.currency
            )));
        }
    } else if !is_iso_currency(&f.currency) || exchange_rates::is_crypto_currency(&f.currency) {
        return Err(AppError::Invalid(format!(
            "invalid currency code: {}",
            f.currency
        )));
    }
    Ok(())
}

pub(crate) fn is_iso_currency(s: &str) -> bool {
    s.len() == 3 && s.bytes().all(|b| b.is_ascii_uppercase())
}

pub fn category_fields(f: &CategoryFields) -> AppResult<()> {
    if f.name.trim().is_empty() {
        return Err(AppError::Invalid("category name cannot be empty".into()));
    }
    if !CATEGORY_KINDS.contains(&f.kind.as_str()) {
        return Err(AppError::Invalid(format!(
            "invalid category kind: {}",
            f.kind
        )));
    }
    Ok(())
}

pub fn category_group_fields(f: &CategoryGroupFields) -> AppResult<()> {
    if f.name.trim().is_empty() {
        return Err(AppError::Invalid("category group name cannot be empty".into()));
    }
    Ok(())
}

pub fn rule_fields(f: &RuleFields) -> AppResult<()> {
    if f.name.trim().is_empty() {
        return Err(AppError::Invalid("rule name cannot be empty".into()));
    }
    f.tree.validate().map_err(AppError::Invalid)?;
    Ok(())
}

pub fn transaction_fields(f: &TransactionFields) -> AppResult<()> {
    if !is_iso_date(&f.date) {
        return Err(AppError::Invalid(format!(
            "invalid date (expected YYYY-MM-DD): {}",
            f.date
        )));
    }
    if f.amount == 0 {
        return Err(AppError::Invalid("amount cannot be zero".into()));
    }
    Ok(())
}

pub fn is_iso_date(s: &str) -> bool {
    // Cheap structural check: YYYY-MM-DD where Y/M/D are ASCII digits.
    let bytes = s.as_bytes();
    if bytes.len() != 10 {
        return false;
    }
    for (i, &b) in bytes.iter().enumerate() {
        let ok = match i {
            4 | 7 => b == b'-',
            _ => b.is_ascii_digit(),
        };
        if !ok {
            return false;
        }
    }
    let month: u32 = s[5..7].parse().unwrap_or(0);
    let day: u32 = s[8..10].parse().unwrap_or(0);
    (1..=12).contains(&month) && (1..=31).contains(&day)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn af(name: &str, kind: &str) -> AccountFields {
        AccountFields {
            name: name.into(),
            kind: kind.into(),
            currency: "AUD".into(),
            wallet_address: None,
        }
    }
    fn cf(name: &str, kind: &str) -> CategoryFields {
        CategoryFields {
            name: name.into(),
            kind: kind.into(),
            group_id: None,
        }
    }
    fn gf(name: &str) -> CategoryGroupFields {
        CategoryGroupFields { name: name.into() }
    }
    fn tf(date: &str, amount: i64) -> TransactionFields {
        TransactionFields {
            date: date.into(),
            amount,
            account_id: 1,
            category_id: None,
            description: None,
            notes: None,
            owner_id: None,
        }
    }

    #[test]
    fn account_validation() {
        assert!(account_fields(&af("Chequing", "checking")).is_ok());
        assert!(account_fields(&af("", "checking")).is_err());
        assert!(account_fields(&af("   ", "checking")).is_err());
        assert!(account_fields(&af("X", "bitcoin")).is_err());

        let bad_currency = AccountFields {
            name: "X".into(),
            kind: "checking".into(),
            currency: "usd".into(),
            wallet_address: None,
        };
        assert!(account_fields(&bad_currency).is_err());
        let too_short = AccountFields {
            name: "X".into(),
            kind: "checking".into(),
            currency: "US".into(),
            wallet_address: None,
        };
        assert!(account_fields(&too_short).is_err());
    }

    #[test]
    fn crypto_account_validation() {
        let acc = |kind: &str, currency: &str| AccountFields {
            name: "X".into(),
            kind: kind.into(),
            currency: currency.into(),
            wallet_address: None,
        };
        // Crypto accounts take curated tickers, including 4-letter ones.
        assert!(account_fields(&acc("crypto", "BTC")).is_ok());
        assert!(account_fields(&acc("crypto", "DOGE")).is_ok());
        assert!(account_fields(&acc("crypto", "AVAX")).is_ok());
        // ...but not fiat codes or unknown coins.
        assert!(account_fields(&acc("crypto", "AUD")).is_err());
        assert!(account_fields(&acc("crypto", "WEIRDCOIN")).is_err());
        // And crypto tickers can't land on a non-crypto account.
        assert!(account_fields(&acc("checking", "BTC")).is_err());
    }

    #[test]
    fn category_validation() {
        assert!(category_fields(&cf("Food", "expense")).is_ok());
        assert!(category_fields(&cf("Mortgage Payment", "loan_payment")).is_ok());
        assert!(category_fields(&cf("", "expense")).is_err());
        assert!(category_fields(&cf("X", "lol")).is_err());
    }

    #[test]
    fn category_group_validation() {
        assert!(category_group_fields(&gf("Essentials")).is_ok());
        assert!(category_group_fields(&gf("")).is_err());
        assert!(category_group_fields(&gf("   ")).is_err());
    }

    #[test]
    fn transaction_validation() {
        assert!(transaction_fields(&tf("2026-06-01", -100)).is_ok());
        assert!(transaction_fields(&tf("2026-06-01", 100)).is_ok());
        assert!(transaction_fields(&tf("2026-06-01", 0)).is_err());
        assert!(transaction_fields(&tf("not-a-date", -100)).is_err());
        assert!(transaction_fields(&tf("2026-13-01", -100)).is_err());
        assert!(transaction_fields(&tf("2026-06-32", -100)).is_err());
        assert!(transaction_fields(&tf("2026-6-1", -100)).is_err());
    }

    #[test]
    fn investment_kinds_are_valid_account_kinds() {
        for kind in INVESTMENT_KINDS {
            assert!(ACCOUNT_KINDS.contains(kind), "{kind} missing from ACCOUNT_KINDS");
        }
    }
}
