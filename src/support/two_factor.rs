use laravel::str;
use qrcode::QrCode;
use qrcode::render::svg;
use totp_rs::{Builder, Secret, Totp};

const ISSUER: &str = "CWH3 Cloud";
const RECOVERY_CODE_COUNT: usize = 8;

/// A new random TOTP secret, Base32-encoded as authenticator apps expect.
pub fn generate_secret() -> String {
    Secret::generate().to_base32()
}

/// Whether `code` is the current code (or the one either side of it) for `secret`.
pub fn verify(secret: &str, code: &str) -> bool {
    let code: String = code.chars().filter(|c| !c.is_whitespace()).collect();

    totp(secret, "").is_some_and(|totp| totp.check_current(&code).is_some())
}

/// The `otpauth://` link an authenticator app reads from the QR code.
pub fn setup_url(secret: &str, account: &str) -> Option<String> {
    totp(secret, account)?.to_url().ok()
}

/// The setup link drawn as an SVG QR code.
pub fn qr_code_svg(url: &str) -> Option<String> {
    let code = QrCode::new(url.as_bytes()).ok()?;

    Some(code.render::<svg::Color>().min_dimensions(192, 192).build())
}

pub fn generate_recovery_codes() -> Vec<String> {
    (0..RECOVERY_CODE_COUNT)
        .map(|_| format!("{}-{}", str::random(10), str::random(10)))
        .collect()
}

fn totp(secret: &str, account: &str) -> Option<Totp> {
    let secret = Secret::try_from_base32(secret).ok()?;

    Builder::new()
        .with_secret(secret)
        .with_issuer(Some(ISSUER))
        .with_account_name(account)
        .build()
        .ok()
}
