use kovara_price_vault::Error;

#[test]
fn error_codes_are_unique_within_the_price_vault_contract() {
    let codes = [
        Error::InvalidTimestamp as u32,
        Error::InvalidWindow as u32,
        Error::InvalidRange as u32,
        Error::InvalidCountry as u32,
        Error::InvalidCategory as u32,
        Error::InvalidTransition as u32,
        Error::NotFound as u32,
        Error::MissingRequiredField as u32,
        Error::ValueBelowMinimum as u32,
        Error::ValueAboveMaximum as u32,
        Error::EmptySymbol as u32,
        Error::NegativeNotAllowed as u32,
        Error::ZeroNotAllowed as u32,
        Error::SchemaMismatch as u32,
        Error::ZeroPrice as u32,
        Error::NegativePrice as u32,
        Error::ZeroValue as u32,
        Error::NonPositiveAmount as u32,
        Error::ArithmeticOverflow as u32,
        Error::ArithmeticOverflowMul as u32,
        Error::Unauthorized as u32,
        Error::CountryNotAllowed as u32,
        Error::CategoryNotAllowed as u32,
        Error::SubmitterNotAllowed as u32,
        Error::AlreadyInitialized as u32,
        Error::InvalidPageSize as u32,
        Error::CategoryDisabled as u32,
        Error::WindowTooLong as u32,
        Error::DuplicateSubmission as u32,
        Error::CategoryPriceExceeded as u32,
        Error::UnsupportedCursorVersion as u32,
        Error::TipAmountZero as u32,
        Error::TipAmountTooLarge as u32,
        Error::MetadataUnchanged as u32,
        Error::RecordFinalized as u32,
        Error::InvalidStatusReason as u32,
        Error::AuthorizationNotFound as u32,
        Error::LastAuthorization as u32,
        Error::CountryCapExceeded as u32,
        Error::SubmissionNotExpired as u32,
        Error::CategoryDeprecated as u32,
    ];

    for (index, code) in codes.iter().enumerate() {
        assert!(
            !codes[..index].contains(code),
            "PriceVault error code {code} is reused"
        );
    }
}
