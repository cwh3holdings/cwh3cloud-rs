use laravel::auth::{Authenticatable, RememberToken};
use laravel::crypt::Encrypted;
use laravel::hash::PasswordHash;
use laravel::model::{Faker, IntoCreate, create, factory, model};
use laravel::time::Timestamp;

#[model]
#[derive(Authenticatable)]
pub struct User {
    pub id: u64,
    pub name: String,
    pub email: String,
    pub email_verified_at: Option<Timestamp>,
    #[serde(skip)]
    pub password: PasswordHash,
    #[serde(skip)]
    pub remember_token: Option<RememberToken>,
    #[serde(skip)]
    pub two_factor_secret: Option<Encrypted<String>>,
    #[serde(skip)]
    pub two_factor_recovery_codes: Option<Encrypted<String>>,
    pub two_factor_confirmed_at: Option<Timestamp>,
    /// The random id passkeys know this user by, made when the first one is added.
    #[serde(skip)]
    pub passkey_handle: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl User {
    pub fn has_two_factor(&self) -> bool {
        self.two_factor_confirmed_at.is_some() && self.two_factor_secret.is_some()
    }

    pub fn recovery_codes(&self) -> Vec<String> {
        self.two_factor_recovery_codes
            .as_ref()
            .and_then(|codes| serde_json::from_str(codes).ok())
            .unwrap_or_default()
    }
}

#[factory(User)]
pub struct UserFactory;

impl UserFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<User> {
        create!(User {
            name: fake.name(),
            email: fake.unique().email(),
            email_verified_at: laravel::now(),
            password: "password",
        })
    }

    pub fn unverified(self) -> Self {
        self.state(|user, _| user.email_verified_at(None::<Timestamp>))
    }

    /// A user who has finished setting up two-factor sign-in with `secret`.
    pub fn with_two_factor(self, secret: &str) -> Self {
        let secret = secret.to_owned();
        let codes = serde_json::to_string(&["recovery-code-1", "recovery-code-2"]).unwrap();

        self.state(move |user, _| {
            user.two_factor_secret(secret.clone())
                .two_factor_recovery_codes(codes.clone())
                .two_factor_confirmed_at(laravel::now())
        })
    }
}
