//! What a broker's descriptor says, in the language in use.
//!
//! `degenview-brokers` is a separate crate: it writes English and knows nothing of the app's
//! catalogs, so the setup steps, the permission note and the field names it carries are put through
//! `tr!` here, one broker at a time. A broker this file does not know shows the crate's own English,
//! which never breaks a screen; the tests compare the English written here with each known
//! descriptor, so a crate update that rewords a step fails there and is not shipped as a translation
//! of the old text.

use crate::i18n::tr;
use degenview_brokers::{CredentialField, Descriptor, FieldChoice};
use degenview_brokers::{
    alpaca, binance, bingx, bitget, bitpanda, bitvavo, bybit, coinbase, hyperliquid, kraken, okx,
    robinhood,
};

/// How to create a credential, one entry per step.
pub fn setup_steps(descriptor: &Descriptor) -> Vec<String> {
    let steps: Vec<&str> = if descriptor.id == coinbase::ID {
        vec![
            tr!("Open the Coinbase Developer Platform (portal.cdp.coinbase.com) and sign in."),
            tr!("Go to API keys and create a Secret API key for the portfolio you want to trade."),
            tr!("Choose the ECDSA signature algorithm if you are offered one."),
            tr!("Tick View, and Trade only if you want to place orders from DegenView."),
            tr!("Do not tick Transfer. DegenView never moves funds and does not need it."),
            tr!("Copy the key name and the private key (shown once) into the fields below."),
        ]
    } else if descriptor.id == binance::ID {
        vec![
            tr!("Sign in to binance.com and open Account > API Management."),
            tr!(
                "Create an API key and choose System generated (HMAC). Other key types are not supported."
            ),
            tr!(
                "Tick Enable Reading, and Enable Spot & Margin Trading only if you want to place orders from DegenView."
            ),
            tr!(
                "Do not tick Enable Withdrawals or any transfer permission. DegenView never moves funds and does not need them."
            ),
            tr!(
                "Under IP access restrictions, restrict the key to this computer's public IP address. Binance then refuses the key anywhere else."
            ),
            tr!("Copy the API key and the secret key (shown once) into the fields below."),
        ]
    } else if descriptor.id == bingx::ID {
        vec![
            tr!(
                "Sign in to bingx.com and open the API management page of your account (Account > API management)."
            ),
            tr!(
                "Create a new API key. BingX makes a new key read-only: it can read balances and orders and nothing else."
            ),
            tr!(
                "To place orders from DegenView, also enable spot trading for the key. Leave futures trading off: DegenView trades spot only."
            ),
            tr!(
                "Do not enable withdrawals, universal (account-to-account) transfers or internal transfers. DegenView never moves funds and does not need them."
            ),
            tr!(
                "Restrict the key to this computer's public IP address. BingX then refuses the key from anywhere else."
            ),
            tr!("Copy the API key and the secret key (shown once) into the fields below."),
        ]
    } else if descriptor.id == bingx::perp::ID {
        vec![
            tr!(
                "Sign in to bingx.com and open the API management page of your account (Account > API management)."
            ),
            tr!(
                "Create a new API key. BingX makes a new key read-only, and that is what DegenView needs: it only reads your futures account."
            ),
            tr!(
                "Leave trading, withdrawals and every transfer permission off. If BingX then refuses to show your futures account, enable perpetual futures trading for the key: BingX may require it even to read. DegenView still sends no order."
            ),
            tr!(
                "Restrict the key to this computer's public IP address. BingX then refuses the key from anywhere else."
            ),
            tr!("Copy the API key and the secret key (shown once) into the fields below."),
        ]
    } else if descriptor.id == bingx::perp::DEMO_ID {
        vec![
            tr!(
                "Sign in to bingx.com and open the API management page of your account (Account > API management)."
            ),
            tr!(
                "Create a new API key, preferably on a sub-account: BingX uses the same key for its demo and for real trading."
            ),
            tr!(
                "Enable reading and perpetual futures trading, which BingX asks for on its demo. Leave withdrawals and every transfer permission off. DegenView only reads your demo account."
            ),
            tr!(
                "Restrict the key to this computer's public IP address. BingX then refuses the key from anywhere else."
            ),
            tr!("Copy the API key and the secret key (shown once) into the fields below."),
        ]
    } else if descriptor.id == bitget::ID {
        vec![
            tr!(
                "Your Bitget account must be a Unified Trading Account. A Classic account can be upgraded on bitget.com."
            ),
            tr!(
                "Sign in to bitget.com and open API key management. Create a system-generated API key and choose a passphrase."
            ),
            tr!(
                "Give the key read-only access to Unified account management and Unified account trade. To place orders from DegenView, make Unified account trade read and write."
            ),
            tr!(
                "Do not enable withdrawals or transfers. DegenView never moves funds and does not need them."
            ),
            tr!(
                "Bind the key to this computer's public IP address. Bitget then refuses the key from anywhere else."
            ),
            tr!(
                "Copy the API key, the secret key (shown once) and your passphrase into the fields below."
            ),
        ]
    } else if descriptor.id == bitget::DEMO_ID {
        vec![
            tr!("Sign in to bitget.com and switch to demo trading."),
            tr!(
                "While in demo trading, open API key management and create a Demo API key with a passphrase. A demo key works only for demo trading; a live key is refused here."
            ),
            tr!(
                "Give the key read access to Unified account management, and read and write access to Unified account trade."
            ),
            tr!(
                "Copy the API key, the secret key (shown once) and your passphrase into the fields below."
            ),
        ]
    } else if descriptor.id == hyperliquid::ID {
        vec![
            tr!("Open app.hyperliquid.xyz/API and connect the wallet you trade with."),
            tr!(
                "Enter a name for a new API wallet, choose Generate, then authorize it and sign the request in your wallet. It stays valid for the time you set, at most 180 days."
            ),
            tr!(
                "Copy the API wallet's private key, which is shown once. Make one for DegenView alone. Never enter your own wallet's private key or recovery phrase."
            ),
            tr!(
                "Enter your account's address (the one your wallet shows, not the API wallet's) and the API wallet's private key below."
            ),
            tr!(
                "Only spot markets are traded, from your spot balance. If your account keeps spot and perpetuals balances apart, move USDC to spot on Hyperliquid first."
            ),
        ]
    } else if descriptor.id == hyperliquid::TESTNET_ID {
        vec![
            tr!(
                "Open app.hyperliquid-testnet.xyz/API and connect your wallet. The test network has accounts and API wallets of its own: one of the real network does not work here."
            ),
            tr!(
                "Enter a name for a new API wallet, choose Generate, then authorize it and sign the request in your wallet."
            ),
            tr!(
                "Enter your account's address and the API wallet's private key, which is shown once, below."
            ),
            tr!(
                "Orders can be tried from the PURR/USDC chart. The test network numbers its other markets differently, so their charts are not matched."
            ),
        ]
    } else if descriptor.id == hyperliquid::PERP_TESTNET_ID {
        vec![
            tr!(
                "Open app.hyperliquid-testnet.xyz/API and connect your wallet. The test network has accounts and API wallets of its own: one of the real network does not work here."
            ),
            tr!(
                "Enter a name for a new API wallet, choose Generate, then authorize it and sign the request in your wallet."
            ),
            tr!(
                "Enter your account's address and the API wallet's private key, which is shown once, below."
            ),
            tr!(
                "Orders go to the test network, whose prices are not the real ones your charts show. Builder-deployed markets are not covered."
            ),
        ]
    } else if descriptor.id == hyperliquid::PERP_ID {
        vec![
            tr!("Open app.hyperliquid.xyz/API and connect the wallet you trade with."),
            tr!(
                "Enter a name for a new API wallet, choose Generate, then authorize it and sign the request in your wallet. It stays valid for the time you set, at most 180 days."
            ),
            tr!(
                "Copy the API wallet's private key, which is shown once. Make one for DegenView alone. Never enter your own wallet's private key or recovery phrase."
            ),
            tr!(
                "Enter your account's address (the one your wallet shows, not the API wallet's) and the API wallet's private key below."
            ),
            tr!(
                "Perpetuals are traded with leverage: a position can be liquidated and its margin lost. Check the leverage of a market before your first order there."
            ),
        ]
    } else if descriptor.id == bybit::ID {
        vec![
            tr!(
                "Sign in to bybit.com and open Account > API. Only the global bybit.com works: accounts of Bybit's regional sites (such as the EU, Netherlands, Turkey or Kazakhstan sites) use other servers."
            ),
            tr!(
                "Create a System-generated API key (HMAC). Self-generated (RSA) keys are not supported."
            ),
            tr!(
                "Choose Read-Only, or Read-Write and tick Spot Trade if you want to place orders from DegenView."
            ),
            tr!(
                "Do not tick Withdrawal, Account Transfer or Subaccount Transfer. DegenView never moves funds and does not need them."
            ),
            tr!(
                "Under IP restrictions, link the key to this computer's public IP address. Bybit then refuses the key anywhere else, and expires keys that have no IP address after a while."
            ),
            tr!("Copy the API key and the secret key (shown once) into the fields below."),
        ]
    } else if descriptor.id == kraken::ID {
        vec![
            tr!(
                "Sign in to kraken.com and open the API settings of your account (Settings, then API)."
            ),
            tr!(
                "Create an API key. Tick Query Funds, Query open orders & trades and Query closed orders & trades: DegenView reads balances, orders and fills with them."
            ),
            tr!(
                "To place orders from DegenView also tick Create & modify orders and Cancel & close orders, and under WebSocket interface choose On. Without WebSocket interface DegenView cannot follow an order live, so it does not trade with the key."
            ),
            tr!(
                "Do not tick Deposit funds, Withdraw funds or Earn funds, or any permission to add or change withdrawal addresses. DegenView never moves funds and does not need them."
            ),
            tr!(
                "Under IP address restriction, enter this computer's public IP address. Kraken then refuses the key anywhere else. Give the key an expiry date if you can."
            ),
            tr!("Copy the API key and the private key (shown once) into the fields below."),
        ]
    } else if descriptor.id == okx::ID {
        vec![
            tr!(
                "Sign in to OKX on the site your account was registered with (okx.com, app.okx.com for the US and Australia, or my.okx.com for the EEA) and open Profile > API (Trading > API). Choose the same region below: OKX runs a separate service for each, and a key works only on its own."
            ),
            tr!(
                "Create an API key for trading (not a demo key). Choose a passphrase and keep it: OKX asks for it with every request and cannot show it again."
            ),
            tr!("Tick Read. Tick Trade only if you want to place orders from DegenView."),
            tr!("Do not tick Withdraw. DegenView never moves funds and does not need it."),
            tr!(
                "Under IP access, link the key to this computer's public IP address. OKX then refuses the key anywhere else; OKX may also delete a key that has no IP address after a period of not being used."
            ),
            tr!(
                "Copy the API key, the secret key (shown once) and the passphrase into the fields below."
            ),
        ]
    } else if descriptor.id == bitvavo::ID {
        vec![
            tr!(
                "Sign in to bitvavo.com and open Settings, then API (account.bitvavo.com/user/api)."
            ),
            tr!(
                "Create a new API key. Tick View and Trade digital assets. Do not tick Withdraw digital assets: DegenView never moves funds, and a key that cannot withdraw cannot be used to empty the account."
            ),
            tr!(
                "If you restrict the key to certain IP addresses, add the address of this computer, or Bitvavo refuses every request."
            ),
            tr!("Copy the API key and the API secret now. Bitvavo shows the secret only once."),
            tr!("Paste both into the fields below."),
        ]
    } else if descriptor.id == bitpanda::ID {
        vec![
            tr!(
                "Sign in to Bitpanda in a web browser and open API Keys in your account settings (app.bitpanda.com/my-account/apikey)."
            ),
            tr!(
                "Switch to the Fusion tab. A key made for the Bitpanda Public API does not work here."
            ),
            tr!(
                "Create a key with the Read scope. Add the Trade scope only if you want to trade from DegenView. Leave Transfer off."
            ),
            tr!("Copy the key Bitpanda shows you, once, and paste it below."),
        ]
    } else if descriptor.id == robinhood::ID {
        vec![
            tr!(
                "Robinhood asks you for a public key and keeps only that. Generate an Ed25519 key pair with the script in Robinhood's API documentation (docs.robinhood.com/crypto/trading, \"Creating a key pair\")."
            ),
            tr!(
                "Sign in to robinhood.com in a web browser, open your crypto account settings (robinhood.com/account/crypto) and select Add key."
            ),
            tr!(
                "Paste the public key, and enable the actions to read accounts, holdings, orders, products and quotes. Enable placing and cancelling orders only if you want to trade from DegenView, and tell DegenView below which placing action you enabled: with fee tiers or without."
            ),
            tr!("Copy the API key Robinhood shows you."),
            tr!(
                "Paste the API key and your private key into the fields below. The private key never leaves this computer."
            ),
        ]
    } else if descriptor.id == alpaca::ID {
        vec![
            tr!(
                "Sign in to app.alpaca.markets and switch to your live account (Alpaca's trading API for a funded brokerage account; US stocks and ETFs only)."
            ),
            tr!("On the home page, open API Keys and generate a new key."),
            tr!(
                "Alpaca keys cannot be limited to reading: anyone who holds this key and its secret can place and cancel orders in the account. Keep them private, and if they ever leak, regenerate the key at once."
            ),
            tr!("Copy the key ID and the secret now. Alpaca shows the secret only once."),
            tr!("Paste both into the fields below."),
        ]
    } else if descriptor.id == alpaca::PAPER_ID {
        vec![
            tr!(
                "Sign in to app.alpaca.markets (a free account is enough) and switch to your paper account."
            ),
            tr!(
                "On the home page, open API Keys and generate a new key. A paper key works only for the paper account; a live key is refused here."
            ),
            tr!("Copy the key ID and the secret now. Alpaca shows the secret only once."),
            tr!(
                "Paste both into the fields below. Orders placed here use simulated money: nothing real is bought or sold."
            ),
        ]
    } else if descriptor.id == coinbase::SANDBOX_ID {
        vec![
            tr!("There is nothing to create: Coinbase's sandbox needs no API key."),
            tr!(
                "Its answers are fixed examples. The balances, orders and fills do not change when you place, edit or cancel an order, and it has no live prices."
            ),
            tr!(
                "Use it to try the order ticket and its previews without a real account. Nothing here reaches your Coinbase account."
            ),
        ]
    } else {
        descriptor.setup_steps.to_vec()
    };
    steps.into_iter().map(str::to_owned).collect()
}

/// What to tick (and not tick) when creating the credential.
pub fn permission_note(descriptor: &Descriptor) -> &'static str {
    if descriptor.id == coinbase::ID {
        tr!(
            "View lets DegenView read balances and orders. Trade lets it place and cancel orders. Transfer is never needed."
        )
    } else if descriptor.id == binance::ID {
        tr!(
            "Reading lets DegenView read balances and orders. Spot & Margin Trading lets it place and cancel spot orders. Withdrawals and transfers are never needed."
        )
    } else if descriptor.id == bingx::ID {
        tr!(
            "Read-only lets DegenView read balances and orders. Enabling spot trading lets it place and cancel spot orders. Withdrawal and transfer permissions are never needed."
        )
    } else if descriptor.id == bingx::perp::ID {
        tr!(
            "DegenView only reads this account. Withdrawal and transfer permissions are never needed."
        )
    } else if descriptor.id == bingx::perp::DEMO_ID {
        tr!(
            "DegenView only reads the demo account. The same key also reaches your real account and may trade there, so restrict it to your IP address and keep it private."
        )
    } else if descriptor.id == bitget::ID {
        tr!(
            "Read-only lets DegenView read balances and orders. Read and write trading lets it place, change and cancel spot orders. Withdrawal and transfer permissions are never needed."
        )
    } else if descriptor.id == bitget::DEMO_ID {
        tr!("Demo keys read and trade the demo account only. No real money is involved.")
    } else if descriptor.id == hyperliquid::ID || descriptor.id == hyperliquid::PERP_ID {
        tr!(
            "An API wallet can place and cancel orders but cannot withdraw. DegenView refuses your wallet's own key. To take the access back, remove the API wallet on Hyperliquid."
        )
    } else if descriptor.id == hyperliquid::TESTNET_ID
        || descriptor.id == hyperliquid::PERP_TESTNET_ID
    {
        tr!("The test network uses play money. Still, never enter your wallet's own private key.")
    } else if descriptor.id == bybit::ID {
        tr!(
            "Read-Only lets DegenView read balances and orders. Read-Write with Spot Trade lets it place, change and cancel spot orders. Withdrawal and transfer permissions are never needed."
        )
    } else if descriptor.id == kraken::ID {
        tr!(
            "Query Funds, Query open orders & trades and Query closed orders & trades let DegenView read balances, orders and fills. Create & modify orders and Cancel & close orders let it place, change and cancel spot orders, and WebSocket interface lets it follow them live. Deposit, Withdraw and Earn are never needed."
        )
    } else if descriptor.id == okx::ID {
        tr!(
            "Read lets DegenView read balances and orders. Trade lets it place, change and cancel spot orders. Withdraw is never needed."
        )
    } else if descriptor.id == bitvavo::ID {
        tr!(
            "View and Trade digital assets are needed (Bitvavo shows orders and trades only to a key that can trade). Never tick Withdraw digital assets: DegenView does not use it."
        )
    } else if descriptor.id == bitpanda::ID {
        tr!(
            "Read lets DegenView read balances, orders and prices. Trade lets it place and cancel orders. Leave Transfer off: DegenView never moves money. A key lasts a year at most."
        )
    } else if descriptor.id == robinhood::ID {
        tr!(
            "Reading lets DegenView read balances and orders. Placing and cancelling orders lets it trade. The Crypto Trading API cannot move money or crypto out of the account."
        )
    } else if descriptor.id == alpaca::ID {
        tr!(
            "Alpaca's keys all read and trade; none can be restricted, and none can move funds. DegenView only places orders you review and confirm."
        )
    } else if descriptor.id == alpaca::PAPER_ID {
        tr!("Paper keys read and trade the paper account only. No real money is involved.")
    } else if descriptor.id == coinbase::SANDBOX_ID {
        tr!("No key is used, so there is nothing to grant. Press Connect.")
    } else {
        descriptor.permission_note
    }
}

/// The title of a credential field.
pub fn field_label(descriptor: &Descriptor, field: &CredentialField) -> &'static str {
    if descriptor.id == coinbase::ID {
        match field.key {
            coinbase::FIELD_NAME => return tr!("API key name"),
            coinbase::FIELD_PRIVATE_KEY => return tr!("Private key"),
            _ => {}
        }
    }
    if descriptor.id == binance::ID {
        match field.key {
            binance::FIELD_API_KEY => return tr!("API key"),
            binance::FIELD_SECRET_KEY => return tr!("Secret key"),
            _ => {}
        }
    }
    if descriptor.id == bingx::ID
        || descriptor.id == bingx::perp::ID
        || descriptor.id == bingx::perp::DEMO_ID
    {
        match field.key {
            bingx::FIELD_API_KEY => return tr!("API key"),
            bingx::FIELD_SECRET_KEY => return tr!("Secret key"),
            _ => {}
        }
    }
    if descriptor.id == bitget::ID || descriptor.id == bitget::DEMO_ID {
        match field.key {
            bitget::FIELD_API_KEY => return tr!("API key"),
            bitget::FIELD_SECRET_KEY => return tr!("Secret key"),
            bitget::FIELD_PASSPHRASE => return tr!("Passphrase"),
            _ => {}
        }
    }
    if descriptor.id == hyperliquid::ID
        || descriptor.id == hyperliquid::TESTNET_ID
        || descriptor.id == hyperliquid::PERP_ID
        || descriptor.id == hyperliquid::PERP_TESTNET_ID
    {
        match field.key {
            hyperliquid::FIELD_ACCOUNT => return tr!("Account address"),
            hyperliquid::FIELD_API_WALLET_KEY => return tr!("API wallet private key"),
            _ => {}
        }
    }
    if descriptor.id == bybit::ID {
        match field.key {
            bybit::FIELD_API_KEY => return tr!("API key"),
            bybit::FIELD_SECRET_KEY => return tr!("Secret key"),
            _ => {}
        }
    }
    if descriptor.id == kraken::ID {
        match field.key {
            kraken::FIELD_API_KEY => return tr!("API key"),
            kraken::FIELD_PRIVATE_KEY => return tr!("Private key"),
            _ => {}
        }
    }
    if descriptor.id == okx::ID {
        match field.key {
            okx::FIELD_API_KEY => return tr!("API key"),
            okx::FIELD_SECRET_KEY => return tr!("Secret key"),
            okx::FIELD_PASSPHRASE => return tr!("Passphrase"),
            okx::FIELD_REGION => return tr!("Account region"),
            _ => {}
        }
    }
    if descriptor.id == bitvavo::ID {
        match field.key {
            bitvavo::FIELD_API_KEY => return tr!("API key"),
            bitvavo::FIELD_API_SECRET => return tr!("API secret"),
            _ => {}
        }
    }
    if descriptor.id == bitpanda::ID && field.key == bitpanda::FIELD_API_KEY {
        return tr!("API key");
    }
    if descriptor.id == robinhood::ID {
        match field.key {
            robinhood::FIELD_API_KEY => return tr!("API key"),
            robinhood::FIELD_PRIVATE_KEY => return tr!("Private key"),
            robinhood::FIELD_ORDERS => return tr!("Orders the key may place"),
            _ => {}
        }
    }
    if descriptor.id == alpaca::ID || descriptor.id == alpaca::PAPER_ID {
        match field.key {
            alpaca::FIELD_KEY_ID => return tr!("API key ID"),
            alpaca::FIELD_SECRET_KEY => return tr!("Secret key"),
            _ => {}
        }
    }
    field.label
}

/// The example shown in an empty credential field. Ids and paths are not text and stay as the
/// crate writes them.
pub fn field_hint(descriptor: &Descriptor, field: &CredentialField) -> &'static str {
    if descriptor.id == coinbase::ID && field.key == coinbase::FIELD_PRIVATE_KEY {
        return tr!("-----BEGIN EC PRIVATE KEY----- … (or a base64 Ed25519 key)");
    }
    if descriptor.id == binance::ID {
        match field.key {
            binance::FIELD_API_KEY => return tr!("64 letters and digits"),
            binance::FIELD_SECRET_KEY => return tr!("Shown once, when the key is created"),
            _ => {}
        }
    }
    if descriptor.id == bingx::ID
        || descriptor.id == bingx::perp::ID
        || descriptor.id == bingx::perp::DEMO_ID
    {
        match field.key {
            bingx::FIELD_API_KEY => {
                return tr!("Shown on the API management page of your account");
            }
            bingx::FIELD_SECRET_KEY => return tr!("Shown once, when the key is created"),
            _ => {}
        }
    }
    if descriptor.id == bitget::ID || descriptor.id == bitget::DEMO_ID {
        match field.key {
            bitget::FIELD_API_KEY => {
                return tr!("Shown on the API key management page of your account");
            }
            bitget::FIELD_SECRET_KEY => return tr!("Shown once, when the key is created"),
            bitget::FIELD_PASSPHRASE => return tr!("The one you chose when creating the key"),
            _ => {}
        }
    }
    if descriptor.id == hyperliquid::ID
        || descriptor.id == hyperliquid::TESTNET_ID
        || descriptor.id == hyperliquid::PERP_ID
        || descriptor.id == hyperliquid::PERP_TESTNET_ID
    {
        match field.key {
            hyperliquid::FIELD_ACCOUNT => return tr!("0x…, the address your wallet shows"),
            hyperliquid::FIELD_API_WALLET_KEY => {
                return tr!("0x…, shown once when the API wallet is created");
            }
            _ => {}
        }
    }
    if descriptor.id == bybit::ID {
        match field.key {
            bybit::FIELD_API_KEY => return tr!("Shown on the API page of your account"),
            bybit::FIELD_SECRET_KEY => return tr!("Shown once, when the key is created"),
            _ => {}
        }
    }
    if descriptor.id == kraken::ID {
        match field.key {
            kraken::FIELD_API_KEY => return tr!("56 characters, ending in a letter or digit"),
            kraken::FIELD_PRIVATE_KEY => {
                return tr!("Shown once, when the key is created: 88 characters ending in ==");
            }
            _ => {}
        }
    }
    if descriptor.id == okx::ID {
        match field.key {
            okx::FIELD_API_KEY => return tr!("A UUID, 36 characters with dashes"),
            okx::FIELD_SECRET_KEY => return tr!("Shown once, when the key is created"),
            okx::FIELD_PASSPHRASE => return tr!("The one you chose when you created the key"),
            okx::FIELD_REGION => return tr!("Where the account was registered"),
            _ => {}
        }
    }
    if descriptor.id == bitvavo::ID {
        match field.key {
            bitvavo::FIELD_API_KEY => return tr!("64 characters, from Bitvavo's API settings"),
            bitvavo::FIELD_API_SECRET => return tr!("Shown once, when the key is created"),
            _ => {}
        }
    }
    if descriptor.id == bitpanda::ID && field.key == bitpanda::FIELD_API_KEY {
        return tr!("A key created on the Fusion tab; shown once");
    }
    if descriptor.id == robinhood::ID {
        match field.key {
            robinhood::FIELD_API_KEY => {
                return tr!("rh-api-…, shown by Robinhood after you add a key");
            }
            robinhood::FIELD_PRIVATE_KEY => {
                return tr!("The base64 private key of the pair you generated");
            }
            robinhood::FIELD_ORDERS => {
                return tr!("The order action you enabled for this key in Robinhood");
            }
            _ => {}
        }
    }
    if descriptor.id == alpaca::ID || descriptor.id == alpaca::PAPER_ID {
        match field.key {
            alpaca::FIELD_KEY_ID => {
                return tr!("Starts with AK for a live account, PK for a paper account");
            }
            alpaca::FIELD_SECRET_KEY => return tr!("Shown once, when the key is generated"),
            _ => {}
        }
    }
    field.hint
}

/// What one entry of a choice field is called. A choice of a broker this file does not know shows
/// the crate's own English.
pub fn choice_label(
    descriptor: &Descriptor,
    field: &CredentialField,
    choice: &FieldChoice,
) -> &'static str {
    if descriptor.id == okx::ID && field.key == okx::FIELD_REGION {
        match choice.value {
            "global" => return tr!("Global (okx.com)"),
            "us" => return tr!("United States and Australia (app.okx.com)"),
            "eea" => return tr!("European Economic Area (my.okx.com)"),
            _ => {}
        }
    }
    if descriptor.id == robinhood::ID && field.key == robinhood::FIELD_ORDERS {
        match choice.value {
            "fee_tiers" => return tr!("With fee tiers, where the account has them"),
            robinhood::ORDERS_WITHOUT_FEE_TIERS => return tr!("Without fee tiers"),
            _ => {}
        }
    }
    choice.label
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{Locale, with_locale};
    use degenview_brokers::FieldKind;

    fn known() -> [&'static Descriptor; 20] {
        [
            &coinbase::DESCRIPTOR,
            &bitpanda::DESCRIPTOR,
            &coinbase::SANDBOX_DESCRIPTOR,
            &binance::DESCRIPTOR,
            &kraken::DESCRIPTOR,
            &okx::DESCRIPTOR,
            &alpaca::DESCRIPTOR,
            &alpaca::PAPER_DESCRIPTOR,
            &bitvavo::DESCRIPTOR,
            &robinhood::DESCRIPTOR,
            &bybit::DESCRIPTOR,
            &bingx::DESCRIPTOR,
            &bingx::perp::DESCRIPTOR,
            &bingx::perp::DEMO_DESCRIPTOR,
            &bitget::DESCRIPTOR,
            &bitget::DEMO_DESCRIPTOR,
            &hyperliquid::DESCRIPTOR,
            &hyperliquid::TESTNET_DESCRIPTOR,
            &hyperliquid::PERP_DESCRIPTOR,
            &hyperliquid::PERP_TESTNET_DESCRIPTOR,
        ]
    }

    /// Written in English here, so the crate rewording a step or a note fails this test.
    #[test]
    fn the_english_written_here_is_the_crates_own() {
        with_locale(Locale::ENGLISH, || {
            for descriptor in known() {
                assert_eq!(
                    setup_steps(descriptor),
                    descriptor
                        .setup_steps
                        .iter()
                        .map(|step| (*step).to_owned())
                        .collect::<Vec<_>>(),
                    "{}",
                    descriptor.id
                );
                assert_eq!(
                    permission_note(descriptor),
                    descriptor.permission_note,
                    "{}",
                    descriptor.id
                );
                for field in descriptor.credential_fields {
                    assert_eq!(field_label(descriptor, field), field.label);
                    assert_eq!(field_hint(descriptor, field), field.hint);
                    if let FieldKind::Choice(choices) = field.kind {
                        for choice in choices {
                            assert_eq!(choice_label(descriptor, field, choice), choice.label);
                        }
                    }
                }
            }
        });
    }

    /// A choice the crate adds is never shown as its stored value or left untranslated by mistake:
    /// every entry of every known broker has its words here.
    #[test]
    fn every_choice_of_a_known_broker_is_translated() {
        with_locale(Locale::PSEUDO, || {
            for descriptor in known() {
                for field in descriptor.credential_fields {
                    if let FieldKind::Choice(choices) = field.kind {
                        for choice in choices {
                            assert_ne!(
                                choice_label(descriptor, field, choice),
                                choice.label,
                                "{} {}",
                                descriptor.id,
                                choice.value
                            );
                        }
                    }
                }
            }
        });
    }

    #[test]
    fn a_broker_this_file_does_not_know_shows_what_its_crate_wrote() {
        let mut other = coinbase::DESCRIPTOR;
        other.id = degenview_brokers::BrokerId::new("acme");
        with_locale(Locale::PSEUDO, || {
            assert_eq!(setup_steps(&other).len(), other.setup_steps.len());
            assert_eq!(setup_steps(&other)[0], other.setup_steps[0]);
            assert_eq!(permission_note(&other), other.permission_note);
        });
    }

    #[test]
    fn the_words_follow_the_language() {
        with_locale(Locale::PSEUDO, || {
            for descriptor in known() {
                assert_ne!(
                    permission_note(descriptor),
                    descriptor.permission_note,
                    "{}",
                    descriptor.id
                );
            }
        });
    }
}
