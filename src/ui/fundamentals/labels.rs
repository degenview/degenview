//! The words for metrics, periods and statements. Exhaustive, so a new metric cannot go without a
//! name in every language.

use crate::i18n::tr;
use crate::model::chart::events::text;
use degenview_fundamentals::{
    CashCharacter, Frequency, MetricId, Payment, PeriodKind, Statement, Unavailable, ValuationId,
};

pub fn metric(metric: MetricId) -> &'static str {
    use MetricId as M;
    match metric {
        M::Revenue => tr!("Total revenue"),
        M::CostOfRevenue => tr!("Cost of goods sold"),
        M::GrossProfit => tr!("Gross profit"),
        M::ResearchAndDevelopment => tr!("Research & development"),
        M::SellingGeneralAdmin => tr!("Selling, general & admin"),
        M::OperatingExpenses => tr!("Operating expenses"),
        M::OperatingIncome => tr!("Operating income"),
        M::DepreciationAmortization => tr!("Depreciation & amortization"),
        M::Ebitda => tr!("EBITDA"),
        M::PretaxIncome => tr!("Pretax income"),
        M::IncomeTax => tr!("Income taxes"),
        M::NetIncome => tr!("Net income"),
        M::EpsBasic => tr!("Basic EPS"),
        M::EpsDiluted => tr!("Diluted EPS"),
        M::DilutedShares => tr!("Diluted shares"),
        M::NetInterestIncome => tr!("Net interest income"),
        M::NoninterestIncome => tr!("Non-interest income"),
        M::CreditLossProvision => tr!("Provision for credit losses"),
        M::NoninterestExpense => tr!("Non-interest expense"),
        M::PremiumsEarned => tr!("Premiums earned"),
        M::NetInvestmentIncome => tr!("Net investment income"),
        M::ClaimsAndBenefits => tr!("Claims & benefits"),
        M::TotalAssets => tr!("Total assets"),
        M::Cash => tr!("Cash & equivalents"),
        M::Receivables => tr!("Receivables"),
        M::Inventory => tr!("Inventory"),
        M::CurrentAssets => tr!("Current assets"),
        M::NonCurrentAssets => tr!("Non-current assets"),
        M::Loans => tr!("Net loans"),
        M::Deposits => tr!("Deposits"),
        M::TotalLiabilities => tr!("Total liabilities"),
        M::CurrentLiabilities => tr!("Current liabilities"),
        M::ShortTermDebt => tr!("Short-term debt"),
        M::LongTermDebt => tr!("Long-term debt"),
        M::TotalDebt => tr!("Total debt"),
        M::Equity => tr!("Shareholders' equity"),
        M::RetainedEarnings => tr!("Retained earnings"),
        M::SharesOutstanding => tr!("Shares outstanding"),
        M::OperatingCashFlow => tr!("Cash from operating activities"),
        M::InvestingCashFlow => tr!("Cash from investing activities"),
        M::FinancingCashFlow => tr!("Cash from financing activities"),
        M::CapitalExpenditure => tr!("Capital expenditures"),
        M::FreeCashFlow => tr!("Free cash flow"),
        M::DividendsPaid => tr!("Dividends paid"),
        M::ShareRepurchases => tr!("Share repurchases"),
        M::NetChangeInCash => tr!("Net change in cash"),
        M::DividendsPerShare => tr!("Dividends per share"),
        M::BookValuePerShare => tr!("Book value per share"),
        M::EbitdaMargin => tr!("EBITDA margin"),
        M::GrossMargin => tr!("Gross margin"),
        M::OperatingMargin => tr!("Operating margin"),
        M::NetMargin => tr!("Net margin"),
        M::FreeCashFlowMargin => tr!("Free cash flow margin"),
        M::ReturnOnEquity => tr!("Return on equity"),
        M::ReturnOnAssets => tr!("Return on assets"),
        M::CurrentRatio => tr!("Current ratio"),
        M::QuickRatio => tr!("Quick ratio"),
        M::DebtToEquity => tr!("Debt to equity"),
        M::DebtToAssets => tr!("Debt to assets"),
        M::AssetTurnover => tr!("Asset turnover"),
        M::PayoutRatio => tr!("Dividend payout ratio"),
        M::LiabilitiesToAssets => tr!("Liabilities to assets"),
    }
}

pub fn period(kind: PeriodKind) -> &'static str {
    match kind {
        PeriodKind::Quarter => tr!("Quarterly"),
        PeriodKind::HalfYear => tr!("Semiannual"),
        PeriodKind::Year => tr!("Annual"),
        PeriodKind::TrailingTwelveMonths => tr!("TTM"),
    }
}

pub fn statement(statement: Statement) -> &'static str {
    match statement {
        Statement::Income => tr!("Income statement"),
        Statement::BalanceSheet => tr!("Balance sheet"),
        Statement::CashFlow => tr!("Cash flow"),
        Statement::Ratios => tr!("Statistics"),
    }
}

/// A column's heading: "Q3 '26", "H1 '26" or "2026".
pub fn column(kind: PeriodKind, fiscal_year: i32, part: Option<u8>) -> String {
    let short = fiscal_year.rem_euclid(100);
    match (kind, part) {
        (PeriodKind::HalfYear, Some(part)) => {
            tr!("H{part} '{year}", part = part, year = format!("{short:02}"))
        }
        (_, Some(part)) => tr!("Q{part} '{year}", part = part, year = format!("{short:02}")),
        (_, None) => fiscal_year.to_string(),
    }
}

pub fn valuation(id: ValuationId) -> &'static str {
    match id {
        ValuationId::MarketCap => tr!("Market capitalization"),
        ValuationId::EnterpriseValue => tr!("Enterprise value"),
        ValuationId::PriceToEarnings => tr!("Price to earnings"),
        ValuationId::PriceToSales => tr!("Price to sales"),
        ValuationId::PriceToBook => tr!("Price to book"),
        ValuationId::EvToEbitda => tr!("EV to EBITDA"),
        ValuationId::EarningsYield => tr!("Earnings yield"),
        ValuationId::DividendYield => tr!("Dividend yield"),
        ValuationId::FreeCashFlowYield => tr!("Free cash flow yield"),
    }
}

/// Why a figure is not shown, in few enough words to stand where the figure would.
/// Why the figure `id` is not given: what it waits for is on its way while the corporate actions
/// are `loading`.
pub fn valuation_reason(id: ValuationId, reason: Unavailable, loading: bool) -> &'static str {
    match reason {
        Unavailable::ActionsUnknown if loading => tr!("Loading…"),
        Unavailable::ActionsUnknown if id == ValuationId::DividendYield => {
            tr!("Dividends not loaded")
        }
        reason => unavailable(reason),
    }
}

pub fn unavailable(reason: Unavailable) -> &'static str {
    match reason {
        Unavailable::NoPrice => tr!("No price"),
        Unavailable::NotReported => tr!("Not reported"),
        Unavailable::NotMeaningful => tr!("Not meaningful"),
        Unavailable::SharesUnknown => tr!("Share count unknown"),
        Unavailable::DepositaryReceipt => tr!("Receipt ratio unknown"),
        Unavailable::CurrencyDiffers => tr!("Currency differs"),
        Unavailable::NotForIndustry => tr!("Not used for this industry"),
        Unavailable::ActionsUnknown => tr!("Splits not loaded"),
    }
}

pub fn frequency(frequency: Frequency) -> &'static str {
    match frequency {
        Frequency::Monthly => tr!("Monthly"),
        Frequency::Quarterly => tr!("Quarterly"),
        Frequency::SemiAnnual => tr!("Semiannual"),
        Frequency::Annual => tr!("Annual"),
    }
}

/// What a dividend pays per share, with its currency when the provider names one.
pub fn dividend_amount(payment: &Payment) -> String {
    match payment {
        Payment::Cash {
            amount, currency, ..
        } => match currency {
            Some(currency) => format!("{} {currency}", text::amount(*amount)),
            None => text::amount(*amount),
        },
        Payment::Stock { shares_per_share } => tr!(
            "{shares} shares per share",
            shares = text::amount(*shares_per_share)
        ),
    }
}

pub fn dividend_kind(payment: &Payment) -> &'static str {
    match payment {
        Payment::Cash {
            special, character, ..
        } => match (character, special) {
            (CashCharacter::ReturnOfCapital, _) => tr!("Return of capital"),
            (CashCharacter::Interest, _) => tr!("Interest"),
            (CashCharacter::Dividend, true) => tr!("Special cash dividend"),
            (CashCharacter::Dividend, false) => tr!("Cash dividend"),
        },
        Payment::Stock { .. } => tr!("Stock dividend"),
    }
}
