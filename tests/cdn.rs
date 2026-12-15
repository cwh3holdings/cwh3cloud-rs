use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use app::models::{SetupStatus, Site, User};
use laravel::http::client::{self, Request};
use laravel::model::create;
use laravel::process::{self, Invocation};
use laravel::testing::prelude::*;

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";
const BUCKET: &str = "cwh3cloud-demo-111122223333";
const CERTIFICATE: &str = "arn:aws:acm:us-east-1:111122223333:certificate/abc";
const DISTRIBUTION: &str = "d111111abcdef8.cloudfront.net";

fn app_with_aws() -> Application {
    app::testing::configure()
        .with_envs([
            ("APP_URL", "https://console.example.com"),
            ("AWS_ACCESS_KEY_ID", "AKIDEXAMPLE"),
            ("AWS_SECRET_ACCESS_KEY", "not-a-real-secret"),
        ])
        .create()
}

/// What already exists in AWS before the setup runs.
#[derive(Clone, Copy)]
struct Existing {
    /// The hosted zone the account has, which may or may not hold the CDN domain.
    zone: &'static str,
    /// Whether another distribution, maybe in another account, already serves the domain.
    domain_taken: bool,
    /// A distribution in this account that already serves the domain, and whose owner tag it has.
    listed: Option<Owner>,
}

/// Whose owner tag a distribution in the account has.
#[derive(Clone, Copy)]
enum Owner {
    ThisConsole,
    Nobody,
}

fn error(status: u16, code: &str) -> client::FakeResponse {
    client::response()
        .status(status)
        .body(format!("<Error><Code>{code}</Code><Message>{code}</Message></Error>"))
}

/// Fakes ACM, CloudFront, S3 and Route 53. The certificate waits for its record the first time
/// ACM is asked about it and is issued after that.
fn aws(existing: Existing) -> client::HttpFake {
    let described = Arc::new(AtomicUsize::new(0));
    client::fake()
        .with("https://acm.us-east-1.amazonaws.com/*", move |request: &Request| {
            match request.header("x-amz-target").unwrap_or_default() {
                "CertificateManager.ListCertificates" => client::response().body(r#"{"CertificateSummaryList":[]}"#),
                "CertificateManager.RequestCertificate" => {
                    client::response().body(format!(r#"{{"CertificateArn":"{CERTIFICATE}"}}"#))
                }
                _ => {
                    let status = if described.fetch_add(1, Ordering::SeqCst) == 0 {
                        "PENDING_VALIDATION"
                    } else {
                        "ISSUED"
                    };
                    client::response().body(format!(
                        r#"{{"Certificate":{{"DomainName":"cdn.example.com","Status":"{status}","DomainValidationOptions":[{{"ResourceRecord":{{"Name":"_check.cdn.example.com.","Value":"_answer.acm-validations.aws."}}}}]}}}}"#
                    ))
                }
            }
        })
        .with("https://cloudfront.amazonaws.com/*", move |request: &Request| {
            let url = request.url().to_string();
            let is_post = request.method() == "POST";
            if url.contains("/origin-access-control") {
                return if is_post {
                    client::response().body("<OriginAccessControl><Id>OAC1</Id></OriginAccessControl>")
                } else {
                    client::response().body("<OriginAccessControlList><Items></Items></OriginAccessControlList>")
                };
            }
            if url.contains("/invalidation") {
                return client::response().body("<Invalidation><Id>I123</Id><Status>InProgress</Status></Invalidation>");
            }
            if url.contains("/tagging") {
                let tags = match existing.listed {
                    Some(Owner::ThisConsole) => {
                        "<Tag><Key>cwh3-console</Key><Value>console.example.com</Value></Tag>"
                    }
                    _ => "<Tag><Key>team</Key><Value>marketing</Value></Tag>",
                };
                return client::response().body(format!("<Tags><Items>{tags}</Items></Tags>"));
            }
            if is_post {
                return if existing.domain_taken {
                    error(409, "CNAMEAlreadyExists")
                } else {
                    client::response().body(format!(
                        "<Distribution><Id>E1</Id><ARN>arn:aws:cloudfront::111122223333:distribution/E1</ARN>\
                         <Status>InProgress</Status><DomainName>{DISTRIBUTION}</DomainName>\
                         <DistributionConfig><Origins><Items><Origin><Id>site-bucket</Id>\
                         <DomainName>{BUCKET}.s3.us-east-1.amazonaws.com</DomainName></Origin></Items></Origins>\
                         </DistributionConfig></Distribution>"
                    ))
                };
            }
            if url.ends_with("/distribution/E1") {
                return client::response().body(format!(
                    "<Distribution><Id>E1</Id><ARN>arn:aws:cloudfront::111122223333:distribution/E1</ARN>\
                     <Status>Deployed</Status><DomainName>{DISTRIBUTION}</DomainName></Distribution>"
                ));
            }
            if existing.listed.is_some() {
                return client::response().body(format!(
                    "<DistributionList><IsTruncated>false</IsTruncated><Items><DistributionSummary>\
                     <Id>E9</Id><ARN>arn:aws:cloudfront::111122223333:distribution/E9</ARN>\
                     <Status>Deployed</Status><DomainName>{DISTRIBUTION}</DomainName>\
                     <Aliases><Items><CNAME>cdn.example.com</CNAME></Items></Aliases>\
                     </DistributionSummary></Items></DistributionList>"
                ));
            }
            client::response().body("<DistributionList><Items></Items></DistributionList>")
        })
        .with(&format!("https://{BUCKET}.s3.amazonaws.com/*"), "")
        .with("https://route53.amazonaws.com/*", move |request: &Request| {
            let url = request.url().to_string();
            if request.method() == "POST" {
                "<ChangeResourceRecordSetsResponse><ChangeInfo><Id>/change/C1</Id><Status>PENDING</Status></ChangeInfo></ChangeResourceRecordSetsResponse>".to_owned()
            } else if url.contains("/rrset") {
                "<ListResourceRecordSetsResponse><ResourceRecordSets></ResourceRecordSets><IsTruncated>false</IsTruncated></ListResourceRecordSetsResponse>".to_owned()
            } else {
                format!(
                    "<ListHostedZonesResponse><HostedZones><HostedZone><Id>/hostedzone/ZPUBLIC</Id><Name>{}.</Name>\
                     <Config><PrivateZone>false</PrivateZone></Config></HostedZone></HostedZones>\
                     <IsTruncated>false</IsTruncated></ListHostedZonesResponse>",
                    existing.zone
                )
            }
        })
}

fn script() -> process::ProcessFake {
    process::fake()
        .with("sudo -n /opt/cwh3/bin/cwh3-site-env demo show", "APP_NAME=demo\n")
        .with(
            "sudo -n /opt/cwh3/bin/cwh3-site-env demo save *",
            "Saved the .env and restarted demo.\n",
        )
}

async fn site() -> laravel::Result<Site> {
    create!(Site {
        name: "demo",
        repository: "example/demo",
        domain: "www.example.com",
        port: 8101,
        setup_status: Some(SetupStatus::Succeeded),
        storage_bucket: Some(BUCKET.to_owned()),
        storage_status: Some(SetupStatus::Succeeded),
    })
    .await
}

async fn reload() -> laravel::Result<Site> {
    Site::query().filter(Site::name.eq("demo")).first_or_fail().await
}

async fn set_up(app: &Application, domain: &str) -> laravel::Result<Site> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    app.post("/sites/demo/cdn")
        .acting_as(&user)
        .form([("domain", domain)])
        .await
        .assert_redirect_to("/sites/demo/cdn");
    reload().await
}

fn sent(http: &client::HttpFake, needle: &str) -> bool {
    http.sent()
        .iter()
        .any(|request| String::from_utf8_lossy(request.body()).contains(needle))
}

#[laravel::test(app = app_with_aws)]
async fn the_cdn_gets_a_certificate_a_distribution_and_alias_records(app: Application) -> laravel::Result<()> {
    site().await?;
    let processes = script();
    let http = aws(Existing {
        zone: "example.com",
        domain_taken: false,
        listed: None,
    });

    let site = set_up(&app, "CDN.example.com").await?;

    assert_eq!(site.cdn_status, Some(SetupStatus::Succeeded), "{}", site.cdn_output);
    assert_eq!(site.cdn_domain.as_deref(), Some("cdn.example.com"));
    assert_eq!(site.cdn_certificate_arn.as_deref(), Some(CERTIFICATE));
    assert_eq!(site.cdn_distribution_id.as_deref(), Some("E1"));
    assert_eq!(site.cdn_distribution_domain.as_deref(), Some(DISTRIBUTION));
    http.assert_sent(|request| {
        request.header("x-amz-target") == Some("CertificateManager.RequestCertificate")
            && String::from_utf8_lossy(request.body()).contains(r#""Export":"DISABLED""#)
    });
    assert!(sent(&http, "<Name>_check.cdn.example.com.</Name><Type>CNAME</Type>"));
    assert!(sent(&http, "<OriginAccessControlId>OAC1</OriginAccessControlId>"));
    assert!(sent(&http, "<CNAME>cdn.example.com</CNAME>"));
    http.assert_sent(|request| {
        request.method() == "POST"
            && request.url().to_string().contains("/distribution?WithTags")
            && String::from_utf8_lossy(request.body())
                .contains("<Tag><Key>cwh3-console</Key><Value>console.example.com</Value></Tag>")
    });
    http.assert_sent(|request| {
        let body = String::from_utf8_lossy(request.body());
        request
            .url()
            .to_string()
            .contains(&format!("{BUCKET}.s3.amazonaws.com"))
            && body.contains(&format!("arn:aws:s3:::{BUCKET}/public/*"))
            && body.contains("distribution/E1")
    });
    for kind in ["A", "AAAA"] {
        assert!(
            sent(
                &http,
                &format!("<Name>cdn.example.com.</Name><Type>{kind}</Type><AliasTarget>")
            ),
            "no {kind} alias"
        );
    }
    processes.assert_ran_where(|process: &Invocation| {
        process
            .command()
            .starts_with("sudo -n /opt/cwh3/bin/cwh3-site-env demo save ")
            && process
                .input()
                .is_some_and(|input| input == b"APP_NAME=demo\nAWS_URL=https://cdn.example.com\n")
    });

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn a_domain_outside_route53_stops_at_the_certificate_record(app: Application) -> laravel::Result<()> {
    site().await?;
    let processes = script();
    let http = aws(Existing {
        zone: "example.net",
        domain_taken: false,
        listed: None,
    });

    let site = set_up(&app, "cdn.example.com").await?;

    assert_eq!(site.cdn_status, Some(SetupStatus::Failed));
    assert!(
        site.cdn_output
            .contains("Not finished yet: add that CNAME record (_check.cdn.example.com → _answer.acm-validations.aws)")
    );
    assert_eq!(site.cdn_certificate_arn.as_deref(), Some(CERTIFICATE));
    assert!(
        !http
            .sent()
            .iter()
            .any(|request| request.url().to_string().contains("cloudfront"))
    );
    assert!(!sent(&http, "<Action>CREATE</Action>"));
    processes.assert_nothing_ran();

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn a_domain_another_distribution_serves_stops_the_setup(app: Application) -> laravel::Result<()> {
    site().await?;
    let processes = script();
    let http = aws(Existing {
        zone: "example.com",
        domain_taken: true,
        listed: None,
    });

    let site = set_up(&app, "cdn.example.com").await?;

    assert_eq!(site.cdn_status, Some(SetupStatus::Failed));
    assert!(
        site.cdn_output
            .contains("Another CloudFront distribution, maybe in another AWS account, already serves cdn.example.com.")
    );
    assert!(
        !http
            .sent()
            .iter()
            .any(|request| request.url().to_string().contains("s3.amazonaws.com"))
    );
    assert!(!sent(&http, "<AliasTarget>"));
    processes.assert_nothing_ran();

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn a_distribution_this_console_made_is_used_again(app: Application) -> laravel::Result<()> {
    site().await?;
    let _processes = script();
    let http = aws(Existing {
        zone: "example.com",
        domain_taken: false,
        listed: Some(Owner::ThisConsole),
    });

    let site = set_up(&app, "cdn.example.com").await?;

    assert_eq!(site.cdn_status, Some(SetupStatus::Succeeded), "{}", site.cdn_output);
    assert_eq!(site.cdn_distribution_id.as_deref(), Some("E9"));
    assert!(
        !http.recorded().iter().any(|(request, _)| request.method() == "POST"
            && request
                .url()
                .split('?')
                .next()
                .is_some_and(|path| path.ends_with("/distribution"))),
        "made a second distribution"
    );

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn a_distribution_this_console_didnt_make_is_refused(app: Application) -> laravel::Result<()> {
    site().await?;
    let processes = script();
    let http = aws(Existing {
        zone: "example.com",
        domain_taken: false,
        listed: Some(Owner::Nobody),
    });

    let site = set_up(&app, "cdn.example.com").await?;

    assert_eq!(site.cdn_status, Some(SetupStatus::Failed));
    assert!(
        site.cdn_output.contains("this Console didn't make it"),
        "{}",
        site.cdn_output
    );
    assert_eq!(site.cdn_distribution_id, None);
    assert!(
        !http.recorded().iter().any(|(request, _)| request
            .url()
            .to_string()
            .contains(&format!("{BUCKET}.s3.amazonaws.com"))),
        "gave the distribution access to the bucket"
    );
    assert!(!sent(&http, "<AliasTarget>"), "pointed the domain at it");
    processes.assert_nothing_ran();

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn a_domain_of_a_site_cant_be_the_cdn(app: Application) -> laravel::Result<()> {
    site().await?;
    let http = client::fake();
    let user = User::factory().with_two_factor(SECRET).create().await?;

    app.post("/sites/demo/cdn")
        .acting_as(&user)
        .form([("domain", "www.example.com")])
        .await
        .assert_invalid_messages(&[("domain", "www.example.com is already a Domain of demo")]);
    app.post("/sites/demo/cdn")
        .acting_as(&user)
        .form([("domain", "console.example.com")])
        .await
        .assert_invalid_messages(&[("domain", "the Console's own domain")]);
    app.post("/sites/demo/cdn")
        .acting_as(&user)
        .form([("domain", "not a domain")])
        .await
        .assert_invalid_messages(&[("domain", "Enter a domain such as cdn.example.com.")]);

    let site = reload().await?;
    assert_eq!(site.cdn_domain, None);
    assert_eq!(site.cdn_status, None);
    http.assert_sent_count(0);

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn the_cdn_needs_storage_first(app: Application) -> laravel::Result<()> {
    create!(Site {
        name: "demo",
        repository: "example/demo",
        domain: "www.example.com",
        port: 8101,
        setup_status: Some(SetupStatus::Succeeded),
    })
    .await?;
    let processes = process::fake();
    let http = client::fake();
    let user = User::factory().with_two_factor(SECRET).create().await?;

    app.get("/sites/demo/cdn")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("sites/Cdn")
        .equals("can_use_cdn", false)
        .equals("can_use_storage", true)
        .equals("domain", "cdn.example.com");
    app.post("/sites/demo/cdn")
        .acting_as(&user)
        .form([("domain", "cdn.example.com")])
        .await
        .assert_redirect_to("/sites/demo/cdn");

    assert_eq!(reload().await?.cdn_status, None);
    http.assert_sent_count(0);
    processes.assert_nothing_ran();

    Ok(())
}

#[laravel::test(app = app_with_aws)]
async fn the_page_shows_when_the_cdn_is_live_and_can_clear_its_cache(app: Application) -> laravel::Result<()> {
    site().await?;
    let _processes = script();
    let http = aws(Existing {
        zone: "example.com",
        domain_taken: false,
        listed: None,
    });
    set_up(&app, "cdn.example.com").await?;
    let user = User::factory().with_two_factor("JBSWY3DPEHPK3PXQ").create().await?;

    app.get("/sites/demo/cdn")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("sites/Cdn")
        .equals("distribution_status", "Deployed")
        .equals("site.cdn_distribution_domain", DISTRIBUTION);
    app.post("/sites/demo/cdn/clear-cache")
        .acting_as(&user)
        .await
        .assert_redirect_to("/sites/demo/cdn")
        .assert_session_has(
            "status",
            "CloudFront is clearing its cached copies from all its locations (invalidation I123). \
             The next request for each file gets it from the bucket again.",
        );
    http.assert_sent(|request| {
        request.url().to_string().ends_with("/distribution/E1/invalidation")
            && String::from_utf8_lossy(request.body()).contains("<Path>/public/*</Path>")
    });

    Ok(())
}

fn app_without_aws() -> Application {
    app::testing::configure()
        .with_envs([("AWS_ACCESS_KEY_ID", ""), ("AWS_SECRET_ACCESS_KEY", "")])
        .create()
}

#[laravel::test(app = app_without_aws)]
async fn the_cdn_needs_the_consoles_aws_key(app: Application) -> laravel::Result<()> {
    site().await?;
    let processes = process::fake();
    let http = client::fake();
    let user = User::factory().with_two_factor(SECRET).create().await?;

    app.get("/sites/demo/cdn")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("sites/Cdn")
        .equals("is_configured", false);
    app.post("/sites/demo/cdn")
        .acting_as(&user)
        .form([("domain", "cdn.example.com")])
        .await
        .assert_redirect_to("/sites/demo/cdn");

    let site = reload().await?;
    assert_eq!(site.cdn_status, None);
    assert_eq!(site.cdn_domain, None);
    http.assert_sent_count(0);
    processes.assert_nothing_ran();

    Ok(())
}

#[laravel::test]
async fn the_console_has_no_cdn_page(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_two_factor(SECRET).create().await?;
    create!(Site {
        name: "console",
        repository: "example/console",
        domain: "console.example.com",
        port: 8001,
    })
    .await?;

    app.get("/sites/console/cdn").acting_as(&user).await.assert_not_found();
    app.post("/sites/console/cdn").acting_as(&user).await.assert_not_found();
    app.post("/sites/console/cdn/clear-cache")
        .acting_as(&user)
        .await
        .assert_not_found();

    Ok(())
}
