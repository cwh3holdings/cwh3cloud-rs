use laravel::model::{Faker, IntoCreate, create, factory, model};
use laravel::time::Timestamp;

/// A Laravel Rust app hosted on the Shared Server, with its own user, database and port.
#[model(route_key = "name")]
pub struct Site {
    pub id: u64,
    pub name: String,
    /// The GitHub repository it builds from, as `owner/name`.
    pub repository: String,
    #[default]
    pub branch: String,
    /// Its main Domain.
    pub domain: String,
    pub port: i32,
    #[default]
    pub auto_deploy: bool,
    pub live_release: Option<String>,
    pub live_commit: Option<String>,
    pub deployed_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[factory(Site)]
pub struct SiteFactory;

impl SiteFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Site> {
        let name = format!("site{}", fake.unique().number(1..100_000u32));
        create!(Site {
            domain: format!("{name}.example.com"),
            repository: format!("example/{name}"),
            port: fake.unique().number(8101..9000i32),
            name,
        })
    }
}
