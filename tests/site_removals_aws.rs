use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use app::jobs::RemoveSite;
use app::models::{ItemStatus, RemovalAction, SetupStatus, Site, SiteRemoval, User};
use app::support::site_removal::{self, CheckState};
use laravel::db::Json;
use laravel::http::client::{self, HttpFake, Request};
use laravel::model::{create, update};
use laravel::process;
use laravel::testing::prelude::*;

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";
const SERVER_IP: &str = "192.0.2.10";
const CERTIFICATE: &str = "arn:aws:acm:us-east-1:111122223333:certificate/abc";
const DISTRIBUTION: &str = "d111111abcdef8.cloudfront.net";
const CONSOLE: &str = "console.example.com";

fn app_with_aws() -> Application {
    app::testing::configure()
        .with_envs([
            ("APP_URL", "https://console.example.com"),
            ("SHARED_SERVER_IP", SERVER_IP),
            ("AWS_ACCESS_KEY_ID", "AKIDEXAMPLE"),
            ("AWS_SECRET_ACCESS_KEY", "not-a-real-secret"),
        ])
        .create()
}

/// What AWS has for the Site, and what it was asked to change.
struct Cloud {
    /// Whether the Console's IAM user has the policy to remove things.
    allowed: bool,
    /// Whose tag the distribution and the IAM user have.
    owner: &'static str,
    /// The DNS records, as name, type and value.
    records: BTreeSet<(String, String, String)>,
    enabled: bool,
    deployed: bool,
    distribution: bool,
    certificate: bool,
    user: bool,
    changes: Vec<&'static str>,
    /// Whether AWS answers questions about DNS records.
    dns_answers: bool,
}

impl Cloud {
    fn new() -> Arc<Mutex<Self>> {
        let record = |name: &str, kind: &str, value: &str| (name.to_owned(), kind.to_owned(), value.to_owned());
        Arc::new(Mutex::new(Self {
            allowed: true,
            owner: CONSOLE,
            records: BTreeSet::from([
                record("demo.example.com.", "A", SERVER_IP),
                record("demo.example.com.", "TXT", "\"keep\""),
                record("www.example.com.", "A", "198.51.100.1"),
                record("cdn.example.com.", "A", DISTRIBUTION),
                record("cdn.example.com.", "AAAA", DISTRIBUTION),
                record("_check.cdn.example.com.", "CNAME", "_answer.acm-validations.aws."),
            ]),
            enabled: true,
            deployed: true,
            distribution: true,
            certificate: true,
            user: true,
            changes: Vec::new(),
            dns_answers: true,
        }))
    }

    fn names(&self) -> Vec<String> {
        self.records
            .iter()
            .map(|(name, kind, _)| format!("{kind} {name}"))
            .collect()
    }
}

fn error(status: u16, code: &str) -> client::FakeResponse {
    client::response()
        .status(status)
        .body(format!("<Error><Code>{code}</Code><Message>{code}</Message></Error>"))
}

fn route53(cloud: &mut Cloud, request: &Request) -> client::FakeResponse {
    if request.method() == "POST" {
        let body = String::from_utf8_lossy(request.body()).into_owned();
        for change in body.split("<Change>").skip(1) {
            assert!(change.starts_with("<Action>DELETE</Action>"), "{change}");
            let found = cloud
                .records
                .iter()
                .find(|(name, kind, value)| {
                    change.contains(&format!("<Name>{name}</Name><Type>{kind}</Type>")) && change.contains(value)
                })
                .cloned();
            let Some(found) = found else {
                return error(400, "InvalidChangeBatch");
            };
            cloud.records.remove(&found);
        }
        return client::response().body("<R><ChangeInfo><Id>/change/C1</Id></ChangeInfo></R>");
    }
    if !cloud.dns_answers {
        return error(400, "Throttling");
    }
    if request.url().contains("/rrset") {
        let sets: String = cloud
            .records
            .iter()
            .map(|(name, kind, value)| {
                if value == DISTRIBUTION {
                    return format!(
                        "<ResourceRecordSet><Name>{name}</Name><Type>{kind}</Type><AliasTarget><HostedZoneId>Z2</HostedZoneId>\
                         <DNSName>{value}.</DNSName></AliasTarget></ResourceRecordSet>"
                    );
                }
                format!(
                    "<ResourceRecordSet><Name>{name}</Name><Type>{kind}</Type><TTL>300</TTL><ResourceRecords>\
                     <ResourceRecord><Value>{value}</Value></ResourceRecord></ResourceRecords></ResourceRecordSet>"
                )
            })
            .collect();
        return client::response().body(format!("<R><ResourceRecordSets>{sets}</ResourceRecordSets></R>"));
    }
    client::response().body(
        "<R><HostedZones><HostedZone><Id>/hostedzone/ZPUBLIC</Id><Name>example.com.</Name></HostedZone></HostedZones></R>",
    )
}

fn cloudfront(cloud: &mut Cloud, request: &Request) -> client::FakeResponse {
    let url = request.url();
    let method = request.method().as_str();
    if url.contains("/tagging") {
        return client::response().body(format!(
            "<Tags><Items><Tag><Key>cwh3-console</Key><Value>{}</Value></Tag></Items></Tags>",
            cloud.owner
        ));
    }
    if url.contains("/origin-access-control") {
        if method == "DELETE" {
            assert!(!cloud.distribution);
            cloud.changes.push("control deleted");
            return client::response().status(204);
        }
        return client::response().header("etag", "C1").body(
            "<L><OriginAccessControlSummary><Id>OAC1</Id><Name>cwh3cloud-demo</Name></OriginAccessControlSummary></L>",
        );
    }
    if !cloud.distribution {
        return error(404, "NoSuchDistribution");
    }
    match method {
        "PUT" => {
            let body = String::from_utf8_lossy(request.body()).into_owned();
            assert!(request.has_header("if-match", "V1"));
            // Its own switch, not the log's.
            assert!(body.contains("<Logging><Enabled>true</Enabled></Logging><Enabled>false</Enabled>"));
            cloud.enabled = false;
            cloud.deployed = false;
            cloud.changes.push("distribution off");
            client::response().body("<Distribution/>")
        }
        "DELETE" => {
            if cloud.enabled || !cloud.deployed {
                return error(409, "DistributionNotDisabled");
            }
            cloud.distribution = false;
            cloud.changes.push("distribution deleted");
            client::response().status(204)
        }
        _ => client::response().header("etag", "V1").body(format!(
            "<Distribution><Id>E1</Id><ARN>arn:aws:cloudfront::111122223333:distribution/E1</ARN><Status>{}</Status>\
             <DomainName>{DISTRIBUTION}</DomainName><DistributionConfig><Logging><Enabled>true</Enabled></Logging>\
             <Enabled>{}</Enabled></DistributionConfig></Distribution>",
            if cloud.deployed { "Deployed" } else { "InProgress" },
            cloud.enabled
        )),
    }
}

fn acm(cloud: &mut Cloud, request: &Request) -> client::FakeResponse {
    match request.header("x-amz-target").unwrap_or_default() {
        "CertificateManager.ListCertificates" => client::response().body(format!(
            r#"{{"CertificateSummaryList":[{{"CertificateArn":"{CERTIFICATE}","DomainName":"cdn.example.com"}}]}}"#
        )),
        "CertificateManager.DeleteCertificate" => {
            assert!(!cloud.distribution);
            cloud.certificate = false;
            cloud.changes.push("certificate deleted");
            client::response().body("{}")
        }
        _ if !cloud.certificate => client::response()
            .status(400)
            .body(r#"{"__type":"ResourceNotFoundException"}"#),
        _ => client::response().body(
            r#"{"Certificate":{"DomainName":"cdn.example.com","SubjectAlternativeNames":["cdn.example.com"],"InUseBy":[],"Status":"ISSUED","DomainValidationOptions":[{"ResourceRecord":{"Name":"_check.cdn.example.com.","Value":"_answer.acm-validations.aws."}}]}}"#
        ),
    }
}

fn iam(cloud: &mut Cloud, request: &Request) -> client::FakeResponse {
    let body = String::from_utf8_lossy(request.body()).into_owned();
    let action = body
        .split('&')
        .find_map(|field| field.strip_prefix("Action="))
        .unwrap_or_default();
    if action.starts_with("GetPolicy") {
        if !cloud.allowed {
            return error(403, "AccessDenied");
        }
        let policy = include_str!("../server/iam/console-remove.json")
            .replace("ACCOUNT_ID", "111122223333")
            .replace("CONSOLE_DOMAIN", CONSOLE)
            .replace("CONSOLE_USER", "cwh3-console-console.example.com");
        let encoded: String = policy.bytes().map(|byte| format!("%{byte:02X}")).collect();
        return client::response().body(format!(
            "<R><DefaultVersionId>v1</DefaultVersionId><Document>{encoded}</Document></R>"
        ));
    }
    if !cloud.user {
        return error(404, "NoSuchEntity");
    }
    match action {
        "ListUserTags" => client::response().body(format!(
            "<R><Tags><member><Key>cwh3-console</Key><Value>{}</Value></member></Tags></R>",
            cloud.owner
        )),
        "ListAccessKeys" => {
            client::response().body("<R><member><AccessKeyId>AKIAOLDKEY0000000001</AccessKeyId></member></R>")
        }
        "DeleteAccessKey" => {
            cloud.changes.push("key deleted");
            client::response().body("<R/>")
        }
        // The Site has no Email Service.
        "DeleteUserPolicy" if body.contains("cwh3-site-email") => error(404, "NoSuchEntity"),
        "DeleteUserPolicy" => {
            cloud.changes.push("policy deleted");
            client::response().body("<R/>")
        }
        "DeleteUser" => {
            cloud.user = false;
            cloud.changes.push("user deleted");
            client::response().body("<R/>")
        }
        _ => error(400, "Unexpected"),
    }
}

fn fake(cloud: &Arc<Mutex<Cloud>>) -> HttpFake {
    let with = |answer: fn(&mut Cloud, &Request) -> client::FakeResponse| {
        let cloud = Arc::clone(cloud);
        move |request: &Request| answer(&mut cloud.lock().unwrap(), request)
    };
    client::fake()
        .with(
            "https://sts.amazonaws.com/*",
            "<R><Arn>arn:aws:iam::111122223333:user/cwh3-console-console.example.com</Arn><Account>111122223333</Account></R>",
        )
        .with("https://iam.amazonaws.com/*", with(iam))
        .with("https://cloudfront.amazonaws.com/*", with(cloudfront))
        .with("https://acm.us-east-1.amazonaws.com/*", with(acm))
        .with("https://route53.amazonaws.com/*", with(route53))
}

fn server() -> process::ProcessFake {
    process::fake()
        .with("sudo -n /opt/cwh3/bin/cwh3-site-remove demo status", "offline=yes\n")
        .with("sudo -n /opt/cwh3/bin/cwh3-site-remove demo remove *", "Removed.\n")
}

/// A Site with a CDN that is offline and has its final backup, and someone to remove it.
async fn ready_to_remove() -> laravel::Result<User> {
    create!(Site {
        name: "demo",
        repository: "example/demo",
        domain: "demo.example.com",
        aliases: Json(vec!["www.example.com".to_owned()]),
        port: 8101,
        setup_status: Some(SetupStatus::Succeeded),
        storage_bucket: Some("cwh3cloud-demo-111122223333".to_owned()),
        storage_status: Some(SetupStatus::Succeeded),
        cdn_domain: Some("cdn.example.com".to_owned()),
        cdn_certificate_arn: Some(CERTIFICATE.to_owned()),
        cdn_distribution_id: Some("E1".to_owned()),
        cdn_distribution_domain: Some(DISTRIBUTION.to_owned()),
        cdn_status: Some(SetupStatus::Succeeded),
        offline_at: Some(laravel::now()),
    })
    .await?;
    create!(SiteRemoval {
        site_name: "demo",
        action: RemovalAction::Backup,
        status: SetupStatus::Succeeded,
        backup: Some("20261226T190000Z".to_owned()),
        items: Json(SiteRemoval::new_items()),
        leftovers: Json(Vec::new()),
    })
    .await?;

    User::factory().with_two_factor(SECRET).create().await
}

async fn remove(app: &Application, user: &User, chosen: &[&str]) {
    let mut form = vec![("name", "demo"), ("password", "password")];
    form.extend(chosen.iter().map(|key| (*key, "1")));
    app.post("/sites/demo/remove").acting_as(user).form(form).await;
}

async fn removal() -> laravel::Result<SiteRemoval> {
    SiteRemoval::query().first_or_fail().await
}

fn status(removal: &SiteRemoval, key: &str) -> Option<ItemStatus> {
    removal
        .items
        .0
        .iter()
        .find(|item| item.key == key)
        .map(|item| item.status)
}

#[laravel::test(app = app_with_aws)]
async fn what_was_chosen_in_aws_goes_with_the_site(app: Application) -> laravel::Result<()> {
    let user = ready_to_remove().await?;
    let cloud = Cloud::new();
    let _http = fake(&cloud);
    let _processes = server();

    remove(&app, &user, &["dns", "cdn", "user"]).await;

    // CloudFront needs time, so everything else is done and the Console still knows the Site.
    let waiting = removal().await?;
    assert_eq!(waiting.status, SetupStatus::Queued);
    assert_eq!(status(&waiting, "dns"), Some(ItemStatus::Removed));
    assert_eq!(status(&waiting, "cdn"), Some(ItemStatus::Removing));
    assert_eq!(status(&waiting, "user"), Some(ItemStatus::Removed));
    assert_eq!(status(&waiting, "record"), Some(ItemStatus::Removed));
    assert_eq!(status(&waiting, "console"), Some(ItemStatus::Waiting));
    assert_eq!(Site::query().count().await?, 1);

    cloud.lock().unwrap().deployed = true;
    RemoveSite { removal: waiting }.dispatch().await?;

    let done = removal().await?;
    assert_eq!(done.status, SetupStatus::Succeeded);
    assert!(done.removed_at.is_some());
    assert_eq!(Site::query().count().await?, 0);
    let cloud = cloud.lock().unwrap();
    assert_eq!(
        cloud.changes,
        [
            "distribution off",
            "key deleted",
            "policy deleted",
            "user deleted",
            "distribution deleted",
            "control deleted",
            "certificate deleted"
        ]
    );
    // Records that aren't an address of this server or the CDN stay.
    assert_eq!(cloud.names(), ["TXT demo.example.com.", "A www.example.com."]);
    let left: Vec<(&str, &[String])> = done
        .leftovers
        .0
        .iter()
        .map(|leftover| (leftover.key.as_str(), leftover.names.as_slice()))
        .collect();
    assert_eq!(left[0], ("dns", ["www.example.com".to_owned()].as_slice()));
    assert_eq!(
        left.iter().map(|(key, _)| *key).collect::<Vec<_>>(),
        ["dns", "bucket", "repository"]
    );

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn nothing_in_aws_changes_unless_chosen(app: Application) -> laravel::Result<()> {
    let user = ready_to_remove().await?;
    let cloud = Cloud::new();
    let _http = fake(&cloud);
    let _processes = server();

    remove(&app, &user, &[]).await;

    assert_eq!(removal().await?.status, SetupStatus::Succeeded);
    let cloud = cloud.lock().unwrap();
    assert!(cloud.changes.is_empty());
    assert_eq!(cloud.names().len(), 6);

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn what_another_console_made_is_left_and_can_be_kept(app: Application) -> laravel::Result<()> {
    let user = ready_to_remove().await?;
    let cloud = Cloud::new();
    cloud.lock().unwrap().owner = "other.example.com";
    let _http = fake(&cloud);
    let _processes = server();

    remove(&app, &user, &["cdn", "user"]).await;

    let stopped = removal().await?;
    assert_eq!(stopped.status, SetupStatus::Failed);
    assert_eq!(status(&stopped, "cdn"), Some(ItemStatus::Failed));
    assert_eq!(status(&stopped, "user"), Some(ItemStatus::Failed));
    assert_eq!(status(&stopped, "record"), Some(ItemStatus::Removed));
    assert_eq!(Site::query().count().await?, 1);
    assert!(cloud.lock().unwrap().changes.is_empty());
    assert_eq!(cloud.lock().unwrap().names().len(), 6);

    // The server's own items can't be skipped.
    app.post(format!("/removals/{}/keep/console", stopped.id))
        .acting_as(&user)
        .await;
    assert_eq!(status(&removal().await?, "console"), Some(ItemStatus::Waiting));

    for key in ["cdn", "user"] {
        app.post(format!("/removals/{}/keep/{key}", stopped.id))
            .acting_as(&user)
            .await
            .assert_redirect_to(format!("/removals/{}", stopped.id));
    }

    let done = removal().await?;
    assert_eq!(done.status, SetupStatus::Succeeded);
    assert_eq!(status(&done, "cdn"), Some(ItemStatus::Kept));
    assert!(done.leftovers.0.iter().any(|leftover| leftover.key == "cdn"));
    assert!(done.leftovers.0.iter().any(|leftover| leftover.key == "user"));
    assert_eq!(Site::query().count().await?, 0);
    assert!(cloud.lock().unwrap().changes.is_empty());

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn removing_in_aws_needs_the_permission(app: Application) -> laravel::Result<()> {
    let user = ready_to_remove().await?;
    let cloud = Cloud::new();
    cloud.lock().unwrap().allowed = false;
    let _http = fake(&cloud);
    let processes = server();

    app.get("/sites/demo/remove")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_see("cwh3-console-console.example.com-remove");
    remove(&app, &user, &["dns"]).await;

    processes.assert_not_ran("sudo -n /opt/cwh3/bin/cwh3-site-remove demo remove *");
    assert!(removal().await?.removing_at.is_none());
    assert_eq!(cloud.lock().unwrap().names().len(), 6);

    Ok(())
}

/// What the Remove Site page says about each thing in AWS, as key, name and state.
async fn checks() -> laravel::Result<Vec<(&'static str, String, CheckState)>> {
    let site = Site::query().first_or_fail().await?;
    Ok(site_removal::checks(&site, true)
        .await
        .into_iter()
        .map(|check| (check.key, check.name, check.state))
        .collect())
}

#[laravel::test(app = app_with_aws)]
async fn the_page_says_what_can_be_removed(app: Application) -> laravel::Result<()> {
    let user = ready_to_remove().await?;
    let mut site = Site::query().first_or_fail().await?;
    update!(site {
        redirect_domains: Json(vec!["demo.example.org".to_owned(), "old.example.com".to_owned()])
    })
    .await?;
    let cloud = Cloud::new();
    let _http = fake(&cloud);
    let _processes = server();
    let check = |key, name: &str, state| (key, name.to_owned(), state);

    assert_eq!(
        checks().await?,
        [
            check("dns", "demo.example.com", CheckState::Removable),
            check("dns", "www.example.com", CheckState::Stays),
            check("dns", "demo.example.org", CheckState::Stays),
            check("dns", "old.example.com", CheckState::Gone),
            check("cdn_record", "cdn.example.com", CheckState::Removable),
            check("cdn", "E1", CheckState::Removable),
            check("user", "cwh3-site-demo", CheckState::Removable),
        ]
    );
    app.get("/sites/demo/remove")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_see("Points at 198.51.100.1")
        .assert_see("so remove it where you manage its DNS");

    // Not being able to ask isn't the same as not being in Route 53.
    cloud.lock().unwrap().dns_answers = false;
    cloud.lock().unwrap().owner = "other.example.com";
    let states: Vec<CheckState> = checks().await?.into_iter().map(|(_, _, state)| state).collect();
    assert_eq!(states[..5], [CheckState::Unknown; 5]);
    assert_eq!(states[5..], [CheckState::Stays; 2]);
    assert!(cloud.lock().unwrap().changes.is_empty());
    assert_eq!(cloud.lock().unwrap().names().len(), 6);

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn records_outside_route53_dont_end_as_removed(app: Application) -> laravel::Result<()> {
    let user = ready_to_remove().await?;
    let mut site = Site::query().first_or_fail().await?;
    update!(site {
        domain: "demo.example.org",
        aliases: Json(Vec::new()),
        cdn_domain: Some("cdn.example.org".to_owned()),
    })
    .await?;
    let cloud = Cloud::new();
    cloud.lock().unwrap().enabled = false;
    let _http = fake(&cloud);
    let _processes = server();

    remove(&app, &user, &["dns", "cdn"]).await;

    let done = removal().await?;
    assert_eq!(done.status, SetupStatus::Succeeded);
    assert_eq!(status(&done, "dns"), Some(ItemStatus::Kept));
    assert_eq!(status(&done, "cdn"), Some(ItemStatus::Removed));
    let left: Vec<(&str, &str)> = done
        .leftovers
        .0
        .iter()
        .map(|leftover| (leftover.key.as_str(), leftover.names[0].as_str()))
        .collect();
    assert!(left.contains(&("dns", "demo.example.org")));
    assert!(left.contains(&("cdn_record", "cdn.example.org")));
    assert_eq!(cloud.lock().unwrap().names().len(), 6);

    Ok(())
}
