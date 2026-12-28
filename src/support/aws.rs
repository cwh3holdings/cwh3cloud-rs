//! Signed requests to the few AWS APIs the Console calls itself (Route 53, IAM, STS, S3, SES, ACM and CloudFront), with
//! AWS Signature Version 4. The Console's own key comes from its `.env`; without one, every
//! AWS feature is skipped.
//!
//! See <https://docs.aws.amazon.com/IAM/latest/UserGuide/reference_sigv.html>.

use laravel::http::client;
use laravel::prelude::*;
use laravel::time::Timestamp;
use sha2::{Digest, Sha256};

use crate::config::services::Aws as AwsConfig;

/// Every AWS resource the Console makes lives in this region, as the Shared Server does.
pub const REGION: &str = "us-east-1";

/// The Console's AWS key.
#[derive(Debug, Clone)]
pub struct Aws {
    key: String,
    secret: String,
}

/// Why AWS didn't do what was asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// AWS's error code, such as `EntityAlreadyExists`, when it answered with one.
    pub code: Option<String>,
    pub message: String,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

/// One request to an AWS API.
#[derive(Debug, Clone)]
pub struct Request<'a> {
    /// The service name used in signing, such as `iam` or `s3`.
    pub service: &'a str,
    /// The service's display name, for error messages, such as `IAM`.
    pub name: &'a str,
    pub host: String,
    pub method: &'a str,
    pub path: String,
    pub query: Vec<(String, String)>,
    /// Extra headers to send and sign, with lower-case names.
    pub headers: Vec<(String, String)>,
    pub body: String,
    pub content_type: &'a str,
}

impl<'a> Request<'a> {
    pub fn new(
        service: &'a str,
        name: &'a str,
        host: impl Into<String>,
        method: &'a str,
        path: impl Into<String>,
    ) -> Self {
        Self {
            service,
            name,
            host: host.into(),
            method,
            path: path.into(),
            query: Vec::new(),
            headers: Vec::new(),
            body: String::new(),
            content_type: "application/xml",
        }
    }

    pub fn query(mut self, name: &str, value: &str) -> Self {
        self.query.push((name.to_owned(), value.to_owned()));
        self
    }

    pub fn header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.push((name.to_ascii_lowercase(), value.into()));
        self
    }

    pub fn body(mut self, body: impl Into<String>, content_type: &'a str) -> Self {
        self.body = body.into();
        self.content_type = content_type;
        self
    }
}

impl Aws {
    /// The Console's key, or `None` when its `.env` has none.
    pub fn from_config() -> Option<Self> {
        let config = laravel::config();
        let aws = config.section::<AwsConfig>();
        let key = aws.key.clone().filter(|key| !key.is_empty())?;
        let secret = aws.secret.clone().filter(|secret| !secret.is_empty())?;
        Some(Self { key, secret })
    }

    /// A key other than the Console's own.
    pub fn with_key(key: String, secret: String) -> Self {
        Self { key, secret }
    }

    /// Sends a signed request and returns the response body, or AWS's reason it refused.
    pub async fn send(&self, request: Request<'_>) -> Result<String, Refusal> {
        self.send_for_version(request).await.map(|(body, _)| body)
    }

    /// Sends a signed request and returns the response body with its `ETag`, the version that
    /// CloudFront wants back as `If-Match` before it changes or deletes something.
    pub async fn send_for_version(&self, request: Request<'_>) -> Result<(String, Option<String>), Refusal> {
        let amz_date = Timestamp::now().format("%Y%m%dT%H%M%SZ").to_string();
        let query = canonical_query(&request.query);
        let mut headers = request.headers.clone();
        headers.push(("host".to_owned(), request.host.clone()));
        headers.push(("x-amz-date".to_owned(), amz_date.clone()));
        if request.service == "s3" {
            headers.push((
                "x-amz-content-sha256".to_owned(),
                hex(&Sha256::digest(request.body.as_bytes())),
            ));
        }
        let authorization = authorization(
            &self.key,
            &self.secret,
            request.service,
            &Signed {
                method: request.method,
                path: &request.path,
                query: &query,
                headers: &headers,
                body: &request.body,
            },
            &amz_date,
        );

        let url = if query.is_empty() {
            format!("https://{}{}", request.host, request.path)
        } else {
            format!("https://{}{}?{query}", request.host, request.path)
        };
        let mut pending = match request.method {
            "POST" => client::post(url),
            "PUT" => client::put(url),
            "DELETE" => client::delete(url),
            _ => client::get(url),
        };
        if !request.body.is_empty() {
            pending = pending.body(request.body.clone(), request.content_type);
        }
        for (name, value) in headers.iter().filter(|(name, _)| name != "host") {
            pending = pending.header(name, value);
        }
        let response = pending
            .header("authorization", authorization)
            .await
            .map_err(|error| Refusal {
                code: None,
                message: format!("{} couldn't be reached: {error}", request.name),
            })?;
        let text = response.text().into_owned();
        if response.status().is_success() {
            let version = response.header("etag").map(str::to_owned);
            return Ok((text, version));
        }
        // XML APIs (IAM, S3, Route 53, CloudFront) put the code and message in the body; JSON ones (SES, ACM) put
        // the code in a header, sometimes followed by ":" and a link, and the message in the body.
        let json: Option<serde_json::Value> = serde_json::from_str(&text).ok();
        let code = first(&text, "Code").map(unescape).or_else(|| {
            response
                .header("x-amzn-errortype")
                .and_then(|kind| kind.split(':').next())
                .filter(|kind| !kind.is_empty())
                .map(str::to_owned)
        });
        // JSON 1.1 APIs (ACM) may only name it in the body, as `__type`, after a namespace and "#".
        let code = code.or_else(|| {
            json.as_ref()
                .and_then(|json| json.get("__type"))
                .and_then(|kind| kind.as_str())
                .and_then(|kind| kind.rsplit('#').next())
                .filter(|kind| !kind.is_empty())
                .map(str::to_owned)
        });
        let reason = first(&text, "Message")
            .map(unescape)
            .or_else(|| {
                json.as_ref().and_then(|json| {
                    json.get("message")
                        .or_else(|| json.get("Message"))
                        .and_then(|message| message.as_str())
                        .map(str::to_owned)
                })
            })
            .or_else(|| code.clone())
            .unwrap_or_else(|| response.status().to_string());
        tracing::error!(service = request.service, status = %response.status(), ?code, %reason, "AWS refused a request");
        Err(Refusal {
            code,
            message: format!("{} refused the request: {reason}", request.name),
        })
    }
}

/// Lets someone else ask AWS which account a key belongs to, without giving them the key.
#[derive(Debug, Clone)]
pub struct IdentityProof {
    pub authorization: String,
    pub amz_date: String,
}

impl Aws {
    /// Signs an `sts:GetCallerIdentity` request without sending it. Whoever gets the signature can
    /// do nothing with it but send that one request, within 15 minutes and with these exact extra
    /// headers (lower-case names), which say who it is meant for.
    pub fn identity_proof(&self, extra_headers: &[(&str, &str)]) -> IdentityProof {
        let amz_date = Timestamp::now().format("%Y%m%dT%H%M%SZ").to_string();
        let mut headers = vec![
            ("host".to_owned(), format!("sts.{REGION}.amazonaws.com")),
            ("x-amz-date".to_owned(), amz_date.clone()),
        ];
        headers.extend(
            extra_headers
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned())),
        );
        let authorization = authorization(
            &self.key,
            &self.secret,
            "sts",
            &Signed {
                method: "POST",
                path: "/",
                query: "",
                headers: &headers,
                body: "Action=GetCallerIdentity&Version=2011-06-15",
            },
            &amz_date,
        );

        IdentityProof {
            authorization,
            amz_date,
        }
    }
}

struct Signed<'a> {
    method: &'a str,
    path: &'a str,
    /// Already encoded and sorted.
    query: &'a str,
    /// Every signed header, with lower-case names.
    headers: &'a [(String, String)],
    body: &'a str,
}

/// An AWS Signature Version 4 `Authorization` header.
fn authorization(key: &str, secret: &str, service: &str, request: &Signed<'_>, amz_date: &str) -> String {
    let date = &amz_date[..8];
    let mut headers: Vec<(&str, &str)> = request
        .headers
        .iter()
        .map(|(name, value)| (name.as_str(), value.trim()))
        .collect();
    headers.sort();
    let canonical_headers: String = headers
        .iter()
        .map(|(name, value)| format!("{name}:{value}\n"))
        .collect();
    let signed_headers = headers.iter().map(|(name, _)| *name).collect::<Vec<_>>().join(";");
    let canonical = format!(
        "{}\n{}\n{}\n{canonical_headers}\n{signed_headers}\n{}",
        request.method,
        request.path,
        request.query,
        hex(&Sha256::digest(request.body.as_bytes())),
    );
    let scope = format!("{date}/{REGION}/{service}/aws4_request");
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
        hex(&Sha256::digest(canonical.as_bytes()))
    );
    let mut signing_key = hmac(format!("AWS4{secret}").as_bytes(), date.as_bytes());
    for part in [REGION, service, "aws4_request"] {
        signing_key = hmac(&signing_key, part.as_bytes());
    }
    let signature = hex(&hmac(&signing_key, string_to_sign.as_bytes()));
    format!("AWS4-HMAC-SHA256 Credential={key}/{scope}, SignedHeaders={signed_headers}, Signature={signature}")
}

fn canonical_query(query: &[(String, String)]) -> String {
    let mut sorted: Vec<(String, String)> = query.iter().map(|(k, v)| (encode(k), encode(v))).collect();
    sorted.sort();
    sorted
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&")
}

/// A form body for AWS's query APIs (IAM and STS), encoded as AWS signs it.
pub fn form(fields: &[(&str, &str)]) -> String {
    fields
        .iter()
        .map(|(name, value)| format!("{}={}", encode(name), encode(value)))
        .collect::<Vec<_>>()
        .join("&")
}

/// HMAC-SHA256 (RFC 2104).
pub(crate) fn hmac(key: &[u8], message: &[u8]) -> Vec<u8> {
    const BLOCK: usize = 64;
    let mut block = [0u8; BLOCK];
    if key.len() > BLOCK {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(block.map(|byte| byte ^ 0x36));
    inner.update(message);
    let mut outer = Sha256::new();
    outer.update(block.map(|byte| byte ^ 0x5c));
    outer.update(inner.finalize());
    outer.finalize().to_vec()
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Percent-encodes everything but AWS's unreserved characters.
pub(crate) fn encode(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (byte as char).to_string(),
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

/// Undoes percent-encoding, as IAM uses for the policy documents it returns.
pub(crate) fn decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let byte = (bytes[at] == b'%')
            .then(|| value.get(at + 1..at + 3))
            .flatten()
            .and_then(|digits| u8::from_str_radix(digits, 16).ok());
        decoded.push(byte.unwrap_or(bytes[at]));
        at += if byte.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

/// Escapes text for an XML body.
pub(crate) fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// The text inside every `<tag>…</tag>`, which must not nest.
pub(crate) fn blocks<'a>(xml: &'a str, tag: &str) -> Vec<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let mut found = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find(&open) {
        let after = &rest[start + open.len()..];
        let Some(end) = after.find(&close) else { break };
        found.push(&after[..end]);
        rest = &after[end + close.len()..];
    }
    found
}

pub(crate) fn first<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    blocks(xml, tag).into_iter().next()
}

pub(crate) fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY";

    #[test]
    fn hmac_matches_rfc_4231() {
        // Test case 2.
        assert_eq!(
            hex(&hmac(b"Jefe", b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn signing_keys_match_aws_documentation() {
        let mut key = hmac(format!("AWS4{SECRET}").as_bytes(), b"20120215");
        for part in ["us-east-1", "iam", "aws4_request"] {
            key = hmac(&key, part.as_bytes());
        }
        assert_eq!(
            hex(&key),
            "f4780e2d9f65fa895f9c67b32ce1baf0b0d8a43505a000a1a9e090d414db404d"
        );
    }

    #[test]
    fn requests_are_signed_as_the_aws_test_suite_expects() {
        // The "get-vanilla" case from AWS's Signature Version 4 test suite.
        let headers = vec![
            ("host".to_owned(), "example.amazonaws.com".to_owned()),
            ("x-amz-date".to_owned(), "20150830T123600Z".to_owned()),
        ];
        let header = authorization(
            "AKIDEXAMPLE",
            SECRET,
            "service",
            &Signed {
                method: "GET",
                path: "/",
                query: "",
                headers: &headers,
                body: "",
            },
            "20150830T123600Z",
        );
        assert_eq!(
            header,
            "AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20150830/us-east-1/service/aws4_request, \
             SignedHeaders=host;x-amz-date, \
             Signature=5fa00fa31553b73ebf1942676e86291e8372ff2a2260956d9b8aae1d763fbf31"
        );
    }

    #[test]
    fn query_values_and_forms_are_encoded_for_signing() {
        assert_eq!(encode("app.example.com."), "app.example.com.");
        assert_eq!(encode("a b/c*"), "a%20b%2Fc%2A");
        assert_eq!(decode("%7B%22a%22%3A%201%7D 5% é"), "{\"a\": 1} 5% é");
        assert_eq!(
            form(&[("Action", "GetCallerIdentity"), ("Path", "/a b/")]),
            "Action=GetCallerIdentity&Path=%2Fa%20b%2F"
        );
        assert_eq!(
            canonical_query(&[("b".to_owned(), "2".to_owned()), ("a".to_owned(), "".to_owned())]),
            "a=&b=2"
        );
    }
}
