//! Looks up which packages of a Site have known security holes, from its lock file.
//!
//! PHP packages are looked up at Packagist, which is what `composer audit` asks: it lists a hole the
//! day a package's authors announce it, days before other lists do. Rust crates are looked up at
//! OSV, which carries the RustSec list that `cargo audit` reads. Only the names and versions of
//! packages that come from Packagist or crates.io are sent, never those of private packages.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use laravel::http::client;
use laravel::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::models::SiteKind;

const PACKAGIST_URL: &str = "https://packagist.org/api/security-advisories/";
const OSV_URL: &str = "https://api.osv.dev/v1";

/// OSV takes at most this many packages in one question.
const OSV_BATCH: usize = 1000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    pub name: String,
    pub version: String,
}

/// How bad a hole is, worst first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Critical,
    High,
    /// Nobody has rated it, so it counts as serious, as it does in the build workflow.
    Unrated,
    Medium,
    Low,
}

impl Severity {
    fn from_name(name: Option<&str>) -> Self {
        match name.unwrap_or_default().to_ascii_lowercase().as_str() {
            "critical" => Self::Critical,
            "high" => Self::High,
            "medium" | "moderate" => Self::Medium,
            "low" => Self::Low,
            _ => Self::Unrated,
        }
    }

    pub fn is_serious(self) -> bool {
        self <= Self::Unrated
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Advisory {
    pub title: String,
    pub url: Option<String>,
    pub severity: Severity,
}

/// A package in use with at least one known hole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnsafePackage {
    pub name: String,
    pub version: String,
    /// The first version with none of these holes, when there is one and the advisories say which.
    pub fixed_in: Option<String>,
    /// Worst first.
    pub advisories: Vec<Advisory>,
}

impl UnsafePackage {
    pub fn is_serious(&self) -> bool {
        self.advisories.iter().any(|advisory| advisory.severity.is_serious())
    }

    fn worst(&self) -> Option<Severity> {
        self.advisories.first().map(|advisory| advisory.severity)
    }
}

/// The file that names the exact version of every package a Site uses.
pub fn lock_file(kind: SiteKind) -> &'static str {
    match kind {
        SiteKind::Php => "composer.lock",
        SiteKind::Rust => "Cargo.lock",
    }
}

/// The file in which an app lists the advisories its owner accepts.
pub fn settings_file(kind: SiteKind) -> &'static str {
    match kind {
        SiteKind::Php => "composer.json",
        SiteKind::Rust => ".cargo/audit.toml",
    }
}

/// The packages in `lock` with known holes, worst first, leaving out the advisories that `settings`
/// accepts.
pub async fn unsafe_packages(
    kind: SiteKind,
    lock: &str,
    settings: Option<&str>,
) -> laravel::Result<Vec<UnsafePackage>> {
    let settings = settings.unwrap_or_default();
    let mut found = match kind {
        SiteKind::Php => php(&composer_packages(lock)?, &accepted_by_composer(settings)).await?,
        SiteKind::Rust => rust(&cargo_packages(lock), &accepted_by_cargo(settings)).await?,
    };
    found.sort_by(|a, b| a.worst().cmp(&b.worst()).then_with(|| a.name.cmp(&b.name)));

    Ok(found)
}

/// One advisory that holds for a package's version.
struct Match {
    advisory: Advisory,
    fixed_in: Option<String>,
}

fn unsafe_package(package: &Package, mut matches: Vec<Match>) -> Option<UnsafePackage> {
    if matches.is_empty() {
        return None;
    }
    matches.sort_by_key(|found| found.advisory.severity);
    let fixes: Option<Vec<&String>> = matches.iter().map(|found| found.fixed_in.as_ref()).collect();

    Some(UnsafePackage {
        name: package.name.clone(),
        version: package.version.clone(),
        fixed_in: fixes.and_then(|fixes| {
            fixes
                .into_iter()
                .max_by(|a, b| Version::parse(a).cmp(&Version::parse(b)))
                .cloned()
        }),
        advisories: matches.into_iter().map(|found| found.advisory).collect(),
    })
}

/// The packages a PHP Site runs with, without its dev packages, as the Build leaves those out.
fn composer_packages(lock: &str) -> laravel::Result<Vec<Package>> {
    #[derive(Deserialize)]
    struct Lock {
        packages: Vec<Locked>,
    }
    #[derive(Deserialize)]
    struct Locked {
        name: String,
        version: String,
        #[serde(default, rename = "notification-url")]
        notification_url: Option<String>,
    }
    let lock: Lock = serde_json::from_str(lock).map_err(|_| laravel::Error::msg("composer.lock can't be read."))?;

    Ok(lock
        .packages
        .into_iter()
        // Only Packagist's own packages have its address here.
        .filter(|package| {
            package
                .notification_url
                .as_deref()
                .is_some_and(|url| url.starts_with("https://packagist.org/"))
        })
        .map(|package| Package {
            name: package.name,
            version: package.version,
        })
        .collect())
}

/// The crates in a `Cargo.lock` that come from crates.io.
fn cargo_packages(lock: &str) -> Vec<Package> {
    lock.split("[[package]]")
        .skip(1)
        .filter_map(|block| {
            let value = |key: &str| {
                block
                    .lines()
                    .find_map(|line| line.strip_prefix(key)?.strip_prefix(" = \"")?.strip_suffix('"'))
            };
            let is_public = matches!(
                value("source")?,
                "registry+https://github.com/rust-lang/crates.io-index" | "sparse+https://index.crates.io/"
            );
            is_public.then_some(Package {
                name: value("name")?.to_owned(),
                version: value("version")?.to_owned(),
            })
        })
        .collect()
}

/// The IDs or package names under `config.audit.ignore`, a list or an object with reasons.
fn accepted_by_composer(composer: &str) -> BTreeSet<String> {
    let composer: Value = serde_json::from_str(composer).unwrap_or_default();
    match &composer["config"]["audit"]["ignore"] {
        Value::Array(ids) => ids.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
        Value::Object(ids) => ids.keys().cloned().collect(),
        _ => BTreeSet::new(),
    }
}

/// The advisory IDs in `.cargo/audit.toml`, which has them nowhere but in its `ignore` list.
fn accepted_by_cargo(settings: &str) -> BTreeSet<String> {
    settings
        .lines()
        .filter_map(|line| line.split('#').next())
        .flat_map(|line| line.split('"').skip(1).step_by(2))
        .filter(|id| {
            ["RUSTSEC-", "GHSA-", "CVE-"]
                .iter()
                .any(|prefix| id.starts_with(prefix))
        })
        .map(str::to_owned)
        .collect()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PackagistAdvisory {
    advisory_id: String,
    package_name: String,
    #[serde(default)]
    remote_id: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    link: Option<String>,
    #[serde(default)]
    cve: Option<String>,
    affected_versions: String,
    #[serde(default)]
    sources: Vec<PackagistSource>,
    #[serde(default)]
    severity: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PackagistSource {
    remote_id: String,
}

impl PackagistAdvisory {
    fn is_accepted(&self, accepted: &BTreeSet<String>) -> bool {
        [Some(&self.advisory_id), Some(&self.package_name)]
            .into_iter()
            .chain([self.remote_id.as_ref(), self.cve.as_ref()])
            .flatten()
            .chain(self.sources.iter().map(|source| &source.remote_id))
            .any(|id| accepted.contains(id))
    }
}

async fn php(packages: &[Package], accepted: &BTreeSet<String>) -> laravel::Result<Vec<UnsafePackage>> {
    if packages.is_empty() {
        return Ok(Vec::new());
    }
    let form: Vec<(&str, &str)> = packages
        .iter()
        .map(|package| ("packages[]", package.name.as_str()))
        .collect();
    let answer: Value = client::post(PACKAGIST_URL)
        .header("user-agent", "cwh3-console")
        .timeout(30.seconds())
        .form(form)
        .await?
        .ensure_successful()?
        .json()?;
    // PHP writes an empty object as a list.
    let advisories: BTreeMap<String, Vec<PackagistAdvisory>> = match &answer["advisories"] {
        Value::Array(none) if none.is_empty() => BTreeMap::new(),
        advisories => serde_json::from_value(advisories.clone())?,
    };

    Ok(packages
        .iter()
        .filter_map(|package| {
            let version = Version::parse(&package.version)?;
            let matches = advisories
                .get(&package.name)?
                .iter()
                .filter(|advisory| !advisory.is_accepted(accepted))
                .filter_map(|advisory| {
                    let range = matching_range(&advisory.affected_versions, &version)?;
                    Some(Match {
                        advisory: Advisory {
                            title: advisory.title.clone().unwrap_or_else(|| advisory.advisory_id.clone()),
                            url: advisory.link.clone().filter(|link| link.starts_with("https://")),
                            severity: Severity::from_name(advisory.severity.as_deref()),
                        },
                        fixed_in: range.below,
                    })
                })
                .collect();
            unsafe_package(package, matches)
        })
        .collect())
}

/// A hole as OSV describes it.
#[derive(Debug, Clone, Deserialize)]
struct OsvAdvisory {
    id: String,
    #[serde(default)]
    aliases: Vec<String>,
    #[serde(default)]
    summary: Option<String>,
    #[serde(default)]
    withdrawn: Option<String>,
    #[serde(default)]
    affected: Vec<Value>,
    #[serde(default)]
    database_specific: Value,
}

impl OsvAdvisory {
    fn names(&self) -> impl Iterator<Item = &String> {
        std::iter::once(&self.id).chain(&self.aliases)
    }

    fn is_same_as(&self, other: &Self) -> bool {
        self.names().any(|name| other.names().any(|other| name == other))
    }

    /// RustSec also lists crates that are only unmaintained, which is no hole in itself.
    fn is_only_a_notice(&self) -> bool {
        self.affected
            .iter()
            .any(|affected| affected["database_specific"]["informational"].is_string())
    }

    fn severity(&self) -> Severity {
        if self.is_only_a_notice() {
            return Severity::Low;
        }
        Severity::from_name(self.database_specific["severity"].as_str())
    }

    fn url(&self) -> String {
        if self.id.starts_with("RUSTSEC-") {
            format!("https://rustsec.org/advisories/{}.html", self.id)
        } else {
            format!("https://osv.dev/vulnerability/{}", self.id)
        }
    }

    /// The version that ends the range `version` is in.
    fn fixed_in(&self, name: &str, version: &str) -> Option<String> {
        let version = Version::parse(version)?;
        self.affected
            .iter()
            .filter(|affected| affected["package"]["name"] == name)
            .filter_map(|affected| affected["ranges"].as_array())
            .flatten()
            .filter_map(|range| range["events"].as_array())
            .flatten()
            .filter_map(|event| event["fixed"].as_str())
            .filter_map(|fixed| Some((Version::parse(fixed)?, fixed)))
            .filter(|(fixed, _)| *fixed > version)
            .min_by(|a, b| a.0.cmp(&b.0))
            .map(|(_, fixed)| fixed.to_owned())
    }
}

async fn rust(packages: &[Package], accepted: &BTreeSet<String>) -> laravel::Result<Vec<UnsafePackage>> {
    #[derive(Deserialize)]
    struct Batch {
        results: Vec<Found>,
    }
    #[derive(Deserialize)]
    struct Found {
        #[serde(default)]
        vulns: Vec<Id>,
    }
    #[derive(Deserialize)]
    struct Id {
        id: String,
    }

    let mut found: Vec<(&Package, Vec<String>)> = Vec::new();
    for batch in packages.chunks(OSV_BATCH) {
        let queries: Vec<Value> = batch
            .iter()
            .map(|package| {
                json!({
                    "package": { "name": package.name, "ecosystem": "crates.io" },
                    "version": package.version,
                })
            })
            .collect();
        let answer: Batch = client::post(format!("{OSV_URL}/querybatch"))
            .header("user-agent", "cwh3-console")
            .timeout(30.seconds())
            .json(json!({ "queries": queries }))
            .await?
            .ensure_successful()?
            .json()?;
        // Answers come in the order of the questions.
        if answer.results.len() != batch.len() {
            return Err(laravel::Error::msg("OSV didn't answer for every package."));
        }
        found.extend(
            batch
                .iter()
                .zip(answer.results)
                .filter(|(_, found)| !found.vulns.is_empty())
                .map(|(package, found)| (package, found.vulns.into_iter().map(|vuln| vuln.id).collect())),
        );
    }

    let mut advisories: BTreeMap<String, OsvAdvisory> = BTreeMap::new();
    for id in found.iter().flat_map(|(_, ids)| ids) {
        if !advisories.contains_key(id) {
            let advisory = client::get(format!("{OSV_URL}/vulns/{id}"))
                .header("user-agent", "cwh3-console")
                .timeout(30.seconds())
                .await?
                .ensure_successful()?
                .json()?;
            advisories.insert(id.clone(), advisory);
        }
    }

    Ok(found
        .into_iter()
        .filter_map(|(package, ids)| {
            let advisories = ids.iter().filter_map(|id| advisories.get(id)).cloned().collect();
            unsafe_package(package, crate_matches(package, advisories, accepted))
        })
        .collect())
}

/// Puts together the entries that different lists have for the same hole.
fn crate_matches(package: &Package, advisories: Vec<OsvAdvisory>, accepted: &BTreeSet<String>) -> Vec<Match> {
    let mut holes: Vec<Vec<OsvAdvisory>> = Vec::new();
    for advisory in advisories.into_iter().filter(|advisory| advisory.withdrawn.is_none()) {
        match holes
            .iter_mut()
            .find(|entries| entries.iter().any(|entry| entry.is_same_as(&advisory)))
        {
            Some(entries) => entries.push(advisory),
            None => holes.push(vec![advisory]),
        }
    }

    holes
        .into_iter()
        .filter(|entries| {
            !entries
                .iter()
                .flat_map(OsvAdvisory::names)
                .any(|name| accepted.contains(name))
        })
        .filter_map(|entries| {
            let rated = entries
                .iter()
                .map(OsvAdvisory::severity)
                .filter(|severity| *severity != Severity::Unrated)
                .min();
            let told = entries
                .iter()
                .find(|entry| entry.id.starts_with("RUSTSEC-"))
                .or(entries.first())?;
            Some(Match {
                advisory: Advisory {
                    title: told.summary.clone().unwrap_or_else(|| told.id.clone()),
                    url: Some(told.url()),
                    severity: rated.unwrap_or(Severity::Unrated),
                },
                fixed_in: entries
                    .iter()
                    .find_map(|entry| entry.fixed_in(&package.name, &package.version)),
            })
        })
        .collect()
}

/// A version as Composer orders them: `1.2` equals `1.2.0`, and `-dev`, `-alpha`, `-beta` and
/// `-RC` come before the version itself, `-p1` after it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Version {
    numbers: [u64; 4],
    stability: Stability,
    /// The number after the stability, such as 2 in `-beta.2`.
    iteration: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Stability {
    Dev,
    Alpha,
    Beta,
    Candidate,
    Stable,
    Patch,
}

impl Version {
    /// `None` for a branch, such as `dev-main`, which has no place in the order.
    fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let text = text.strip_prefix(['v', 'V']).unwrap_or(text);
        let text = text.split('+').next().unwrap_or_default();
        let end = text
            .find(|character: char| !character.is_ascii_digit() && character != '.')
            .unwrap_or(text.len());
        let (numbers, suffix) = text.split_at(end);

        let mut parsed = [0; 4];
        let parts: Vec<&str> = numbers.trim_end_matches('.').split('.').collect();
        if parts.len() > parsed.len() {
            return None;
        }
        for (place, part) in parsed.iter_mut().zip(parts) {
            *place = part.parse().ok()?;
        }

        let suffix = suffix.trim_start_matches(['-', '_', '.']).to_ascii_lowercase();
        let end = suffix
            .find(|character: char| !character.is_ascii_alphabetic())
            .unwrap_or(suffix.len());
        let (word, rest) = suffix.split_at(end);
        let stability = match word {
            "dev" => Stability::Dev,
            "alpha" | "a" => Stability::Alpha,
            "beta" | "b" => Stability::Beta,
            "rc" => Stability::Candidate,
            "" | "stable" => Stability::Stable,
            "patch" | "pl" | "p" => Stability::Patch,
            _ => return None,
        };
        let iteration: String = rest
            .trim_start_matches(['-', '.'])
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();

        Some(Self {
            numbers: parsed,
            stability,
            iteration: iteration.parse().unwrap_or(0),
        })
    }
}

/// The part of a constraint that a version is in.
#[derive(Debug, PartialEq)]
struct Range {
    /// The version the range ends just below, which is the first without the hole.
    below: Option<String>,
}

/// The part of `constraint`, such as `>=3.0,<3.5|>=4.0,<4.1`, that `version` is in.
fn matching_range(constraint: &str, version: &Version) -> Option<Range> {
    constraint
        .split('|')
        .map(str::trim)
        .filter(|range| !range.is_empty())
        .find_map(|range| {
            let bounds = bounds(range).or_else(|| {
                tracing::warn!(range, "an advisory's versions can't be read, so it isn't counted");
                None
            })?;
            bounds.iter().all(|bound| bound.holds(version)).then(|| Range {
                below: bounds
                    .iter()
                    .find(|bound| bound.operator == "<")
                    .map(|bound| bound.version.trim_start_matches(['v', 'V']).to_owned()),
            })
        })
}

struct Bound<'a> {
    operator: &'a str,
    version: &'a str,
    parsed: Version,
}

impl Bound<'_> {
    fn holds(&self, version: &Version) -> bool {
        let order = version.cmp(&self.parsed);
        match self.operator {
            "<" => order == Ordering::Less,
            "<=" => order != Ordering::Greater,
            ">" => order == Ordering::Greater,
            ">=" => order != Ordering::Less,
            "!=" => order != Ordering::Equal,
            _ => order == Ordering::Equal,
        }
    }
}

/// The bounds of one range, which all have to hold. `None` when one of them can't be read.
fn bounds(range: &str) -> Option<Vec<Bound<'_>>> {
    if range == "*" {
        return Some(Vec::new());
    }
    if let Some((from, to)) = range.split_once(" - ") {
        return Some(vec![bound(">=", from)?, bound("<=", to)?]);
    }

    let mut bounds = Vec::new();
    let mut rest = range;
    loop {
        rest = rest.trim_start_matches([',', ' ']);
        if rest.is_empty() {
            return Some(bounds);
        }
        let operator = [">=", "<=", "!=", "==", "<", ">", "="]
            .into_iter()
            .find(|operator| rest.starts_with(operator))
            .unwrap_or_default();
        let after = rest[operator.len()..].trim_start();
        let end = after.find([',', ' ']).unwrap_or(after.len());
        bounds.push(bound(operator, &after[..end])?);
        rest = &after[end..];
    }
}

fn bound<'a>(operator: &'a str, version: &'a str) -> Option<Bound<'a>> {
    let version = version.trim();
    let mut parsed = Version::parse(version)?;
    // As in Composer: `<2.0` leaves out 2.0's own betas, and `>=2.0` takes them in.
    if matches!(operator, "<" | ">=") && parsed.stability == Stability::Stable {
        parsed.stability = Stability::Dev;
    }

    Some(Bound {
        operator,
        version,
        parsed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(text: &str) -> Version {
        Version::parse(text).unwrap_or_else(|| panic!("{text} can't be read"))
    }

    fn is_affected(constraint: &str, installed: &str) -> bool {
        matching_range(constraint, &version(installed)).is_some()
    }

    #[test]
    fn versions_are_ordered_as_composer_orders_them() {
        let ordered = [
            "1.0.0-dev",
            "v1.0.0-alpha.2",
            "1.0.0-beta1",
            "1.0.0-beta.10",
            "1.0-RC1",
            "1.0.0",
            "1.0.0-p1",
            "1.0.1",
            "v1.10.0",
        ];
        for pair in ordered.windows(2) {
            assert!(version(pair[0]) < version(pair[1]), "{} < {}", pair[0], pair[1]);
        }
        assert_eq!(version("v2.1"), version("2.1.0"));
        assert_eq!(Version::parse("dev-main"), None);
    }

    #[test]
    fn an_advisorys_versions_say_whether_a_package_has_the_hole() {
        let livewire = ">=3.7.4,<3.8.12|>=4.0.0,<4.4.9";
        assert!(is_affected(livewire, "v4.4.8"));
        assert!(!is_affected(livewire, "v4.4.9"));
        assert!(!is_affected(livewire, "v3.7.3"));
        assert!(!is_affected("<4.0.0", "4.0.0-beta1"));
        assert!(is_affected(">=4.0.0", "4.0.0-beta1"));
        assert!(is_affected("<=4.0.5", "4.0.5"));
        assert!(is_affected(">= 1.0 < 1.2", "1.1"));
        assert!(is_affected("1.0.0 - 1.2.0", "1.2.0"));
        assert!(is_affected("*", "9.9"));
        assert!(is_affected("=1.2.3|1.2.5", "1.2.5"));
        assert!(!is_affected("something else", "1.0"));

        let fixed = |constraint: &str| matching_range(constraint, &version("4.4.8")).and_then(|range| range.below);
        assert_eq!(fixed(livewire).as_deref(), Some("4.4.9"));
        assert_eq!(fixed("<=4.4.8"), None);
    }

    #[test]
    fn only_public_packages_are_read_from_lock_files() {
        let composer = r#"{"packages": [
            {"name": "livewire/livewire", "version": "v4.4.13", "notification-url": "https://packagist.org/downloads/"},
            {"name": "acme/secret", "version": "1.0.0"}
        ], "packages-dev": [
            {"name": "pestphp/pest", "version": "v5.0.0", "notification-url": "https://packagist.org/downloads/"}
        ]}"#;
        let cargo = "version = 4\n\n[[package]]\nname = \"app\"\nversion = \"0.1.0\"\ndependencies = [\n \"ring\",\n]\n\n\
             [[package]]\nname = \"ring\"\nversion = \"0.17.14\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n\n\
             [[package]]\nname = \"secret\"\nversion = \"1.0.0\"\nsource = \"git+https://github.com/acme/secret#abc\"\n";

        let names = |packages: Vec<Package>| -> Vec<String> { packages.into_iter().map(|found| found.name).collect() };
        assert_eq!(names(composer_packages(composer).unwrap()), ["livewire/livewire"]);
        assert_eq!(names(cargo_packages(cargo)), ["ring"]);
        assert!(composer_packages("<<<<<<< HEAD").is_err());
    }

    #[test]
    fn reads_the_advisories_an_app_accepts() {
        assert!(accepted_by_composer(r#"{"config":{"audit":{"ignore":["PKSA-1"]}}}"#).contains("PKSA-1"));
        assert!(accepted_by_composer(r#"{"config":{"audit":{"ignore":{"CVE-1":"No fix"}}}}"#).contains("CVE-1"));
        assert!(accepted_by_composer("").is_empty());
        assert_eq!(
            accepted_by_cargo(
                "[advisories]\nignore = [\n    # \"RUSTSEC-2026-0001\"\n    \"RUSTSEC-2026-0543\", # why\n]\n"
            ),
            BTreeSet::from(["RUSTSEC-2026-0543".to_owned()])
        );
    }

    #[test]
    fn two_lists_entries_for_one_hole_are_counted_once() {
        let advisory = |value: Value| serde_json::from_value::<OsvAdvisory>(value).unwrap();
        let ranges = json!([{ "events": [{ "introduced": "0.0.0-0" }, { "fixed": "1.2.0" }] }]);
        let entries = vec![
            advisory(json!({
                "id": "GHSA-aaaa", "aliases": ["CVE-2026-1"], "summary": "Overflow",
                "database_specific": { "severity": "MODERATE" },
                "affected": [{ "package": { "name": "tiny" }, "ranges": ranges }],
            })),
            advisory(json!({ "id": "RUSTSEC-2026-0001", "aliases": ["CVE-2026-1"], "summary": "Overflow in tiny" })),
            advisory(json!({
                "id": "RUSTSEC-2026-0002", "summary": "tiny is unmaintained",
                "affected": [{ "database_specific": { "informational": "unmaintained" } }],
            })),
            advisory(json!({ "id": "RUSTSEC-2026-0003", "withdrawn": "2026-12-01T00:00:00Z" })),
        ];
        let package = Package {
            name: "tiny".to_owned(),
            version: "1.1.0".to_owned(),
        };

        let matches = crate_matches(&package, entries.clone(), &BTreeSet::new());
        assert_eq!(matches.len(), 2);
        assert_eq!(matches[0].advisory.title, "Overflow in tiny");
        assert_eq!(matches[0].advisory.severity, Severity::Medium);
        assert_eq!(matches[0].fixed_in.as_deref(), Some("1.2.0"));
        assert_eq!(matches[1].advisory.severity, Severity::Low);

        let accepted = BTreeSet::from(["CVE-2026-1".to_owned()]);
        assert_eq!(crate_matches(&package, entries, &accepted).len(), 1);
    }
}
